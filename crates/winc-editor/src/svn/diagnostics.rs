//! 显式触发的只读连接诊断，不访问或保存 SVN 凭据缓存。

use super::{CAT_TIMEOUT, LOG_TIMEOUT, Svn, failure, is_not_a_working_copy, parse, stderr_message};
use crate::tools::shell::process::{self, Cancel};
use std::path::{Path, PathBuf};
use winc_i18n::t;

/// 可据此显示本地化排查建议；错误编号不随 SVN 界面语言变化。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvnProblemKind {
    /// 认证或授权失败。
    Authentication,
    /// TLS 证书校验失败。
    Certificate,
    /// HTTP 代理连接或认证失败。
    Proxy,
    /// 网络或服务器连接失败。
    Connection,
    /// 工作副本管理锁需要清理。
    WorkingCopyLocked,
    /// 目标不是可用的工作副本。
    NotWorkingCopy,
    /// 未分类的工具或仓库错误。
    Other,
}

/// 诊断失败项；消息中的 URL 凭据已移除。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvnDiagnosticProblem {
    /// 可用于选择排查建议的错误类别。
    pub kind: SvnProblemKind,
    /// 不含 URL 凭据的错误文字。
    pub message: String,
}

/// 本机工具、工作副本地址，以及一次只读仓库日志探测的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvnDiagnostics {
    /// 本机使用的 SVN 可执行文件路径。
    pub program: PathBuf,
    /// 读取到的 SVN 版本号。
    pub version: Option<String>,
    /// 当前工作副本 URL，已移除 userinfo 和查询参数。
    pub url: Option<String>,
    /// 仓库根 URL，已移除 userinfo 和查询参数。
    pub repository: Option<String>,
    /// 工作副本节点修订版本。
    pub revision: Option<String>,
    /// 可选的只读连接探测问题。
    pub problem: Option<SvnDiagnosticProblem>,
}

impl Svn {
    /// 取得 SVN 版本文字；不读取仓库或凭据。
    ///
    /// # Errors
    /// 无法运行、超时或命令失败时返回错误。
    pub fn version_text(&self, cancel: &Cancel) -> Result<String, String> {
        let mut command = self.command(Path::new("."));
        command.args(["--version", "--quiet"]);
        let output = process::run(&mut command, Vec::new(), CAT_TIMEOUT, cancel)
            .map_err(|error| failure(error, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(super::text::native(&output.stdout).trim().to_owned())
    }

    /// 本地 info 后读取一条 HEAD 日志，检查读取连接，不执行 update 或认证写入。
    pub fn diagnose(&self, root: &Path, cancel: &Cancel) -> SvnDiagnostics {
        let mut result = SvnDiagnostics {
            program: self.program().to_path_buf(),
            version: None,
            url: None,
            repository: None,
            revision: None,
            problem: None,
        };
        match self.version_text(cancel) {
            Ok(version) => result.version = Some(version),
            Err(error) => {
                result.problem = Some(problem(&error));
                return result;
            }
        }
        let mut info = self.command(root);
        info.args(["info", "--xml", "--", "."]);
        let output = match process::run(&mut info, Vec::new(), CAT_TIMEOUT, cancel) {
            Ok(output) => output,
            Err(error) => {
                result.problem = Some(problem(&failure(error, t!("svn-run-failed"))));
                return result;
            }
        };
        if !output.status.success() || is_not_a_working_copy(&output.stderr) {
            result.problem = Some(problem(&stderr_message(
                &output.stderr,
                t!("svn-run-failed"),
            )));
            return result;
        }
        let Some((revision, url, repository)) = parse::info(&output.stdout) else {
            result.problem = Some(problem(t!("svn-status-unreadable")));
            return result;
        };
        result.revision = Some(revision);
        result.url = Some(safe_url(&url));
        result.repository = Some(safe_url(&repository));
        let mut log = self.command(root);
        log.args([
            "log",
            "--xml",
            "--limit",
            "1",
            "-r",
            "HEAD",
            "--no-auth-cache",
            "--",
            ".",
        ]);
        match process::run(&mut log, Vec::new(), LOG_TIMEOUT, cancel) {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                result.problem = Some(problem(&stderr_message(
                    &output.stderr,
                    t!("svn-run-failed"),
                )));
            }
            Err(error) => {
                result.problem = Some(problem(&failure(error, t!("svn-run-failed"))));
            }
        }
        result
    }
}

fn problem(message: &str) -> SvnDiagnosticProblem {
    let lower = message.to_lowercase();
    let has = |codes: &[&str]| codes.iter().any(|code| lower.contains(code));
    let kind = if has(&[
        "170001",
        "215004",
        "authentication",
        "authorization",
        "credentials",
    ]) {
        SvnProblemKind::Authentication
    } else if has(&["230001", "certificate", "ssl certificate"]) {
        SvnProblemKind::Certificate
    } else if has(&["proxy", "http 407"]) {
        SvnProblemKind::Proxy
    } else if has(&["155004", "155037", "working copy locked"]) {
        SvnProblemKind::WorkingCopyLocked
    } else if has(&["155007", "not a working copy"]) {
        SvnProblemKind::NotWorkingCopy
    } else if has(&[
        "170013",
        "175002",
        "670002",
        "730061",
        "connection",
        "resolve hostname",
    ]) {
        SvnProblemKind::Connection
    } else {
        SvnProblemKind::Other
    };
    SvnDiagnosticProblem {
        kind,
        message: redact(message),
    }
}

fn safe_url(value: &str) -> String {
    let Ok(mut url) = url::Url::parse(value) else {
        return redact(value);
    };
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.into()
}

fn redact(message: &str) -> String {
    // SVN 的错误常包含带 userinfo 的 URL；保留其余诊断文字，不展示用户名或密码。
    message
        .split_inclusive(char::is_whitespace)
        .map(|word| {
            if let Some(scheme) = word.find("://") {
                let authority_start = scheme + 3;
                let authority_end = word[authority_start..]
                    .find('/')
                    .map_or(word.len(), |at| authority_start + at);
                if let Some(at) = word[authority_start..authority_end].rfind('@') {
                    return format!(
                        "{}{}",
                        &word[..authority_start],
                        &word[authority_start + at + 1..]
                    );
                }
            }
            word.to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_use_stable_codes_and_hide_url_credentials() {
        let error =
            problem("svn: E215004: https://user:secret@example.test/repo authentication failed");
        assert_eq!(error.kind, SvnProblemKind::Authentication);
        assert!(!error.message.contains("secret"));
        assert!(!error.message.contains("user:"));
        assert_eq!(problem("E230001").kind, SvnProblemKind::Certificate);
        assert_eq!(problem("E155004").kind, SvnProblemKind::WorkingCopyLocked);
        assert_eq!(problem("E155007").kind, SvnProblemKind::NotWorkingCopy);
        assert_eq!(problem("HTTP 407 proxy").kind, SvnProblemKind::Proxy);
        assert_eq!(problem("E170013").kind, SvnProblemKind::Connection);
    }

    #[test]
    fn diagnostic_urls_do_not_include_authentication_or_query_data() {
        assert_eq!(
            safe_url("https://user:secret@example.test/repo?token=secret#x"),
            "https://example.test/repo"
        );
    }
}
