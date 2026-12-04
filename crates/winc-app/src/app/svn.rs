//! SVN 模块的界面线程部分：决定何时刷新工作副本状态，收到结果后更新文件树的徽章。
//!
//! 模块关闭或打开的目录不在工作副本中时不查找 `svn`，也不启动线程。`svn status` 在后台线程上
//! 运行，同一时刻最多一次，运行期间又有变化时在完成后补做一次——与 Git 模块（[`super::git`]）
//! 相同的形态；提交视图、差异、日志、追溯按需实现，不共用 [`super::git::GitState`]。

pub(crate) mod commit;
pub(crate) mod merge;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use winc_editor::format::Cancel;
use winc_editor::git::Change;
use winc_editor::shell::Shell;
use winc_editor::svn::{self, Svn, SvnStatus};
use winc_i18n::t;
use winc_editor::DocumentId;

use super::{App, Focus, UserEvent};

/// SVN 视图可见时补查本地状态的间隔（取自调参，与 Git 的一致）。
///
/// 系统漏发通知时定期重新读取；`.svn` 目录不在可靠的监视范围内时尤其需要。
const STATUS_RECHECK: Duration = Duration::from_secs(5);

/// 界面线程与各后台任务共用的 [`Svn`]。
///
/// 第一个找到 `svn` 的任务写入结果，之后的任务直接使用；未找到时不写入，由下一个任务重新查找
/// （用户可能刚安装 `svn`）。
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedSvn(Arc<Mutex<Option<Svn>>>);

impl SharedSvn {
    /// 返回已找到的 `svn`；尚未查找或未找到时返回 `None`。
    pub(crate) fn get(&self) -> Option<Svn> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 返回共用的 `svn`，尚未找到时就地查找并写入；两个任务同时找到时保留先写入的结果。
    ///
    /// 第一次查找需要等待读取用户 shell 的环境，因此只在后台线程上调用。
    pub(super) fn resolve(&self, shell: &Shell, program: Option<&str>) -> Result<Svn, String> {
        if let Some(svn) = self.get() {
            return Ok(svn);
        }
        let found = Svn::find(shell, program)?;
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(slot.get_or_insert(found).clone())
    }

    /// 清除已找到的 `svn`（关闭目录或 SVN 模块时），下次使用时重新查找。
    pub(super) fn forget(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// 一次状态刷新的结果：（工作副本的根目录，读到的状态或失败原因，是否没有可用的 `svn`）。
type Outcome = (PathBuf, Result<SvnStatus, String>, bool);

/// 一次 SVN 操作（更新、清理、提交和文件操作）的结果。
pub(crate) enum Operation {
    /// 更新完成：新修订版本号（输出里认不出时为 `None`）或失败原因。
    Updated(Result<Option<String>, String>),
    /// 清理完成或失败原因。
    Cleaned(Result<(), String>),
    /// 提交完成或失败原因；成功时带提交到的修订版本号（输出里认不出时为 `None`），由提交视图
    /// 收尾（记下「上次提交」、清空信息、记入历史）。
    Committed(Result<Option<String>, String>),
    /// 撤销上一次提交完成：反向合并已应用到工作副本，改动留在工作副本里等用户检查后提交。
    UndoLast(Result<(), String>),
    /// 还原完成或失败原因。
    Reverted(Result<(), String>),
    /// 加入版本管理完成或失败原因。
    Added(Result<(), String>),
    /// 标记删除完成或失败原因。
    Deleted(Result<(), String>),
    /// 解决冲突完成或失败原因。
    Resolved(Result<(), String>),
    /// 没有可用的 `svn`（后台任务的工具查找失败）。
    Failed(String),
}

/// 后台深层查找的结果：（查找的目录，找到的工作副本）。
type ScannedRepositories = (PathBuf, Vec<PathBuf>);

/// 后台注解的结果：（请求时的文件路径，注解全文或原因）。
type Annotated = (PathBuf, Result<String, String>);

/// SVN 模块的状态。
pub(crate) struct SvnState {
    /// 当前工作副本的根目录；模块关闭或目录中没有工作副本时为 `None`。
    pub root: Option<PathBuf>,
    /// 打开的目录中可用的工作副本；有多个时由命令面板切换。
    pub repositories: Vec<PathBuf>,
    /// 上次跟随的标签；只在切换标签时查找文件所在的工作副本。
    followed: Option<DocumentId>,
    /// 用户对该目录工作副本列表的调整：手动添加的和从列表中移除的（与 Git 模块共用同一份
    /// 现场记录，同一个目录极少同时是 git 仓库和 svn 工作副本）。
    pub(crate) edits: winc_config::SessionRepositories,
    /// 后台深层查找的结果。
    scanned: Arc<Mutex<Option<ScannedRepositories>>>,
    /// 正在运行的深层查找；重新查找时取消。
    scan_running: Option<Cancel>,
    /// 最近一次成功读取的状态。
    pub status: Option<SvnStatus>,
    /// 文件树使用的各路径状态（[`SvnStatus::decorations`]）。
    pub decorations: HashMap<PathBuf, Change>,
    /// 被忽略的文件和目录（[`SvnStatus::ignored`]）：文件树以淡色绘制，其下的变化不触发刷新。
    pub(crate) ignored_paths: HashSet<PathBuf>,
    /// 正在运行的刷新；`None` 表示没有在运行。
    running: Option<Cancel>,
    /// 下一次补查本地状态的时刻。
    pub(crate) recheck_due: Option<Instant>,
    /// 运行期间是否又收到刷新请求；为真时完成后再刷新一次。
    again: bool,
    /// 共用的 `svn`（[`SharedSvn`]），第一次使用时在后台查找。
    pub(crate) tool: SharedSvn,
    /// 状态的版本号，每更新一次加 1。
    pub generation: u64,
    /// 最近一次刷新失败的原因（找不到 `svn`、`svn` 报错）；刷新成功后清除。
    pub problem: Option<String>,
    /// `problem` 是否为没有可用的 `svn`。
    pub missing: bool,
    sender: Sender<Outcome>,
    receiver: Receiver<Outcome>,
    /// 更新、清理等操作的结果通道。
    operations: (Sender<Operation>, Receiver<Operation>),
    /// 正在运行的操作（更新、清理、提交和文件操作）：同一时刻最多一个。
    pub(crate) operating: bool,
    /// 正在运行的仓库操作是哪一种：`Some(true)` 是更新、`Some(false)` 是清理；提交不在其中
    /// （它由 `commit.running` 单独标记）。没有操作运行时为 `None`。
    pub(crate) operating_update: Option<bool>,
    /// 后台注解的结果：请求时的（文件路径，注解全文或原因）。只收最后一次。
    annotated: Arc<Mutex<Option<Annotated>>>,
    /// 提交视图：勾选、提交信息。
    pub commit: commit::SvnCommitState,
    /// 冲突标记的识别与跳转（[`merge`]）。
    pub merge: merge::SvnMergeState,
    /// 开着的 SVN 输出标签已经显示到输出记录的第几个字节（见 `winc_editor::git::output_snapshot`）；
    /// 标签里是「暂无输出」的说明时为 0。SVN 的更新、提交与 git 记在同一份输出里。
    pub output_shown: u64,
}

impl Default for SvnState {
    fn default() -> Self {
        let (sender, receiver) = channel();
        SvnState {
            root: None,
            repositories: Vec::new(),
            followed: None,
            edits: winc_config::SessionRepositories::default(),
            scanned: Arc::default(),
            scan_running: None,
            status: None,
            decorations: HashMap::new(),
            ignored_paths: HashSet::new(),
            running: None,
            recheck_due: None,
            again: false,
            tool: SharedSvn::default(),
            generation: 0,
            problem: None,
            missing: false,
            sender,
            receiver,
            operations: channel(),
            operating: false,
            operating_update: None,
            annotated: Arc::default(),
            commit: Default::default(),
            merge: Default::default(),
            output_shown: 0,
        }
    }
}

impl SvnState {
    /// `path` 是否被忽略：`path` 本身或任一上级目录位于最近一次状态的忽略列表中。
    ///
    /// 与 [`super::git::GitState::is_ignored`] 相同的判断。
    pub(crate) fn is_ignored(&self, path: &Path) -> bool {
        if self.ignored_paths.is_empty() {
            return false;
        }
        let root = self.root.as_deref();
        path.ancestors()
            .take_while(|p| Some(*p) != root)
            .any(|p| self.ignored_paths.contains(p))
    }
}

impl App {
    /// SVN 模块是否已开启。
    pub(crate) fn svn_enabled(&self) -> bool {
        self.config.svn_enabled.unwrap_or(false)
    }

    /// 更新当前工作副本（`svn update`）；完成或失败后刷新状态并提示。
    pub(crate) fn svn_update(&mut self) {
        self.svn_operate(true);
    }

    /// 清理当前工作副本（`svn cleanup`）。
    pub(crate) fn svn_cleanup(&mut self) {
        self.svn_operate(false);
    }

    /// 在后台运行一次访问仓库的操作；同一时刻最多一个，运行期间再次请求被忽略。
    fn svn_operate(&mut self, update: bool) {
        if !self.svn_enabled() || self.svn.operating {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        self.svn.operating = true;
        self.svn.operating_update = Some(update);
        let sender = self.svn.operations.0.clone();
        self.spawn_svn(UserEvent::SvnOperation, move |tool| {
            let cancel = Cancel::default();
            let outcome = match tool {
                // 更新的输出由 `Svn::update` 自己记进输出记录（供输出标签显示）；两个操作互斥，
                // 同一时刻只运行一个。
                Ok(svn) if update => Operation::Updated(svn.update(&root, &cancel, None)),
                Ok(svn) => Operation::Cleaned(svn.cleanup(&root, &cancel)),
                Err(e) => {
                    if update {
                        Operation::Updated(Err(e))
                    } else {
                        Operation::Cleaned(Err(e))
                    }
                }
            };
            let _ = sender.send(outcome);
        });
        self.request_redraw();
    }

    /// 接收操作的结果：提示并刷新状态。
    pub(super) fn poll_svn_operation(&mut self) {
        while let Ok(operation) = self.svn.operations.1.try_recv() {
            self.svn.operating = false;
            self.svn.operating_update = None;
            match operation {
                Operation::Updated(result) => match result {
                    Ok(revision) => {
                        let message = match &revision {
                            Some(rev) => t!("svn-update-done", revision = rev.as_str()),
                            None => t!("svn-update-done", revision = "").to_owned(),
                        };
                        self.notify(crate::app::NoticeKind::Info, message);
                    }
                    // 完整输出已记下：提示条带「查看输出」按钮，与 git 的失败提示相同。
                    Err(error) => self.notify_with(
                        crate::app::NoticeKind::Error,
                        error,
                        crate::app::NoticeAction::SvnOutput,
                    ),
                },
                Operation::Cleaned(result) => {
                    if let Err(error) = result {
                        self.notify(crate::app::NoticeKind::Error, error);
                    }
                }
                Operation::Committed(result) => self.svn_commit_finished(result),
                Operation::UndoLast(result) => match result {
                    Ok(()) => {
                        // 撤销的改动留在工作副本里，由用户检查后本地提交；这一行不再提供
                        // 撤销（再按一次会反向合并两遍）。
                        if let Some(last) = self.svn.commit.last.take() {
                            self.notify(
                                crate::app::NoticeKind::Info,
                                t!("svn-undone", revision = last.revision.as_str()),
                            );
                        }
                    }
                    // 完整输出已记下：提示条带「查看输出」按钮，与提交的失败提示相同。
                    Err(error) => self.notify_with(
                        crate::app::NoticeKind::Error,
                        error,
                        crate::app::NoticeAction::SvnOutput,
                    ),
                },
                Operation::Reverted(result) => self.notify_operation(result, t!("svn-reverted")),
                Operation::Added(result) => self.notify_operation(result, t!("svn-added")),
                Operation::Deleted(result) => self.notify_operation(result, t!("svn-deleted")),
                Operation::Resolved(result) => self.notify_operation(result, t!("svn-resolved")),
                Operation::Failed(error) => self.notify(crate::app::NoticeKind::Error, error),
            }
            self.svn_refresh();
        }
        self.request_redraw();
    }

    /// 在只读标签中显示 SVN 的输出记录；标签开着时内容实时更新（[`App::refresh_svn_output`]）。
    ///
    /// SVN 的更新、提交与 git 记在同一份输出里（`winc_editor::git::output_snapshot`），标签的
    /// 标题注明 SVN（[`App::show_git_output`] 是 git 自己的标签）。
    pub(crate) fn show_svn_output(&mut self) {
        let (text, written) = winc_editor::git::output_snapshot();
        let shown = if text.is_empty() {
            t!("svn-output-empty").to_owned()
        } else {
            text
        };
        self.editor.show_output(t!("svn-output-title"), &shown);
        self.svn.output_shown = written;
        self.focus = Focus::Editor;
        self.relayout();
        self.ensure_caret_visible();
        self.request_redraw();
    }

    /// SVN 输出的标签开着时，把新写入的内容接在末尾：更新、提交一开始、输出每到一行都看得到。
    ///
    /// 标签没开着时不做事；不抢焦点、不切换标签，正在看的位置不动。与
    /// [`App::refresh_git_output`] 各记各的显示进度。
    pub(crate) fn refresh_svn_output(&mut self) {
        let title = t!("svn-output-title");
        // 标签里是「暂无输出」的说明，或者接不上（最早的内容已被丢弃）：整篇换掉。
        let (more, text, written) = match winc_editor::git::output_since(self.svn.output_shown) {
            Some((more, written)) => (Some(more), String::new(), written),
            None => {
                let (text, written) = winc_editor::git::output_snapshot();
                (None, text, written)
            }
        };
        if written == self.svn.output_shown {
            return;
        }
        if !self.editor.refresh_output(title, more.as_deref(), &text) {
            return;
        }
        self.svn.output_shown = written;
        self.relayout();
        self.request_redraw();
    }

    /// 文件操作的结果：成功时按 `message` 提示，失败时提示原因。
    fn notify_operation(&mut self, result: Result<(), String>, message: &'static str) {
        match result {
            Ok(()) => self.notify(crate::app::NoticeKind::Info, message),
            Err(error) => self.notify(crate::app::NoticeKind::Error, error),
        }
    }

    /// 文件树、顶栏使用的版本控制状态：Git 与 SVN 各自读到状态时都有，取命中的一项。
    ///
    /// 同一个目录极少同时是 git 仓库和 svn 工作副本；嵌套时（svn 工作副本里放着 git 仓库）
    /// 各自的根不同，两项互不干扰。
    pub(crate) fn vcs_change_of(&self, path: &Path) -> Option<Change> {
        self.git
            .change_of(path)
            .or_else(|| self.svn.decorations.get(path).copied())
    }

    /// `path` 是否被版本控制忽略（Git 或 SVN 的忽略规则）；文件树以淡色绘制。
    pub(crate) fn vcs_is_ignored(&self, path: &Path) -> bool {
        self.git.is_ignored(path) || self.svn.is_ignored(path)
    }

    /// 设置的 `svn` 程序（`svn.path`）变化后重新查找 `svn`，并刷新一次。
    pub(super) fn svn_program_changed(&mut self) {
        self.svn.tool.forget();
        self.svn_refresh();
    }

    /// 在打开的目录或模块开关变化后重新确定工作副本，并刷新一次。
    ///
    /// 目录本身不在工作副本中而第一层子目录中有工作副本时使用第一个；更深的由后台查找
    /// （[`App::svn_scan_repositories`]）加入。
    pub(super) fn svn_folder_changed(&mut self) {
        self.svn.repositories.clear();
        self.svn_load_repository_edits();
        self.svn.followed = None;
        self.svn_discover();
        let root = self.svn.repositories.first().cloned();
        self.svn_set_root(root);
        self.svn_scan_repositories();
    }

    /// 读出窗口现场中用户对工作副本列表的改动；与 Git 模块共用同一份记录。
    pub(super) fn svn_load_repository_edits(&mut self) {
        let edits = self.current_session().map(|s| s.repositories.clone());
        self.svn.edits = edits.unwrap_or_default();
    }

    /// 在后台按配置的层数查找打开的目录下的工作副本，结果由 [`App::svn_take_scan`] 加入列表。
    pub(in crate::app) fn svn_scan_repositories(&mut self) {
        if let Some(cancel) = self.svn.scan_running.take() {
            cancel.cancel();
        }
        let Some(dir) = self
            .editor
            .root()
            .filter(|_| self.svn_enabled())
            .map(Path::to_path_buf)
        else {
            return;
        };
        let depth = self.repository_scan_depth();
        let cancel = Cancel::default();
        self.svn.scan_running = Some(cancel.clone());
        let slot = Arc::clone(&self.svn.scanned);
        let extra = self.extra_folders();
        let added = self.svn.edits.added.clone();
        self.spawn_blocking_then(UserEvent::SvnStatus, move || {
            let mut found = Vec::new();
            found.extend(svn::scan_repositories(&dir, depth, &cancel));
            for folder in &extra {
                found.extend(svn::scan_repositories(folder, depth, &cancel));
            }
            for repo in &added {
                if winc_backend::fs::is_dir(repo.join(".svn")) && !found.contains(repo) {
                    found.push(repo.clone());
                }
            }
            if !cancel.is_cancelled() {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((dir, found));
            }
        });
    }

    /// 接收后台查找的结果，新的工作副本加在列表末尾；尚无当前工作副本时使用找到的第一个。
    pub(in crate::app) fn svn_take_scan(&mut self) {
        let scanned = self
            .svn
            .scanned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some((dir, found)) = scanned else {
            return;
        };
        if self.editor.root() != Some(dir.as_path()) || !self.svn_enabled() {
            return;
        }
        self.svn.scan_running = None;
        let known = self.svn.repositories.len();
        for copy in found {
            if !self.svn.repositories.contains(&copy) && !self.svn_repository_removed(&copy) {
                self.svn.repositories.push(copy);
            }
        }
        if self.svn.repositories.len() > known {
            self.request_redraw();
        }
        if self.svn.root.is_none() {
            let root = self.svn.repositories.first().cloned();
            self.svn_set_root(root);
        }
    }

    /// 重新查找打开的目录中的工作副本；已加入的（手动添加的）仍然存在时保留。
    pub(in crate::app) fn svn_discover(&mut self) {
        let Some(dir) = self.editor.root().filter(|_| self.svn_enabled()) else {
            self.svn.repositories.clear();
            return;
        };
        let mut found = svn::find_repositories(dir);
        // 附加的目录里的工作副本排在后面。
        for folder in self.extra_folders() {
            for copy in svn::find_repositories(&folder) {
                if !found.contains(&copy) {
                    found.push(copy);
                }
            }
        }
        // 手动添加的工作副本排在查找到的之后；之前加入的仍然存在时保留。移除的不列出。
        // 存在性只看标记目录（`.svn`），不向上查找。
        let added = self.svn.edits.added.iter();
        let earlier = added
            .chain(self.svn.repositories.iter())
            .filter(|copy| !found.contains(copy) && winc_backend::fs::is_dir(copy.join(".svn")));
        let earlier: Vec<PathBuf> = earlier.cloned().collect();
        for copy in earlier {
            if !found.contains(&copy) {
                found.push(copy);
            }
        }
        found.retain(|copy| !self.svn_repository_removed(copy));
        self.svn.repositories = found;
    }

    /// 工作副本 `root` 是否被用户从列表中移除了。
    pub(in crate::app) fn svn_repository_removed(&self, root: &Path) -> bool {
        self.svn.edits.removed.iter().any(|r| r == root)
    }

    /// 当前工作副本的提交或更新、清理是否正在后台运行（「上次提交」一行的状态文字与
    /// 「更新」按钮的加载圆弧据此显示）。
    pub(crate) fn svn_running(&self) -> bool {
        self.svn.commit.running || self.svn.operating
    }

    /// 运行中的操作在提交按钮行左端显示的文案：提交中、更新或清理中；没有时为 `None`。
    ///
    /// 行内淡色文字，不用右上角的通知条；结束即清除。
    pub(crate) fn svn_progress_text(&self) -> Option<String> {
        if self.svn.commit.running {
            Some(t!("svn-committing").to_owned())
        } else if self.svn.operating_update == Some(true) {
            Some(t!("svn-updating").to_owned())
        } else if self.svn.operating_update == Some(false) {
            Some(t!("svn-cleaning").to_owned())
        } else {
            None
        }
    }

    /// 打开文件 `path` 的逐行注解（Annotate）视图：在后台对磁盘内容做追溯，完成后以只读
    /// 标签打开全文（每行前缀 r<修订版本> <作者> <日期>）。
    pub(in crate::app) fn svn_annotate_view(&mut self, path: PathBuf) {
        if !self.svn_enabled() {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        let slot = Arc::clone(&self.svn.annotated);
        self.spawn_svn(UserEvent::SvnAnnotateDone, move |tool| {
            let cancel = winc_editor::format::Cancel::default();
            let result = match tool {
                Ok(svn) => svn.annotate(&root, &path, &cancel),
                Err(e) => Err(e),
            };
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((path, result));
        });
    }

    /// 收下后台注解的结果：以只读标签打开注解全文，失败时提示。
    pub(super) fn svn_take_annotate(&mut self) {
        let taken = self
            .svn
            .annotated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some((path, result)) = taken else {
            return;
        };
        match result {
            Ok(text) => {
                let name = winc_editor::display_name(&path);
                let title = format!("{name} · Annotate");
                self.editor.show_text_view(&title, &text);
                self.relayout();
                self.focus = crate::app::Focus::Editor;
            }
            Err(error) => self.notify(crate::app::NoticeKind::Error, error),
        }
        self.request_redraw();
    }

    /// 对当前编辑器中的文件打开注解视图（命令「SVN:查看 Annotate」）。
    pub(crate) fn svn_annotate_active(&mut self) {
        let Some(doc) = self.editor.active() else {
            self.flash(t!("git-no-file-in-tab"));
            return;
        };
        let Some(path) = doc.path.as_deref().map(Path::to_path_buf) else {
            self.flash(t!("git-no-file-in-tab"));
            return;
        };
        if !path.starts_with(self.svn.root.as_deref().unwrap_or(std::path::Path::new(""))) {
            self.flash(t!("svn-file-outside-working-copy"));
            return;
        }
        self.svn_annotate_view(path);
    }

    /// 将当前工作副本切换为 `root`；没有变化时不做任何操作。
    pub(in crate::app) fn svn_set_root(&mut self, root: Option<PathBuf>) {
        if self.svn.root == root {
            return;
        }
        self.svn.root = root;
        self.svn.status = None;
        self.svn.decorations.clear();
        self.svn.ignored_paths.clear();
        // 收起的目录按相对路径记（见 `SvnCommitState`），换了工作副本一并清掉；
        // 「上次提交」记的是这个副本的修订版本，同样清掉。
        self.svn.commit.clear_folded();
        self.svn.commit.last = None;
        self.svn.generation += 1;
        self.svn_refresh();
        self.request_redraw();
    }

    /// 当前标签切换到其他文件时，将文件所在的工作副本加入列表并切换过去。
    ///
    /// 与 [`App::git_follow_active`] 相同的取舍：正在提交或提交信息已有内容时不切换。
    pub(in crate::app) fn svn_follow_active(&mut self) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        if self.svn.followed == Some(doc.id) || !self.svn_enabled() {
            return;
        }
        self.svn.followed = Some(doc.id);
        let dir = doc
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        if let Some(dir) = dir {
            self.svn_follow_dir(&dir);
        }
    }

    /// 文档所在的目录 `dir` 在打开的目录（或附加的目录）中的工作副本里时，把当前工作副本换成它。
    pub(in crate::app) fn svn_follow_dir(&mut self, dir: &Path) {
        let Some(folder) = self.editor.root().filter(|_| self.svn_enabled()) else {
            return;
        };
        let inside =
            dir.starts_with(folder) || self.extra_folders().iter().any(|extra| dir.starts_with(extra));
        if !inside {
            return;
        }
        let Some(root) = svn::find_root(dir) else {
            return;
        };
        if self.svn_repository_removed(&root) {
            return;
        }
        if !self.svn.repositories.contains(&root) {
            self.svn.repositories.push(root.clone());
        }
        self.svn_set_root(Some(root));
    }

    /// 刷新工作副本的状态；列表、徽章随状态一起更新。
    pub(super) fn svn_refresh(&mut self) {
        self.svn_refresh_status();
    }

    /// 读取当前工作副本的状态（单飞：运行中又有请求时完成后补做一次）。
    ///
    /// `svn status` 只读工作副本，30 秒超时；结果由 [`App::poll_svn`] 收取。
    fn svn_refresh_status(&mut self) {
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        if self.svn.running.is_some() {
            self.svn.again = true;
            return;
        }
        self.svn.recheck_due = Some(Instant::now() + STATUS_RECHECK);
        let cancel = Cancel::default();
        self.svn.running = Some(cancel.clone());
        let sender = self.svn.sender.clone();
        // 上次未找到 `svn` 时本次在后台重新查找（用户可能刚安装）。
        self.spawn_svn(UserEvent::SvnStatus, move |tool| {
            let outcome = match tool {
                Err(problem) => (root.clone(), Err(problem), true),
                Ok(svn) => (root.clone(), svn.status(&root, &cancel), false),
            };
            let _ = sender.send(outcome);
        });
    }

    /// 在后台执行一项 SVN 任务，完成后以 `done` 唤醒界面线程接收结果。
    ///
    /// `work` 收到共用的 `svn`（尚未找到时在后台查找，找不到时为原因）。`work` 运行 `svn` 并等待
    /// 其结束（提交、更新等待网络），因此使用单独的线程，不占用共用的线程池。
    pub(super) fn spawn_svn(
        &mut self,
        done: UserEvent,
        work: impl FnOnce(Result<Svn, String>) + Send + 'static,
    ) {
        let (tool, shell) = (self.svn.tool.clone(), self.format.formatter.shell().clone());
        let program = self.config.svn_path.clone();
        self.spawn_blocking_then(done, move || work(tool.resolve(&shell, program.as_deref())));
    }

    /// 接收后台刷新的结果；成功时更新文件树的徽章。
    pub(super) fn poll_svn(&mut self) {
        self.svn_take_scan();
        while let Ok((root, outcome, missing)) = self.svn.receiver.try_recv() {
            // 期间换了工作副本：结果属于原来的副本，丢弃。
            if self.svn.root.as_deref() != Some(root.as_path()) {
                continue;
            }
            self.svn.running = None;
            self.svn.missing = missing;
            match outcome {
                Ok(status) => {
                    self.svn.problem = None;
                    self.svn.generation += 1;
                    self.svn.decorations = status.decorations(&root);
                    self.svn.ignored_paths = status.ignored.iter().cloned().collect();
                    let revision = status.revision.clone();
                    self.svn.status = Some(status);
                    // 行号栏的基准取自 `BASE`：修订版本变化（提交、更新）时全部作废。
                    self.git.changes.revision_is(revision.as_deref());
                }
                Err(problem) => {
                    self.svn.problem = Some(problem);
                    self.svn.decorations.clear();
                }
            }
            self.request_redraw();
        }
        if self.svn.again && self.svn.running.is_none() {
            self.svn.again = false;
            self.svn_refresh_status();
        }
    }

    /// `.svn` 不在可靠的监视范围内、SVN 模块开着且有当前工作副本时，定时补查本地状态。
    ///
    /// 监视可靠时变化都由通知即时刷新，不定时运行 `svn`；窗口无焦点或有未读内容时不补查。
    /// 返回下一次需要醒来的时刻。
    pub(in crate::app) fn svn_status_tick(&mut self, now: Instant) -> Option<Instant> {
        let idle = !self.window.focused || self.unseen();
        let local = self
            .svn
            .root
            .as_deref()
            .is_some_and(|root| !winc_backend::is_remote(root));
        if !self.svn_enabled() || !local || idle || self.svn_watched() {
            self.svn.recheck_due = None;
            return None;
        }
        let due = *self.svn.recheck_due.get_or_insert(now + STATUS_RECHECK);
        if now >= due {
            self.svn.recheck_due = Some(now + STATUS_RECHECK);
            if self.svn.running.is_none() {
                self.svn_refresh_status();
            }
        }
        self.svn.recheck_due
    }

    /// 当前工作副本的 `.svn` 是否在可靠的目录监视范围内：工作副本根位于监视的目录中。
    pub(in crate::app) fn svn_watched(&self) -> bool {
        let watcher = (self.disk.watcher.as_ref()).filter(|w| w.reliable());
        watcher.zip(self.svn.root.as_deref()).is_some_and(|(w, root)| {
            root.starts_with(w.root()) && winc_backend::fs::is_dir(root.join(".svn"))
        })
    }

    /// 工作副本中的文件变化后刷新状态：`rescan` 或 `.svn` 中的变化全量刷新，其余只刷新状态。
    ///
    /// 被忽略的路径下的变化不触发刷新（构建产物、虚拟环境里可能有大量文件）。
    pub(in crate::app) fn svn_paths_changed(&mut self, rescan: bool, svn: bool, paths: &[PathBuf]) {
        if !self.svn_enabled() {
            return;
        }
        if rescan || svn {
            self.svn_refresh();
            return;
        }
        let Some(root) = self.svn.root.as_deref() else {
            return;
        };
        let relevant = paths.iter().any(|path| {
            path.starts_with(root)
                && !self
                    .svn
                    .ignored_paths
                    .iter()
                    .any(|ignored| path.starts_with(ignored))
        });
        if relevant {
            self.svn_refresh();
        }
    }

}
