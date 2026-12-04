//! SVN 模块的底层：找到系统里的 `svn`，运行 `svn` 命令并解析结果。
//!
//! 只调用 `svn` 命令行，不链接 SVN 的库；要求 Subversion 1.8 及以上（`svn log --search`、
//! `svn annotate --xml` 自该版本可用）。命令统一加 `--non-interactive`：认证由 svn 自己的凭据
//! 缓存完成，没有缓存时命令失败，把原因报给用户（TortoiseSVN 用户在资源管理器里操作时凭据
//! 通常已缓存）。机器可读的输出一律取 `--xml`：`svn status`、`svn info`、`svn log`、
//! `svn annotate`。文本差异全部本地计算（`winc_core::diff`），没有命令会触发 diff，因此不涉及
//! 用户 runtime 配置的 `diff-cmd`。
//!
//! 与 git 不同，SVN 的提交历史在仓库（服务器）上：`svn log`、`svn update`、`svn commit` 都要
//! 访问仓库，离线时失败并提示；`svn status` 和 `svn cat -r BASE` 只读工作副本，离线可用。
//! 界面线程不调用这里的函数。

pub mod discover;
mod parse;
mod time;

#[cfg(test)]
mod tests;

pub use discover::{find_repositories, find_root, scan_repositories};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use winc_core::diff::{self, LineHunk};
use winc_i18n::t;

use crate::git::{Blame, BlameCommit, Change, Commit, CommitFile, Entry};
use crate::tools::shell::process::{self, Cancel, RunError, Watch};
use crate::tools::shell::Shell;

/// `svn status` 最长的运行时间（30 秒）：大工作副本上第一次运行需要数秒，超过视为失去响应。
pub(crate) const STATUS_TIMEOUT: Duration = Duration::from_secs(30);
/// 取文件内容最长的运行时间（10 秒）：读大仓库里的对象通常在毫秒级。
const CAT_TIMEOUT: Duration = Duration::from_secs(10);
/// 提交、更新、清理这类访问仓库的操作最长的运行时间（10 分钟）：网络慢时耗时较长。
const NETWORK_TIMEOUT: Duration = Duration::from_secs(600);
/// 日志最长的运行时间（30 秒，取自调参，与 git 一致）：几十万条历史的仓库取一批也只要零点几秒。
const LOG_TIMEOUT: Duration = Duration::from_secs(30);
/// `svn` 要求的最低版本（Subversion 1.8）。
pub(crate) const MINIMUM_VERSION: (u32, u32) = (1, 8);
/// 一次 `svn status` 最多读取的有变化的文件数（个，与 git 一致）。
///
/// 没被忽略的数据目录、虚拟环境可以有数十万个文件，每次刷新都重建全部条目会占用数百 MB 内存。
pub const STATUS_LIMIT: usize = 10_000;

/// 一次 `svn status` 加 `svn info` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SvnStatus {
    /// 工作副本的修订版本号（`svn info`，如 `120`）；读不到时为 `None`。
    ///
    /// 提交、更新使版本号变化时，据此判断各文件在 `BASE` 里的内容是否需要重新取。
    pub revision: Option<String>,
    /// 工作副本对应的仓库地址（`svn info` 的 `url`）；读不到时为 `None`。
    pub url: Option<String>,
    /// 仓库的根地址（`svn info` 的 `repository/root`）；读不到时为 `None`。
    pub repository: Option<String>,
    /// 有变化的文件，按 `svn` 输出的顺序（工作副本的树序）。
    pub entries: Vec<Entry>,
    /// 被忽略规则（`svn:ignore` 属性、runtime 配置的 `global-ignores`）忽略的文件和目录。
    ///
    /// 整个目录被忽略时只包含目录本身（`svn status --no-ignore` 的 `ignored` 条目）。
    pub ignored: Vec<PathBuf>,
    /// 外部引用（`svn:external`）的工作副本根目录：各自是独立的工作副本，不列在 `entries` 中。
    pub externals: Vec<PathBuf>,
    /// 仍含冲突标记的冲突文件：提交这些文件会把冲突标记一并提交。
    ///
    /// 冲突文件旁边的 `foo.c.mine`、`foo.c.r120` 等痕迹文件在解析时过滤，不列出。
    pub unresolved: Vec<PathBuf>,
    /// 有变化的文件超过 [`STATUS_LIMIT`] 个、`entries` 只含前一部分时为 `true`。
    pub truncated: bool,
}

/// 增删统计里的一个文件：路径与（加了几行，删了几行）；二进制文件为 `None`。
pub type DiffCount = (PathBuf, Option<(usize, usize)>);

impl SvnStatus {
    /// 文件树使用的各路径状态：文件本身加上中间各级目录，目录取其中最显眼的变化。
    ///
    /// 与 [`crate::git::Status::decorations`] 相同的语义。
    pub fn decorations(&self, root: &Path) -> HashMap<PathBuf, Change> {
        let mut map: HashMap<PathBuf, Change> = HashMap::new();
        for entry in &self.entries {
            let shown = entry.shown();
            map.insert(entry.path.clone(), shown);
            if shown == Change::Deleted || shown == Change::Missing {
                continue;
            }
            for dir in entry.path.ancestors().skip(1) {
                if dir == root || !dir.starts_with(root) {
                    break;
                }
                match map.entry(dir.to_path_buf()) {
                    // 已经有同样显眼或更显眼的状态：再往上的各级目录也已经有了。
                    std::collections::hash_map::Entry::Occupied(slot) if *slot.get() >= shown => {
                        break;
                    }
                    std::collections::hash_map::Entry::Occupied(mut slot) => {
                        slot.insert(shown);
                    }
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(shown);
                    }
                }
            }
        }
        map
    }
}

/// 日志的筛选条件。
///
/// 与 [`crate::git::LogQuery`] 对应；svn 没有分支，按分支筛选的条目不使用。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogFilter {
    /// 说明里含有这段文字（不分大小写，按字面找，`svn log --search`）。
    pub text: String,
    /// 作者名字里含有这段文字（不分大小写，按字面找，`svn log --author`）。
    pub author: String,
    /// 只看改过该文件的提交（文件历史），绝对路径。
    pub path: Option<PathBuf>,
    /// 只看最近几天的提交：首页从那天起往前取。
    pub since_days: Option<u32>,
    /// 从该修订版本号（如 `120`）开始往前列；「转到修订版本」时使用。
    pub pin: Option<String>,
}

impl LogFilter {
    /// 是否按说明、作者或文件筛选过，或固定了一个修订版本。
    ///
    /// 这些条件下列表只是全部历史的一个切面，提交图画不出来
    /// （与 [`crate::git::LogQuery::graphless`] 相同的判断）。
    pub fn graphless(&self) -> bool {
        !self.text.trim().is_empty()
            || !self.author.trim().is_empty()
            || self.path.is_some()
            || self.pin.is_some()
    }

    /// 是否筛选过（含按时间筛选）。
    pub fn filtered(&self) -> bool {
        self.graphless() || self.since_days.is_some()
    }
}

/// 一页日志：[`Svn::log_page`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogPage {
    /// 这一页的提交，从新到旧排列。
    pub commits: Vec<Commit>,
    /// 下一页的起点（修订版本号，如 `119`）；历史已经列完时为 `None`。
    ///
    /// 每页从该版本号（不含）继续往前，传给下一次 [`Svn::log_page`] 的 `from`。
    pub next_from: Option<String>,
}

/// 系统里的 `svn` 程序；各方法都以仓库根目录为参数，与 [`crate::git::Git`] 相同的形态。
#[derive(Debug, Clone)]
pub struct Svn {
    /// `svn` 程序的路径。
    program: PathBuf,
}

impl Svn {
    /// 在用户 shell 的 `PATH` 里找 `svn`（或在 `PATH` 里查找设置的程序），确认它能用、版本够新。
    ///
    /// # Errors
    ///
    /// 找不到程序，或版本低于要求的 1.8 时，返回已本地化的原因。
    pub fn find(shell: &Shell, program: Option<&str>) -> Result<Svn, String> {
        let custom = program.map(str::trim).filter(|text| !text.is_empty());
        let found = match custom {
            Some(text) => {
                let found = crate::git::locate_program(shell, text);
                found.ok_or_else(|| t!("svn-unavailable-not-found", program = text).to_owned())?
            }
            None => shell
                .find("svn")
                .ok_or_else(|| t!("svn-unavailable-not-installed").to_owned())?,
        };
        let mut command = Command::new(&found);
        command.arg("--version").arg("--quiet");
        let output = process::run(&mut command, Vec::new(), crate::git::PROBE_TIMEOUT, &Cancel::default())
            .map_err(|_| t!("svn-unavailable-not-installed").to_owned())?;
        let version = parse::version(&String::from_utf8_lossy(&output.stdout));
        if let Some(version) = version.filter(|v| *v < MINIMUM_VERSION) {
            return Err(t!(
                "svn-version-too-old",
                version = format!("{}.{}", version.0, version.1),
                minimum = format!("{}.{}", MINIMUM_VERSION.0, MINIMUM_VERSION.1)
            )
            .to_owned());
        }
        if version.is_none() {
            return Err(t!("svn-unavailable-not-installed").to_owned());
        }
        Ok(Svn { program: found })
    }

    /// 构造一条作用于工作副本 `root` 的 `svn` 命令。
    fn command(&self, root: &Path) -> Command {
        let mut command = Command::new(&self.program);
        command.current_dir(root).arg("--non-interactive");
        command
    }

    /// 读工作副本的状态：`svn status --xml --no-ignore` 与 `svn info --xml` 先后运行。
    ///
    /// `root` 是仓库根目录（[`find_root`] 的结果）。两条命令都只读工作副本，离线可用；
    /// 都是本机文件操作，耗时在毫秒级，先后运行不拖慢状态刷新。
    ///
    /// # Errors
    ///
    /// `svn` 无法启动、超时或退出码非零时返回已本地化的原因。
    pub fn status(&self, root: &Path, cancel: &Cancel) -> Result<SvnStatus, String> {
        let mut status_command = self.command(root);
        status_command.args(["status", "--xml", "--no-ignore"]);
        let status = process::run(&mut status_command, Vec::new(), STATUS_TIMEOUT, cancel);
        let mut info_command = self.command(root);
        info_command.args(["info", "--xml"]);
        let info = process::run(&mut info_command, Vec::new(), STATUS_TIMEOUT, cancel);
        let status = status.map_err(|e| failure(e, t!("svn-status-unreadable")))?;
        if !status.status.success() {
            return Err(stderr_message(&status.stderr, t!("svn-status-unreadable")));
        }
        let mut status = parse::status(&status.stdout, root)?;
        if let Ok(info) = &info
            && info.status.success()
                && let Some((revision, url, repository)) = parse::info(&info.stdout)
            {
                status.revision.get_or_insert(revision);
                status.url.get_or_insert(url);
                status.repository.get_or_insert(repository);
            }
        // 未跟踪的目录：`svn` 把整个目录当一个条目（其中的文件不再列出），绘制时不查文件系统，
        // 在这里记下哪些是目录。
        let untracked: Vec<(usize, PathBuf)> = status
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.untracked())
            .map(|(index, entry)| (index, entry.path.clone()))
            .collect();
        for (index, path) in untracked {
            status.entries[index].is_dir = winc_backend::fs::is_dir(&path);
        }
        // 冲突文件：还含冲突标记的记下来，提交前提醒。
        status.unresolved = status
            .entries
            .iter()
            .filter(|entry| entry.conflicted() && crate::git::merge::file_has_conflicts(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
        Ok(status)
    }

    /// 取文件在 `BASE` 修订版本中的内容（`svn cat -r BASE`），返回原始字节。
    ///
    /// `path` 是绝对路径，与 [`crate::git::Git::head_content`] 相同的形态；调用方据此判断
    /// 二进制、过大和解码。
    ///
    /// # Errors
    ///
    /// `svn` 失败、超时或退出码非零时返回已本地化的原因。
    pub fn base_content(
        &self,
        root: &Path,
        path: &Path,
        cancel: &Cancel,
    ) -> Result<Vec<u8>, String> {
        self.content_at(root, path, "BASE", cancel)
    }

    /// 取文件在修订版本 `revision`（`BASE`、`HEAD`、`120` 等写法）中的内容。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::base_content`]；`BASE` 以外的修订版本需要访问仓库，离线会失败。
    pub fn content_at(
        &self,
        root: &Path,
        path: &Path,
        revision: &str,
        cancel: &Cancel,
    ) -> Result<Vec<u8>, String> {
        let mut command = self.command(root);
        command
            .args(["cat", "-r", revision, "--"])
            .arg(slash(root, path)?);
        let output = process::run(&mut command, Vec::new(), CAT_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(output.stdout)
    }

    /// 取一页日志，从修订版本 `from`（`None` 是最新，`HEAD`）往前数 `max` 条。
    ///
    /// 返回这一页的提交（从新到旧）和下一页的起点；`next_from` 为 `None` 时历史已经列完。
    /// `svn log` 需要访问仓库，离线或没有凭据时失败。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn log_page(
        &self,
        root: &Path,
        from: Option<&str>,
        max: usize,
        filter: &LogFilter,
        cancel: &Cancel,
    ) -> Result<LogPage, String> {
        let mut command = self.command(root);
        command.args(["log", "--xml", "--verbose"]);
        command.arg("-r").arg(if let Some(pin) = &filter.pin {
            // 「转到修订版本」：从该修订版本（含）开始往前。
            format!("{pin}:1")
        } else if let Some(from) = from {
            format!("{from}:1")
        } else if let Some(days) = filter.since_days {
            // 从 `since_days` 天前的日期开始往前；再早的页从这里继续。
            format!("{{{}}}:1", time::days_ago(days))
        } else {
            "HEAD:1".to_owned()
        });
        command.arg("--limit").arg(max.to_string());
        if !filter.text.trim().is_empty() {
            command.arg("--search").arg(filter.text.trim());
        }
        if !filter.author.trim().is_empty() {
            command.arg("--author").arg(filter.author.trim());
        }
        command.arg("--");
        if let Some(path) = &filter.path {
            command.arg(slash(root, path)?);
        }
        let output = process::run(&mut command, Vec::new(), LOG_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        parse::log(&output.stdout, max)
    }

    /// 一次提交的完整说明（`svn log -r <revision> --xml`）；读不到时返回 `None`。
    ///
    /// 列表里的 [`Commit`] 只有第一行（[`Commit::subject`]），详情面板用这里取完整说明。
    pub fn commit_message(&self, root: &Path, revision: &str, cancel: &Cancel) -> Option<String> {
        let mut command = self.command(root);
        command.args(["log", "--xml", "-r"]).arg(revision);
        let output = process::run(&mut command, Vec::new(), LOG_TIMEOUT, cancel).ok()?;
        parse::message(&output.stdout)
    }

    /// 一次提交改动的文件（`svn log --xml --verbose -r <revision>`）。
    ///
    /// `url` 是工作副本的仓库地址、`repository` 是仓库根地址（[`SvnStatus`] 里的字段）：条目的
    /// 路径按它们换算成工作副本内的路径。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn commit_files(
        &self,
        root: &Path,
        url: &str,
        repository: &str,
        revision: &str,
        cancel: &Cancel,
    ) -> Result<Vec<CommitFile>, String> {
        let mut command = self.command(root);
        command.args(["log", "--xml", "--verbose", "-r"]);
        command.arg(revision);
        let output = process::run(&mut command, Vec::new(), LOG_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(parse::log_files(&output.stdout, root, url, repository))
    }

    /// 修订版本 `revision`（`120` 这样不带 `r` 前缀的编号）改动的各文件及其增删行数，按 diff
    /// 输出的顺序；二进制文件为 `None`（git 的 [`crate::git::CommitFile::lines`] 同款语义）。
    ///
    /// `svn diff -c <revision> --internal-diff` 对整个工作副本树一次取齐，不逐个文件往返；
    /// 输出的解析见 [`parse::diffstat`]。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn diffstat(
        &self,
        root: &Path,
        revision: &str,
        cancel: &Cancel,
    ) -> Result<Vec<DiffCount>, String> {
        let mut command = self.command(root);
        command.args(["diff", "-c", "--internal-diff", "--"]);
        command.arg(revision);
        let output = process::run(&mut command, Vec::new(), LOG_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(parse::diffstat(&output.stdout, root))
    }

    /// 逐行追溯：每一行最后一次由哪个修订版本改动。
    ///
    /// `contents` 是编辑器中的当前内容（含未保存的修改），与 [`crate::git::Git::blame`] 相同的
    /// 形态。`svn annotate` 按磁盘上的文件逐行标注（作者的日期直接在输出里），编辑器未保存的
    /// 修改通过把磁盘的行区间映射到 `contents` 的行区间解决：改动过的行保留来源行的追溯，
    /// 新增的行记作未提交。说明不在 `annotate` 的输出里，按修订版本批量补齐（`svn log --xml`）。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn blame(
        &self,
        root: &Path,
        path: &Path,
        contents: &[u8],
        cancel: &Cancel,
    ) -> Result<Blame, String> {
        let mut command = self.command(root);
        command
            .args(["annotate", "--xml", "--"])
            .arg(slash(root, path)?);
        let output = process::run(&mut command, Vec::new(), STATUS_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        let mut blame = parse::blame(&output.stdout);
        // 说明按修订版本批量补齐：一批一次往返，50 个一批（远端慢时逐个取会放大延迟）。
        let revisions: Vec<String> = blame
            .commits
            .iter()
            .filter(|c| !c.uncommitted && c.summary.is_empty())
            .map(|c| c.oid.clone())
            .collect();
        let offset = time::utc_offset();
        for batch in revisions.chunks(parse::BLAME_DATE_BATCH) {
            let mut command = self.command(root);
            command.args(["log", "--xml", "-r"]);
            command.arg(batch.iter().map(|r| format!("r{r}")).collect::<Vec<_>>().join(","));
            if let Ok(output) = process::run(&mut command, Vec::new(), LOG_TIMEOUT, cancel)
                && output.status.success()
            {
                let dates: HashMap<String, (i64, String)> = parse::log_dates(&output.stdout);
                for commit in &mut blame.commits {
                    if let Some((secs, msg)) = dates.get(&commit.oid) {
                        commit.time = *secs;
                        commit.offset = offset;
                        commit.summary = msg.clone();
                    }
                }
            }
        }
        // 磁盘上的行区间映射到 `contents` 的行区间；磁盘文件读不到时按没有修改处理。
        if let Ok(disk) = winc_backend::fs::read(path)
            && let Ok(disk) = std::str::from_utf8(&disk)
            && let Ok(text) = std::str::from_utf8(contents)
        {
            map_blame_lines(&mut blame, disk, text);
        }
        Ok(blame)
    }

    /// 更新工作副本到最新修订版本（`svn update`），流式地把输出交给 `watch`。
    ///
    /// 输出同时记进与 git 共用的输出记录（`crate::git::output`），开着的输出标签随新输出实时
    /// 更新。返回更新到的修订版本号（输出里认不出时为 `None`）；有冲突时 `svn` 退出码非零，
    /// 错误里列出冲突的文件。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn update(
        &self,
        root: &Path,
        cancel: &Cancel,
        watch: Option<Watch>,
    ) -> Result<Option<String>, String> {
        let mut command = self.command(root);
        command.args(["update"]);
        let output = self.run_recorded(
            &["update"],
            &mut command,
            NETWORK_TIMEOUT,
            cancel,
            watch,
            t!("svn-update-failed"),
        )?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-update-failed")));
        }
        Ok(parse::updated_revision(&output.stdout))
    }

    /// 提交选中的文件（`svn commit -m <message> -- <paths>`），流式地把输出交给 `watch`。
    ///
    /// 输出同时记进与 git 共用的输出记录（`crate::git::output`），见 [`Svn::update`]。
    /// 返回提交后的修订版本号（输出里认不出时为 `None`）。未纳入版本控制的文件要先
    /// [`Svn::add`]。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::update`]。
    pub fn commit(
        &self,
        root: &Path,
        message: &str,
        paths: &[PathBuf],
        cancel: &Cancel,
        watch: Option<Watch>,
    ) -> Result<Option<String>, String> {
        let mut command = self.command(root);
        command.args(["commit", "-m", message, "--"]);
        for path in paths {
            command.arg(slash(root, path)?);
        }
        let output = self.run_recorded(
            &["commit"],
            &mut command,
            NETWORK_TIMEOUT,
            cancel,
            watch,
            t!("svn-run-failed"),
        )?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(parse::committed_revision(&output.stdout))
    }

    /// 撤销修订版本 `revision` 的提交（反向合并到工作副本：`svn merge -c -<revision> .`），
    /// 流式地把输出交给 `watch`，与 [`Svn::commit`] 相同的形态。
    ///
    /// 反向合并的改动留在工作副本里，由用户检查后本地提交；合并出冲突时 `svn` 退出码非零，
    /// 错误里列出冲突的文件。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::update`]。
    pub fn undo_commit(
        &self,
        root: &Path,
        revision: &str,
        cancel: &Cancel,
        watch: Option<Watch>,
    ) -> Result<(), String> {
        let mut command = self.command(root);
        command.args(["merge", "-c"]);
        command.arg(format!("-{revision}"));
        command.args(["--depth", "infinity", "--"]);
        command.arg(".");
        let output = self.run_recorded(
            &["merge"],
            &mut command,
            NETWORK_TIMEOUT,
            cancel,
            watch,
            t!("svn-run-failed"),
        )?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(())
    }

    /// 把未纳入版本控制的文件加入版本管理（`svn add --force`），目录含其中的全部文件。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn add(&self, root: &Path, paths: &[PathBuf], cancel: &Cancel) -> Result<(), String> {
        let mut command = self.command(root);
        command.args(["add", "--force", "--"]);
        for path in paths {
            command.arg(slash(root, path)?);
        }
        let output = process::run(&mut command, Vec::new(), STATUS_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(())
    }

    /// 标记删除（`svn delete`）：磁盘上的文件同时删除，仓库里仍记录到提交时。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn delete(&self, root: &Path, paths: &[PathBuf], cancel: &Cancel) -> Result<(), String> {
        let mut command = self.command(root);
        command.args(["delete", "--force", "--"]);
        for path in paths {
            command.arg(slash(root, path)?);
        }
        let output = process::run(&mut command, Vec::new(), STATUS_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(())
    }

    /// 还原修改（`svn revert`）：未提交的变化丢弃，回到 `BASE`；目录递归。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn revert(&self, root: &Path, paths: &[PathBuf], cancel: &Cancel) -> Result<(), String> {
        let mut command = self.command(root);
        command.args(["revert", "-R", "--"]);
        for path in paths {
            command.arg(slash(root, path)?);
        }
        let output = process::run(&mut command, Vec::new(), STATUS_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(())
    }

    /// 解决冲突（`svn resolve --accept <choice>`）：`choice` 是 `working`、`mine-conflict`
    /// 或 `theirs-conflict`。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn resolve(
        &self,
        root: &Path,
        paths: &[PathBuf],
        accept: &str,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let mut command = self.command(root);
        command.args(["resolve", "--accept", accept, "-R", "--"]);
        for path in paths {
            command.arg(slash(root, path)?);
        }
        let output = process::run(&mut command, Vec::new(), STATUS_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(())
    }

    /// 逐行注解（Annotate）的全文：工作副本在磁盘上的当前内容，每行前缀
    /// `r<修订版本> <作者> <日期> |`，列宽按本文件的实际数据取齐；未提交的行修订版本记
    /// 作 `-`。与 `TortoiseSVN` 的 `Annotate` 同一形态。
    ///
    /// 注解基于磁盘上的内容：编辑器未保存的修改不在其中（那部分由编辑器行号栏的追溯显示）。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::blame`]；磁盘文件读不到时返回已本地化的原因。
    pub fn annotate(&self, root: &Path, path: &Path, cancel: &Cancel) -> Result<String, String> {
        let disk = winc_backend::fs::read(path)
            .map_err(|e| t!("svn-annotate-unreadable", error = e.to_string()))?;
        let blame = self.blame(root, path, &disk, cancel)?;
        Ok(annotate_text(&String::from_utf8_lossy(&disk), &blame))
    }

    /// 清理工作副本（`svn cleanup`）：清掉残留的锁和过时的临时文件。
    ///
    /// # Errors
    ///
    /// 同 [`Svn::status`]。
    pub fn cleanup(&self, root: &Path, cancel: &Cancel) -> Result<(), String> {
        let mut command = self.command(root);
        command.arg("cleanup");
        let output = process::run(&mut command, Vec::new(), NETWORK_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        if !output.status.success() {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(())
    }

    /// 运行会访问仓库的 `svn` 命令：输出记进与 git 共用的输出记录（开着的输出标签随新输出实时
    /// 更新），同时流式地交给 `watch`。`args` 只用于记录（写成 `$ svn args`），命令行以
    /// `command` 为准；`fallback` 是命令未能运行时的失败说明。与 git 的
    /// [`crate::git::Git::run_prepared`] 相同的形态。
    fn run_recorded(
        &self,
        args: &[&str],
        command: &mut Command,
        timeout: Duration,
        cancel: &Cancel,
        watch: Option<Watch>,
        fallback: &'static str,
    ) -> Result<process::Output, String> {
        command.stderr(Stdio::piped());
        // 记录里的仓库根目录取自命令的工作目录（`Svn::command` 把它设成了根目录）。
        let root = command.get_current_dir().unwrap_or(Path::new("."));
        // 命令一开始就记下，输出随到随记：开着的输出标签不用等命令结束。调用方也传了 `watch`
        // 时两边都喂：先记进记录，再交给调用方。
        let live = crate::git::output::begin_svn(root, args);
        let recorder: Watch = {
            let live = Arc::clone(&live);
            Arc::new(move |bytes: &[u8]| crate::git::output::feed(&live, bytes))
        };
        let watch = match watch {
            Some(watch) => {
                let recorder = Arc::clone(&recorder);
                Arc::new(move |bytes: &[u8]| {
                    recorder(bytes);
                    watch(bytes);
                }) as Watch
            }
            None => recorder,
        };
        match process::run_watched(command, Vec::new(), timeout, cancel, Some(watch)) {
            Ok(output) => {
                // 进度写在标准错误里，结论（更新、提交到的修订版本号）在标准输出里：都记下。
                let mut text = output.stderr.clone();
                text.extend_from_slice(&output.stdout);
                crate::git::output::finish(&live, output.status.code(), &text);
                Ok(output)
            }
            Err(e) => {
                let reason = failure(e, fallback);
                crate::git::output::finish(&live, None, reason.as_bytes());
                Err(reason)
            }
        }
    }
}

/// 把磁盘行号的追溯映射到编辑器内容的行号。
///
/// `disk` 是 `svn annotate` 逐行标注的磁盘内容，`contents` 是编辑器中的当前内容；两边做一次
/// 逐行差分：两段中相同的行一一对应，`contents` 中多出来的行（新增、被改动的行）记作未提交。
fn map_blame_lines(blame: &mut Blame, disk: &str, contents: &str) {
    /// 「未提交」的哨兵：与解析时相同，正常的提交编号不会用到它。
    const UNCOMMITTED: u32 = u32::MAX;
    let disk_lines = disk.split('\n').count() - usize::from(disk.ends_with('\n'));
    if disk_lines != blame.lines.len() {
        // `svn annotate` 的行数应与磁盘内容的行数一致；不一致时不动，宁可比错行少标。
        return;
    }
    let hunks = diff::line_hunks(disk, contents);
    let contents_lines = contents.split('\n').count() - usize::from(contents.ends_with('\n'));
    let mut mapped: Vec<u32> = Vec::with_capacity(contents_lines);
    let (mut d, mut c) = (0usize, 0usize);
    for LineHunk { old, new } in &hunks {
        // 两侧相同的前段一一对应。
        while d < old.start && c < new.start {
            mapped.push(blame.lines[d]);
            d += 1;
            c += 1;
        }
        // 被替换的行：来源不在磁盘里，记作未提交。
        mapped.resize(mapped.len() + new.len(), UNCOMMITTED);
        c += new.len();
        d = old.end;
    }
    while d < disk_lines && c < contents_lines {
        mapped.push(blame.lines[d]);
        d += 1;
        c += 1;
    }
    mapped.resize(contents_lines, UNCOMMITTED);
    if mapped.contains(&UNCOMMITTED) {
        // 有未提交的行才补这个提交条目，编号接在已有提交的后面。
        let uncommitted = blame.commits.len() as u32;
        blame.commits.push(BlameCommit {
            uncommitted: true,
            ..BlameCommit::default()
        });
        for line in &mut mapped {
            if *line == UNCOMMITTED {
                *line = uncommitted;
            }
        }
    }
    blame.lines = mapped;
}

/// 由磁盘内容与追溯结果拼出逐行注解的全文。
///
/// 每行前缀 `r<修订版本> <作者> <日期> |`：修订版本右对齐取最长者的宽度，作者左对齐截到
/// [`ANNOTATE_AUTHOR`]，日期取本地写法的前 10 位（年月日）；未提交的行修订版本记作 `-`。
/// 追溯的行数与内容的行数不一致时（不该发生）原样返回内容，宁可比错行少标。
fn annotate_text(disk: &str, blame: &Blame) -> String {
    let lines: Vec<&str> = disk.lines().collect();
    if lines.len() != blame.lines.len() {
        return disk.to_owned();
    }
    let rev_w = blame
        .commits
        .iter()
        .map(|commit| commit.oid.len() + 1)
        .max()
        .unwrap_or(1)
        .clamp(2, 8);
    let author_w = blame
        .commits
        .iter()
        .map(|commit| commit.author.chars().count())
        .max()
        .unwrap_or(1)
        .clamp(1, ANNOTATE_AUTHOR);
    let mut out = String::with_capacity(disk.len() + lines.len() * (rev_w + ANNOTATE_AUTHOR + 16));
    for (line, &commit) in lines.iter().zip(&blame.lines) {
        let commit = &blame.commits[commit as usize];
        let rev = if commit.uncommitted {
            "-".to_owned()
        } else {
            format!("r{}", commit.oid)
        };
        let date = time::local_text(commit.time, commit.offset)
            .get(..10)
            .unwrap_or("")
            .to_owned();
        let author = commit.author.chars().take(ANNOTATE_AUTHOR).collect::<String>();
        out.push_str(&format!(
            "{rev:>rev_w$} {author:<author_w$} {date} | {line}\n",
        ));
    }
    out
}

/// 注解里作者列的最大宽度（字符，取自调参）：更长的名字截断，注解列不至于过宽。
const ANNOTATE_AUTHOR: usize = 14;

/// 相对仓库根目录的路径写法（`/` 分隔的字节串）：`svn` 命令行的参数。
///
/// 与 [`crate::git::slash_path`] 相同的用途；保字节，不丢非 UTF-8 文件名。
fn slash(root: &Path, path: &Path) -> Result<std::ffi::OsString, String> {
    crate::git::slash_path(root, path)
}

/// `svn` 的失败说明：无法启动时给出程序的错误，其余（超时、取消）给笼统的说法。
fn failure(error: RunError, fallback: &'static str) -> String {
    match error {
        RunError::Spawn(e) => t!("svn-run-spawn-failed", error = e.to_string()),
        _ => fallback.to_owned(),
    }
}

/// 从 stderr 取用户可读的原因；取不到时用 `fallback`。
///
/// svn 的错误在 stderr 的最后一行（`svn: E175013: ...`）。
fn stderr_message(stderr: &[u8], fallback: impl Into<String>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if line.is_empty() {
        fallback.into()
    } else {
        line.to_owned()
    }
}
