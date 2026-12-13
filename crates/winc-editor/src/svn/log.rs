//! SVN 日志元数据：仓库路径、可信仓库根生成的 URL，以及可确定的本地映射。
use super::{CAT_TIMEOUT, LOG_TIMEOUT, Svn, failure, is_not_a_working_copy, stderr_message};
use crate::git::{Change, CommitFile};
use crate::tools::shell::{
    Shell,
    process::{self, Cancel},
};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use url::Url;
use winc_i18n::t;

/// 一次 SVN 提交里改动的仓库节点，不要求它存在于当前工作副本中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvnCommitFile {
    /// SVN 日志中的仓库绝对路径，以 `/` 开头；不是 URL，百分号是文件名的一部分。
    pub repository_path: String,
    /// 根据工作副本根 URL 安全映射的本地路径；未知或无法安全表示时为 `None`。
    pub local_path: Option<PathBuf>,
    /// 由可信仓库根 URL 生成的完整 URL；缺少根 URL 时为 `None`。
    pub repository_url: Option<String>,
    /// SVN 记录的新增、修改、删除或替换。
    pub change: Change,
    /// SVN 日志是否将此节点标为目录。
    pub is_dir: bool,
}

/// 读取一次提交的路径元数据，使用系统发现的 SVN 程序。
///
/// # Errors
/// 同 [`Svn::revision_files`]。
pub fn revision_files(
    root: &Path,
    url: &str,
    repository: &str,
    revision: &str,
    cancel: &Cancel,
) -> Result<Vec<SvnCommitFile>, String> {
    Svn::find(&Shell::default(), None)?.revision_files(root, url, repository, revision, cancel)
}

/// 读取 URL 的历史内容，使用系统发现的 SVN 程序。
///
/// # Errors
/// 同 [`Svn::repository_content`]。
pub fn repository_content(
    root: &Path,
    url: &str,
    revision: &str,
    peg: &str,
    cancel: &Cancel,
) -> Result<Vec<u8>, String> {
    Svn::find(&Shell::default(), None)?.repository_content(root, url, revision, peg, cancel)
}

impl Svn {
    /// 一次提交的全部路径（包含其他分支与目录），不为未知映射合成本地路径。
    ///
    /// `url` 和 `repository` 来自 SVN info；缺失时传空串。比较规范化 authority，
    /// 路径按百分号解码后的段区分大小写比较。本地映射仅根据工作副本根 URL，
    /// 不推断 switched 或 external 子树。命令以工作副本为目标。
    ///
    /// # Errors
    /// 命令失败、URL 或日志 XML 格式错误时返回错误，不将解析失败当成空列表。
    pub fn revision_files(
        &self,
        root: &Path,
        url: &str,
        repository: &str,
        revision: &str,
        cancel: &Cancel,
    ) -> Result<Vec<SvnCommitFile>, String> {
        Mapping::new(root, url, repository)?;
        let mut command = self.revision_files_command(root, revision);
        let output = process::run(&mut command, Vec::new(), LOG_TIMEOUT, cancel)
            .map_err(|error| failure(error, t!("svn-run-failed")))?;
        if !output.status.success() || is_not_a_working_copy(&output.stderr) {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        parse_revision_files(&output.stdout, root, url, repository)
    }

    fn revision_files_command(&self, root: &Path, revision: &str) -> Command {
        let mut command = self.command(root);
        command.args(["log", "--xml", "--verbose", "-r", revision, "--"]);
        command
    }

    /// 读取仓库历史内容：`svn cat -r revision -- URL@peg`。
    ///
    /// `url` 应取自 [`SvnCommitFile::repository_url`]，仓库根须来自可信 SVN info。
    /// 删除文件可传删除前的 `revision` 和 `peg`。参数是 URL，百分号须编码成 `%25`。
    ///
    /// # Errors
    /// URL、修订版本或 peg 无效，或命令失败、超时、取消时返回错误。
    pub fn repository_content(
        &self,
        root: &Path,
        url: &str,
        revision: &str,
        peg: &str,
        cancel: &Cancel,
    ) -> Result<Vec<u8>, String> {
        let mut command = self.repository_content_command(root, url, revision, peg)?;
        let output = process::run(&mut command, Vec::new(), CAT_TIMEOUT, cancel)
            .map_err(|error| failure(error, t!("svn-run-failed")))?;
        if !output.status.success() || is_not_a_working_copy(&output.stderr) {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(output.stdout)
    }

    pub(super) fn repository_content_command(
        &self,
        root: &Path,
        url: &str,
        revision: &str,
        peg: &str,
    ) -> Result<Command, String> {
        if !valid_revision(revision) || !valid_revision(peg) {
            return Err(t!("svn-log-invalid-revision").to_owned());
        }
        let url = repository_url(url)?;
        let target = format!("{url}@{peg}");
        let mut command = self.command(root);
        command.args(["cat", "-r", revision, "--"]).arg(target);
        Ok(command)
    }
}

fn valid_revision(revision: &str) -> bool {
    revision == "HEAD" || !revision.is_empty() && revision.bytes().all(|byte| byte.is_ascii_digit())
}

/// 旧 API 仅能表示本地文件，未知映射和目录不伪装成可读取的本地文件。
pub(super) fn legacy_files(files: Vec<SvnCommitFile>) -> Vec<CommitFile> {
    files
        .into_iter()
        .filter_map(|file| {
            if file.is_dir {
                return None;
            }
            Some(CommitFile {
                path: file.local_path?,
                from: None,
                change: file.change,
                lines: None,
            })
        })
        .collect()
}

pub(super) fn parse_revision_files(
    xml: &[u8],
    root: &Path,
    url: &str,
    repository: &str,
) -> Result<Vec<SvnCommitFile>, String> {
    let text = std::str::from_utf8(xml)
        .map_err(|error| t!("svn-log-invalid-encoding", error = error.to_string()))?;
    // XML 错误可能带出原始属性值（含凭据 URL），不把解析器的诊断直接显示给用户。
    let document =
        roxmltree::Document::parse(text).map_err(|_| t!("svn-log-invalid-xml").to_owned())?;
    if !document.root_element().has_tag_name("log") {
        return Err(t!("svn-log-invalid-document").to_owned());
    }
    let mapping = Mapping::new(root, url, repository)?;
    let mut files = Vec::new();
    for entry in document
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("logentry"))
    {
        for paths in entry.children().filter(|node| node.has_tag_name("paths")) {
            for path in paths.children().filter(|node| node.has_tag_name("path")) {
                let raw = path
                    .text()
                    .ok_or_else(|| t!("svn-log-missing-path").to_owned())?;
                let segments = repository_segments(raw)?;
                let change = match path.attribute("action") {
                    Some("M") => Change::Modified,
                    Some("A") => Change::Added,
                    Some("D") => Change::Deleted,
                    Some("R") => Change::Replaced,
                    _ => return Err(t!("svn-log-invalid-action").to_owned()),
                };
                files.push(SvnCommitFile {
                    repository_path: raw.to_owned(),
                    local_path: mapping.local_path(&segments),
                    repository_url: mapping
                        .repository
                        .as_ref()
                        .map(|base| repository_path_url(base, &segments))
                        .transpose()?,
                    change,
                    is_dir: path.attribute("kind") == Some("dir"),
                });
            }
        }
    }
    Ok(files)
}

struct Mapping<'a> {
    root: &'a Path,
    repository: Option<Url>,
    prefix: Option<Vec<String>>,
}
impl<'a> Mapping<'a> {
    fn new(root: &'a Path, url: &str, repository: &str) -> Result<Self, String> {
        let repository = (!repository.is_empty())
            .then(|| repository_url(repository))
            .transpose()?;
        let working = (!url.is_empty()).then(|| repository_url(url)).transpose()?;
        let prefix = match (&repository, &working) {
            (Some(repo), Some(work)) if same_authority(repo, work) => {
                let repo_segments = decoded_segments(repo)?;
                let work_segments = decoded_segments(work)?;
                work_segments
                    .strip_prefix(repo_segments.as_slice())
                    .map(<[_]>::to_vec)
            }
            _ => None,
        };
        Ok(Self {
            root,
            repository,
            prefix,
        })
    }
    fn local_path(&self, segments: &[String]) -> Option<PathBuf> {
        let relative = segments.strip_prefix(self.prefix.as_ref()?.as_slice())?;
        let mut path = self.root.to_path_buf();
        for segment in relative {
            if segment.contains(['\\', ':', '\0']) {
                return None;
            }
            #[cfg(windows)]
            if segment.ends_with(['.', ' ']) || segment.contains(['<', '>', '"', '|', '?', '*']) {
                return None;
            }
            let mut components = Path::new(segment).components();
            if !matches!(components.next(), Some(Component::Normal(_)))
                || components.next().is_some()
            {
                return None;
            }
            path.push(segment);
        }
        Some(path)
    }
}

fn repository_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| t!("svn-log-invalid-url").to_owned())?;
    if !matches!(url.scheme(), "file" | "http" | "https" | "svn" | "svn+ssh")
        || url.host_str().is_none() && url.scheme() != "file"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.cannot_be_a_base()
    {
        return Err(t!("svn-log-invalid-repository-url").to_owned());
    }
    decoded_segments(&url)?;
    Ok(url)
}
fn same_authority(left: &Url, right: &Url) -> bool {
    let port = |url: &Url| {
        url.port_or_known_default()
            .or_else(|| (url.scheme() == "svn").then_some(3690))
    };
    left.scheme() == right.scheme()
        && left
            .host_str()
            .unwrap_or_default()
            .eq_ignore_ascii_case(right.host_str().unwrap_or_default())
        && port(left) == port(right)
        && left.username() == right.username()
        && left.password() == right.password()
}
fn decoded_segments(url: &Url) -> Result<Vec<String>, String> {
    let mut parts: Vec<_> = url.path().split('/').skip(1).collect();
    if parts.last() == Some(&"") {
        parts.pop();
    }
    parts
        .into_iter()
        .map(|segment| {
            let segment = percent_decode(segment)?;
            if segment.is_empty()
                || segment == "."
                || segment == ".."
                || segment.contains(['/', '\0'])
            {
                return Err(t!("svn-log-invalid-url-path").to_owned());
            }
            Ok(segment)
        })
        .collect()
}
fn repository_segments(path: &str) -> Result<Vec<String>, String> {
    if !path.starts_with('/') {
        return Err(t!("svn-log-path-not-absolute").to_owned());
    }
    if path == "/" {
        return Ok(Vec::new());
    }
    path[1..]
        .split('/')
        .map(|segment| {
            if segment.is_empty() || segment == "." || segment == ".." || segment.contains('\0') {
                return Err(t!("svn-log-invalid-repository-path").to_owned());
            }
            Ok(segment.to_owned())
        })
        .collect()
}
// 只解码 URL 路径段，不再次解码 SVN XML 路径中的字面百分号。
fn percent_decode(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .ok_or_else(|| t!("svn-log-invalid-percent-escape").to_owned())?;
            let hex = std::str::from_utf8(hex)
                .map_err(|_| t!("svn-log-invalid-percent-escape").to_owned())?;
            decoded.push(
                u8::from_str_radix(hex, 16)
                    .map_err(|_| t!("svn-log-invalid-percent-escape").to_owned())?,
            );
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded)
        .map_err(|error| t!("svn-log-invalid-url-encoding", error = error.to_string()))
}
fn repository_path_url(base: &Url, segments: &[String]) -> Result<String, String> {
    append_segments(base, segments)
}

fn append_segments(base: &Url, segments: &[String]) -> Result<String, String> {
    let mut url = base.clone();
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| t!("svn-log-invalid-url-base").to_owned())?;
        path.pop_if_empty();
        path.extend(segments.iter().map(String::as_str));
    }
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_content_rejects_invalid_revisions_with_localized_text() {
        let svn = Svn {
            program: PathBuf::from("svn"),
        };
        for invalid in ["", "../secret", "r12", "12@private"] {
            assert_eq!(
                svn.repository_content_command(
                    Path::new("."),
                    "https://example.test/repo",
                    invalid,
                    "12"
                )
                .unwrap_err(),
                t!("svn-log-invalid-revision")
            );
        }
    }

    #[test]
    fn malformed_xml_error_does_not_echo_untrusted_url_attributes() {
        let root = PathBuf::from(".");
        let secret = "https://user:password@example.test/repo";
        let xml = format!(r#"<log><logentry url="{secret}"><"#);
        let error = parse_revision_files(xml.as_bytes(), &root, "", "").unwrap_err();
        assert_eq!(error, t!("svn-log-invalid-xml"));
        assert!(!error.contains("password"));
    }
}
