//! SVN 提交视图的状态与动作：变更列表的勾选、提交信息的输入，以及提交和文件操作的发起。
//!
//! 与 Git 的提交视图（[`crate::app::git::commit`]）同一形态的界面，但按 svn 的模型精简：
//! 没有暂存区，全部改动按「冲突、更改、未纳入版本控制」三组列出；默认勾选全部文件，
//! 用户取消勾选的记下来。绘制见 [`crate::view::svn_commit`]。

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use winc_editor::git::Change;
use winc_editor::svn::SvnStatus;

use crate::app::svn::Operation;
use crate::app::{App, Focus, MESSAGE_LINE, MESSAGE_PAD, UserEvent};
use crate::field::TextField;
use crate::theme::{SIDEBAR_HEADER, TOP_BAR_END};
use cpui_render::Rect;
use winc_i18n::t;

/// 标题行（修订版本与更新、清理按钮）的行高（逻辑像素）。
pub(crate) const TITLE: f32 = 34.0;
/// 选择摘要行的行高（逻辑像素）。
pub(crate) const SUMMARY: f32 = 30.0;
/// 列表一行的行高（逻辑像素）。
pub(crate) const ROW: f32 = 24.0;
/// 一组标题行的行高（逻辑像素）。
pub(crate) const GROUP: f32 = 26.0;
/// 卡片到面板边缘的留白（逻辑像素），与 git 的提交卡片相同。
pub(crate) const MARGIN: f32 = 8.0;
/// 提交信息框里一行文字的高度（逻辑像素），与 git 的提交卡片相同。
pub(crate) const MESSAGE_ROW: f32 = MESSAGE_LINE;
/// 卡片里信息区到按钮行的间隔（逻辑像素）。
pub(crate) const FOOTER_GAP: f32 = 6.0;
/// 按钮行的行高（逻辑像素）。
pub(crate) const FOOTER_H: f32 = 24.0;
/// 按钮行左右到卡片边缘的缩进（逻辑像素）。
pub(crate) const CARD_INSET: f32 = 6.0;
/// 「上次提交」一行的行高（逻辑像素），与按钮行相同。
pub(crate) const LAST_H: f32 = FOOTER_H;
/// 「上次提交」一行与提交卡片的间隔（逻辑像素），与卡片内信息区和按钮行的间隔相同。
pub(crate) const LAST_GAP: f32 = FOOTER_GAP;
/// 提交信息框显示的行数范围（行）：空的信息也有两行高，与 git 相同。
const MESSAGE_MIN_LINES: usize = 2;
const MESSAGE_MAX_LINES: usize = 4;
const MESSAGE_LABEL_H: f32 = 18.0;

/// 提交视图中的可点击区域，绘制时记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SvnCommitTarget {
    /// 一行文件名左端的勾选框：勾上或取消该行（列表中的下标）的文件。
    ///
    /// 与 git 的提交视图一样用行号而不是路径：`Hover` 要求可以按值复制。
    Pick(usize),
    /// 一行文件的名字：打开该行（列表中的下标）的文件与 `BASE` 的差异。
    OpenFile(usize),
    /// 行尾悬停出现的「还原」：丢弃该文件的未提交修改（确认后执行）。
    Revert(usize),
    /// 行尾悬停出现的「删除」：标记删除该文件（确认后执行，磁盘上的文件同时删除）。
    Delete(usize),
    /// 行尾悬停出现的「加入」：把未纳入版本控制的文件加入版本管理。
    Add(usize),
    /// 冲突行行尾的「解决」按钮：按 `accept`（`mine-conflict`、`theirs-conflict` 或
    /// `working`）解决文本冲突。
    Resolve(usize, &'static str),
    /// 属性、树或类型未知的冲突：提示使用专门的 SVN 工具解决。
    ConflictHelp(usize),
    /// 一个目录行（变更列表中的下标）：折叠或展开该目录。
    ///
    /// 与 git 的提交视图一样用行号而不是路径：`Hover` 要求可以按值复制。
    Fold(usize),
    /// 冲突组标题行的「上一处冲突」：跳到当前文件中的上一段冲突标记（见
    /// [`crate::app::svn::merge`]）。
    PrevConflict,
    /// 冲突组标题行的「下一处冲突」：跳到当前文件中的下一段冲突标记。
    NextConflict,
    /// 「上次提交」一行的「撤销」：把该提交反向合并到工作副本（先确认），改动留在工作副本
    /// 里由用户检查后本地提交。
    UndoLast,
    /// 「上次提交」一行的「查看」：打开该提交（两侧修订版本）里各文件的差异。
    ViewLast,
    /// 文件清单摘要里的「全选／取消全选」。
    ToggleAll,
    /// 底部的提交按钮：提交勾选的文件。
    Commit,
    /// 标题行的「更新」：更新工作副本到最新修订版本。
    Update,
    /// 标题行的「清理」：清理工作副本的残留锁。
    Cleanup,
    /// 底部的提交信息输入框。
    Message,
}

/// 上一次提交（「上次提交」一行）：修订版本号与说明的首行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SvnLastCommit {
    /// 提交到的修订版本号（不带 `r` 前缀，与状态里的一致）。
    pub revision: String,
    /// 提交说明的首行。
    pub subject: String,
}

/// 提交视图的状态。
#[derive(Default)]
pub(crate) struct SvnCommitState {
    /// 用户取消勾选的文件：列表默认全部勾选，只记去掉的（新文件出现时自动是勾上的）。
    unpicked: HashSet<PathBuf>,
    /// 收起的目录（相对工作副本根的路径）：目录行点击时记下，再次点击展开；新出现的目录
    /// 默认展开。与 git 的收起目录（[`crate::app::git::commit::CommitState`]）同一形态。
    collapsed: HashSet<PathBuf>,
    /// 键盘（或右键）选中的文件：上下键在文件行之间移动，空格切换它的勾选，`⌘↓` 打开它
    /// 的差异；鼠标点文件行时同样记下。与 git 的选中（[`crate::app::git::commit`] 的
    /// `selected`）同一形态，记路径而不是行号：目录折叠后行号会变。
    pub selected: Option<PathBuf>,
    /// 当前按 changelist 筛选的提交组及其路径；筛选不修改文件的勾选状态。
    pub changelist_filter: Option<(String, HashSet<PathBuf>)>,
    /// 上一次提交（提交成功后记下）：「上次提交」一行据此提供撤销、查看。换了工作副本清掉。
    pub last: Option<SvnLastCommit>,
    /// 提交信息。
    pub message: TextField,
    /// 提交正在后台运行：完成前按钮不可再点，列表不响应勾选。
    pub running: bool,
    /// 变更列表的滚动位置（逻辑像素，从列表顶端算）；绘制时按内容的高度收紧。
    pub scroll: f32,
    /// 提交信息折好的行数（上一帧的折行结果）：卡片的高度据此计算。
    pub message_lines: usize,
}

/// 提交视图的布局：标题行、变更列表和提交条各自的位置（窗口坐标，逻辑像素）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct SvnCommitParts {
    /// 标题行。
    pub title: Rect,
    /// 已选文件数摘要与全选按钮。
    pub summary: Rect,
    /// 变更列表（不含标题行，含组标题）。
    pub list: Rect,
    /// 提交卡片：整张卡片就是提交信息的输入框（git 的提交卡片同一形态）。
    pub card: Rect,
    /// 卡片中的提交说明标签。
    pub message_label: Rect,
    /// 卡片中的信息文字区。
    pub message: Rect,
    /// 卡片内信息区下方的一行：提交按钮。
    pub button_row: Rect,
    /// 「上次提交」一行（卡片的上方）：提交成功后记下了修订版本号时才有。
    pub last: Option<Rect>,
}

/// 变更列表的一行：目录（可折叠）或文件；文件行按 `Status::entries` 的下标命中（目录折叠后
/// 行号会变，下标不变），与 git 的提交列表相同。
#[derive(Debug)]
pub(crate) enum SvnCommitRow {
    /// 一个目录：相对工作副本根的目录（折叠状态记它的键、绘制时按它查折叠状态）、显示的
    /// 名字（只有一个子目录、没有文件的几级合成一行，如「src/core」）、缩进的层数（组下面
    /// 第一层是 0），以及目录里最显眼的变化（按 [`Change`] 的顺序，冲突最显眼；与文件树的
    /// 状态装饰 [`winc_editor::svn::SvnStatus::decorations`] 同一语义）。
    Dir {
        dir: PathBuf,
        label: String,
        depth: usize,
        change: Change,
    },
    /// 一个文件：它在 `SvnStatus::entries` 里的下标、缩进的层数。
    File { index: usize, depth: usize },
}

impl SvnCommitState {
    /// 返回当前勾选、且位于活动 changelist 筛选范围内的有变化路径。
    pub(in crate::app) fn picked_files(&self, status: &SvnStatus) -> Vec<PathBuf> {
        status
            .entries
            .iter()
            .filter(|entry| {
                self.picked(&entry.path)
                    && entry.unstaged.is_some()
                    && self
                        .changelist_filter
                        .as_ref()
                        .is_none_or(|(_, paths)| paths.contains(&entry.path))
            })
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// 文件 `path` 是否勾选。
    pub(crate) fn picked(&self, path: &PathBuf) -> bool {
        !self.unpicked.contains(path)
    }

    /// 勾上或取消文件 `path`。
    pub(crate) fn toggle(&mut self, path: &PathBuf) {
        if !self.unpicked.remove(path) {
            self.unpicked.insert(path.clone());
        }
    }

    /// 目录 `dir`（相对工作副本根）是否收起；与 git 的 [`crate::app::git::commit`] 的
    /// 目录收起判断同一形态。
    pub(crate) fn dir_collapsed(&self, dir: &Path) -> bool {
        self.collapsed.contains(dir)
    }

    /// 在当前提交范围内全选或取消全选。
    pub(crate) fn toggle_all(&mut self, status: &SvnStatus) {
        let paths: Vec<_> = status
            .entries
            .iter()
            .filter(|entry| {
                entry.unstaged.is_some()
                    && self
                        .changelist_filter
                        .as_ref()
                        .is_none_or(|(_, paths)| paths.contains(&entry.path))
            })
            .map(|entry| entry.path.clone())
            .collect();
        let clear = !paths.is_empty() && paths.iter().all(|path| self.picked(path));
        for path in paths {
            if clear {
                self.unpicked.insert(path);
            } else {
                self.unpicked.remove(&path);
            }
        }
    }

    /// 折叠或展开目录 `dir`（相对工作副本根）。
    pub(crate) fn toggle_fold(&mut self, dir: &Path) {
        if !self.collapsed.remove(dir) {
            self.collapsed.insert(dir.to_path_buf());
        }
    }

    /// 清除收起的目录记录（换了工作副本，它们是旧副本的相对路径）。
    pub(in crate::app) fn clear_folded(&mut self) {
        self.collapsed.clear();
    }
}

/// 排树时一层的文件：状态条目的下标、变化、相对所在目录的路径。
type Item<'a> = (usize, Change, &'a Path);

/// 把一层的文件（状态条目的下标、变化、相对 `dir` 的路径）排成树：先是目录，再是文件，行的
/// 顺序保持工作副本的树序；只有一个子目录、没有文件的几级合成一行（git 的提交列表同一规则）。
/// 收起的目录只记一行，下面的文件不再展开；追加到 `rows` 末尾。
fn push_level(
    items: Vec<Item<'_>>,
    dir: &Path,
    depth: usize,
    collapsed: &HashSet<PathBuf>,
    rows: &mut Vec<SvnCommitRow>,
) {
    let mut files = Vec::new();
    let mut dirs: Vec<(OsString, Vec<Item<'_>>)> = Vec::new();
    for (index, change, path) in items {
        let mut parts = path.components();
        match (parts.next(), parts.as_path()) {
            (Some(first), rest) if !rest.as_os_str().is_empty() => {
                let name = first.as_os_str().to_os_string();
                match dirs.iter_mut().find(|(seen, _)| *seen == name) {
                    Some((_, sub)) => sub.push((index, change, rest)),
                    None => dirs.push((name, vec![(index, change, rest)])),
                }
            }
            _ => files.push((index, change)),
        }
    }
    for (name, sub) in dirs {
        // 只有一个子目录、没有文件：按子目录合成一行（「src/core」），与 git 的提交列表相同。
        let mut label = PathBuf::from(name);
        let mut rest = sub;
        while let Some(next) = only_subdir(&rest) {
            label.push(next);
            for (_, _, path) in &mut rest {
                *path = path.strip_prefix(next).unwrap_or(Path::new(""));
            }
        }
        let full = dir.join(&label);
        let open = !collapsed.contains(&full);
        // 目录行取其中最显眼的变化（按 `Change` 的顺序，冲突最显眼）：与文件树的状态装饰
        // （`SvnStatus::decorations`）同一语义。
        let change = rest
            .iter()
            .map(|&(_, change, _)| change)
            .max()
            .unwrap_or(Change::Deleted);
        let label = label.to_string_lossy().into_owned();
        rows.push(SvnCommitRow::Dir {
            dir: full.clone(),
            label,
            depth,
            change,
        });
        if open {
            push_level(rest, &full, depth + 1, collapsed, rows);
        }
    }
    rows.extend(
        files
            .into_iter()
            .map(|(index, _)| SvnCommitRow::File { index, depth }),
    );
}

/// 一层的 `items` 都在同一个子目录里、没有直接落在这一层的文件时，返回那个子目录的名字：
/// 只有子目录没有文件的几级合成一行。
fn only_subdir<'a>(items: &[Item<'a>]) -> Option<&'a OsStr> {
    let first = |path: &'a Path| {
        let mut parts = path.components();
        let first = parts.next()?.as_os_str();
        (!parts.as_path().as_os_str().is_empty()).then_some(first)
    };
    let next = first(items.first()?.2)?;
    items
        .iter()
        .all(|&(_, _, path)| first(path) == Some(next))
        .then_some(next)
}

impl App {
    /// SVN 的提交视图是否在显示：侧栏切到了提交视图，且当前目录是 SVN 工作副本而不是
    /// Git 仓库（SVN 模块开着）。
    ///
    /// 视图检查是必须的：点击与悬停的分发按它提前返回，漏了会把文件树等其他视图的点击
    /// 一并吞掉。
    pub(crate) fn svn_commit_shown(&self) -> bool {
        self.panels.sidebar.view == crate::layout::SidebarView::Commit
            && self.layout.sidebar.right() > 0.0
            && self.svn_vcs_active()
    }

    /// 提交视图的各行，分三组：冲突、更改、未纳入版本控制。组内按目录排成树（先是目录，
    /// 再是文件；只有一个子目录、没有文件的几级合成一行），收起的目录只记一行；行的顺序
    /// 仍按工作副本的树序。状态还没读到时各组为空（绘制「正在读取」）。
    pub(crate) fn svn_commit_rows(
        &self,
    ) -> (Vec<SvnCommitRow>, Vec<SvnCommitRow>, Vec<SvnCommitRow>) {
        let mut groups: [Vec<Item<'_>>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        if let Some(status) = &self.svn.status {
            for (index, entry) in status.entries.iter().enumerate() {
                if self
                    .svn
                    .commit
                    .changelist_filter
                    .as_ref()
                    .is_some_and(|(_, paths)| !paths.contains(&entry.path))
                {
                    continue;
                }
                let Some(change) = entry.unstaged else {
                    continue;
                };
                let group = match change {
                    Change::Conflicted => 0,
                    Change::Untracked => 2,
                    _ => 1,
                };
                // 目录按相对工作副本根的路径折叠（换工作副本时整组清掉），与 git 的提交列表相同。
                let rel = self
                    .svn
                    .root
                    .as_deref()
                    .and_then(|root| entry.path.strip_prefix(root).ok())
                    .unwrap_or(&entry.path);
                groups[group].push((index, change, rel));
            }
        }
        let collapsed = &self.svn.commit.collapsed;
        let mut outs: [Vec<SvnCommitRow>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for (items, rows) in groups.into_iter().zip(outs.iter_mut()) {
            if !items.is_empty() {
                push_level(items, Path::new(""), 0, collapsed, rows);
            }
        }
        let [conflicted, changed, unversioned] = outs;
        (conflicted, changed, unversioned)
    }

    /// 勾上或取消提交视图中的文件 `path`。
    pub(in crate::app) fn svn_commit_toggle(&mut self, path: &PathBuf) {
        self.svn.commit.toggle(path);
        self.request_redraw();
    }

    /// 提交勾选的文件（提交按钮或 ⌘↩）。
    ///
    /// 未纳入版本控制的文件先加入版本管理，再一起提交；两步作为一次后台任务执行，完成后
    /// 清空信息、记入提交信息的历史并刷新状态。
    pub(in crate::app) fn svn_commit_submit(&mut self) {
        if !self.svn_commit_shown() || self.svn.commit.running || self.svn.operating {
            return;
        }
        let Some(status) = self.svn.status.clone() else {
            return;
        };
        let message = self.svn.commit.message.text().trim().to_owned();
        if message.is_empty() {
            self.flash(t!("svn-commit-empty-message"));
            return;
        }
        let picked = self.svn.commit.picked_files(&status);
        if picked.is_empty() {
            self.flash(t!("svn-commit-no-paths"));
            return;
        }
        let unversioned: Vec<PathBuf> = status
            .entries
            .iter()
            .filter(|entry| entry.untracked() && picked.contains(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
        let root = match self.svn.root.clone() {
            Some(root) => root,
            None => return,
        };
        self.svn.commit.running = true;
        let sender = self.svn.operations.0.clone();
        self.spawn_svn(UserEvent::SvnOperation, move |tool| {
            let cancel = winc_editor::format::Cancel::default();
            let outcome = match tool {
                // 有未纳入版本控制的勾选文件时先加入(空列表的 `svn add` 不带路径会直接
                // 报错,把提交整个挡住),失败时中止;再提交勾选的全部文件。
                Ok(svn) if !unversioned.is_empty() => match svn.add(&root, &unversioned, &cancel) {
                    Ok(()) => {
                        Operation::Committed(svn.commit(&root, &message, &picked, &cancel, None))
                    }
                    Err(e) => Operation::Committed(Err(e)),
                },
                Ok(svn) => {
                    Operation::Committed(svn.commit(&root, &message, &picked, &cancel, None))
                }
                Err(e) => Operation::Committed(Err(e)),
            };
            let _ = sender.send(outcome);
        });
        self.request_redraw();
    }

    /// 提交完成后收尾：记下「上次提交」（说明的首行）、提示、清空信息、记入历史、刷新状态。
    pub(in crate::app) fn svn_commit_finished(&mut self, result: Result<Option<String>, String>) {
        self.svn.commit.running = false;
        match result {
            Ok(revision) => {
                let message = self.svn.commit.message.text().trim().to_owned();
                let subject = message
                    .lines()
                    .next()
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned);
                if !message.is_empty() {
                    self.update_state(move |state| state.remember_commit_message(&message));
                }
                // 记下这次提交供「上次提交」一行撤销、查看；输出里认不出修订版本号时不记
                // （撤销、查看都要用它）。
                if let Some(revision) = revision
                    && let Some(subject) = subject
                {
                    self.svn.commit.last = Some(SvnLastCommit { revision, subject });
                }
                self.svn.commit.message = TextField::default();
                self.notify(crate::app::NoticeKind::Info, t!("svn-committed"));
            }
            // 完整输出已记下：提示条带「查看输出」按钮，与 git 的失败提示相同。
            Err(error) => self.notify_with(
                crate::app::NoticeKind::Error,
                error,
                crate::app::NoticeAction::SvnOutput,
            ),
        }
        self.svn_refresh();
        self.request_redraw();
    }

    /// 撤销上一次提交：先确认（反向合并会改动工作副本里的一批文件）。
    pub(in crate::app) fn svn_undo_last_ask(&mut self) {
        let Some(last) = self.svn.commit.last.clone() else {
            return;
        };
        self.show_confirm(
            &t!("svn-undo-confirm-title", revision = last.revision.as_str()),
            &t!("svn-undo-confirm-detail", subject = last.subject.as_str()),
            t!("svn-undo"),
            move |confirmed| confirmed.then_some(UserEvent::SvnUndoLast),
        );
    }

    /// 确认后撤销上一次提交：反向合并到工作副本（`svn merge -c -<rev> .`，输出进输出记录）。
    ///
    /// 反向合并的改动留在工作副本里，由用户检查后本地提交（与 git 的撤销同一形态：改动留在
    /// 工作副本，说明由用户自己写）；成功的提示在 [`App::poll_svn_operation`]。
    pub(in crate::app) fn svn_undo_last_commit(&mut self) {
        let Some(last) = self.svn.commit.last.clone() else {
            return;
        };
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        if !self.svn_enabled() || self.svn.operating {
            return;
        }
        self.svn.operating = true;
        let sender = self.svn.operations.0.clone();
        self.spawn_svn(UserEvent::SvnOperation, move |tool| {
            let cancel = winc_editor::format::Cancel::default();
            let outcome = match tool {
                Ok(svn) => match svn.undo_commit(&root, &last.revision, &cancel, None) {
                    Ok(()) => Operation::UndoLast(Ok(())),
                    Err(e) => Operation::Failed(e),
                },
                Err(e) => Operation::Failed(e),
            };
            let _ = sender.send(outcome);
        });
        self.request_redraw();
    }

    /// 「上次提交」的「查看」：打开该提交（两侧修订版本 r<N-1> ↔ r<N>）里各文件的差异。
    pub(in crate::app) fn svn_view_last_commit(&mut self) {
        let Some(last) = self.svn.commit.last.clone() else {
            return;
        };
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        let Some(status) = self.svn.status.clone() else {
            return;
        };
        let (Some(url), Some(repository)) = (status.url, status.repository) else {
            return;
        };
        // 两侧修订版本：SVN 的修订版本是整个仓库的序列，N-1 就是这次提交之前的状态。
        let from = last
            .revision
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .map(|n| n.to_string());
        let Some(from) = from else {
            return;
        };
        self.svn_show_revision_diff(root, url, repository, from, last.revision);
    }

    /// 还原文件 `path` 的未提交修改：先确认（不可恢复）。
    pub(in crate::app) fn svn_revert_ask(&mut self, path: PathBuf) {
        let name = winc_editor::display_name(&path).into_owned();
        self.show_confirm(
            &t!("svn-revert-confirm-title", name = name.as_str()),
            t!("svn-revert-confirm-detail"),
            t!("svn-revert"),
            move |confirmed| confirmed.then(|| UserEvent::SvnRevert(vec![path.clone()])),
        );
    }

    /// 标记删除文件 `path`：先确认（磁盘上的文件同时删除）。
    pub(in crate::app) fn svn_delete_ask(&mut self, path: PathBuf) {
        let name = winc_editor::display_name(&path).into_owned();
        self.show_confirm(
            &t!("svn-delete-confirm-title", name = name.as_str()),
            t!("svn-delete-confirm-detail"),
            t!("svn-delete"),
            move |confirmed| confirmed.then(|| UserEvent::SvnDelete(vec![path.clone()])),
        );
    }

    /// 执行一组文件的 SVN 操作（`work` 收到共用的 `svn`、工作副本根目录和文件列表，返回操作
    /// 的结果），结果经操作通道交回（[`App::poll_svn_operation`] 统一提示并刷新）。
    pub(crate) fn svn_run_paths(
        &mut self,
        paths: Vec<PathBuf>,
        work: impl FnOnce(
            &winc_editor::svn::Svn,
            &std::path::Path,
            &[PathBuf],
            &winc_editor::format::Cancel,
        ) -> Operation
        + Send
        + 'static,
    ) {
        if !self.svn_enabled() || self.svn.operating || self.svn.commit.running {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        self.svn.operating = true;
        let sender = self.svn.operations.0.clone();
        self.spawn_svn(UserEvent::SvnOperation, move |tool| {
            let cancel = winc_editor::format::Cancel::default();
            let outcome = match tool {
                Ok(svn) => work(&svn, &root, &paths, &cancel),
                Err(e) => Operation::Failed(e),
            };
            let _ = sender.send(outcome);
        });
        self.request_redraw();
    }

    /// 计算提交视图的布局：标题行、变更列表和提交卡片。
    ///
    /// 卡片就是提交信息的输入框（git 的提交卡片同一形态与间距）：高度按上一帧折好的行数
    /// （[`crate::view::fields::wrap_area_field`] 写入 `view.rows`）计算，最少两行；下方的
    /// 一行放提交按钮。
    pub(crate) fn svn_commit_parts(&self) -> SvnCommitParts {
        let s = self.layout.sidebar;
        let panel = Rect::new(s.x, TOP_BAR_END, s.w, (s.bottom() - TOP_BAR_END).max(0.0));
        let header = Rect::new(panel.x, panel.y, panel.w, SIDEBAR_HEADER);
        let title = Rect::new(header.x, header.bottom(), header.w, TITLE);
        let inner_x = panel.x + MARGIN;
        let inner_w = (panel.w - 2.0 * MARGIN).max(0.0);
        let lines = self
            .svn
            .commit
            .message
            .view
            .rows
            .len()
            .clamp(MESSAGE_MIN_LINES, MESSAGE_MAX_LINES);
        let message_h = lines as f32 * MESSAGE_LINE + 2.0 * MESSAGE_PAD;
        let message_label_h = MESSAGE_LABEL_H;
        let message_gap = 4.0;
        let card_h =
            2.0 * CARD_INSET + message_label_h + message_gap + message_h + FOOTER_GAP + FOOTER_H;
        let card = Rect::new(inner_x, panel.bottom() - MARGIN - card_h, inner_w, card_h);
        let message_label = Rect::new(
            card.x + CARD_INSET,
            card.y + CARD_INSET,
            card.w - 2.0 * CARD_INSET,
            message_label_h,
        );
        let message = Rect::new(
            card.x + CARD_INSET,
            message_label.bottom() + message_gap,
            (card.w - 2.0 * CARD_INSET).max(0.0),
            message_h,
        );
        let button_row = Rect::new(
            card.x + CARD_INSET,
            message.bottom() + FOOTER_GAP,
            (card.w - 2.0 * CARD_INSET).max(0.0),
            FOOTER_H,
        );
        // 「上次提交」一行在卡片的上方，有上一次提交（撤销、查看都靠它的修订版本号）时才有。
        let last = self
            .svn
            .commit
            .last
            .is_some()
            .then(|| Rect::new(inner_x, card.y - LAST_GAP - LAST_H, inner_w, LAST_H));
        let summary = Rect::new(title.x, title.bottom(), title.w, SUMMARY);
        let list = Rect::new(
            summary.x,
            summary.bottom(),
            summary.w,
            (last.map_or(card.y, |row| row.y) - crate::theme::SIDEBAR_LIST_GAP - summary.bottom())
                .max(0.0),
        );
        SvnCommitParts {
            title,
            summary,
            list,
            card,
            message_label,
            message,
            button_row,
            last,
        }
    }

    /// 变更列表的内容高度（逻辑像素）：三组的组标题与各行（目录行、文件行各占一行）。
    pub(crate) fn svn_commit_content_high(&self) -> f32 {
        let (conflicted, changed, unversioned) = self.svn_commit_rows();
        let groups = [conflicted, changed, unversioned];
        let mut high = 0.0;
        for rows in &groups {
            if !rows.is_empty() {
                high += GROUP + ROW * rows.len() as f32;
            }
        }
        high
    }

    /// 标题行里的修订版本写法（「修订版本 r120」）；还没有读到状态时为 `None`。
    pub(crate) fn svn_commit_revision_text(&self) -> Option<String> {
        self.svn
            .status
            .as_ref()
            .and_then(|s| s.revision.as_deref())
            .map(|rev| t!("svn-heading-revision", revision = rev))
    }

    /// 提交信息的输入框是否属于 SVN 的提交视图。
    pub(crate) fn svn_message_shown(&self) -> bool {
        self.svn_commit_shown()
    }
}

impl App {
    /// 处理提交视图中的点击：勾选、打开差异、行尾操作、提交按钮和信息框。
    pub(in crate::app) fn press_svn_commit(&mut self, target: SvnCommitTarget) {
        match target {
            SvnCommitTarget::Pick(row) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.focus = Focus::CommitList;
                    self.svn.commit.selected = Some(path.clone());
                    self.svn_commit_toggle(&path);
                }
            }
            SvnCommitTarget::OpenFile(row) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.focus = Focus::CommitList;
                    self.svn.commit.selected = Some(path.clone());
                    self.fetch_changes(&path, crate::app::git::Target::Open);
                }
            }
            SvnCommitTarget::Revert(row) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.svn_revert_ask(path);
                }
            }
            SvnCommitTarget::Delete(row) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.svn_delete_ask(path);
                }
            }
            SvnCommitTarget::Add(row) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.svn_run_paths(vec![path], |svn, root, paths, cancel| {
                        match svn.add(root, paths, cancel) {
                            Ok(()) => Operation::Added(Ok(())),
                            Err(e) => Operation::Failed(e),
                        }
                    });
                }
            }
            SvnCommitTarget::Resolve(row, accept) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.svn_run_paths(vec![path], |svn, root, paths, cancel| {
                        match svn.resolve(root, paths, accept, cancel) {
                            Ok(()) => Operation::Resolved(Ok(())),
                            Err(e) => Operation::Failed(e),
                        }
                    });
                }
            }
            SvnCommitTarget::ConflictHelp(_) => self.flash(t!("svn-conflict-external-help")),
            SvnCommitTarget::Fold(row) => {
                if let Some(SvnCommitRow::Dir { dir, .. }) = self.svn_commit_display_row(row) {
                    self.svn.commit.toggle_fold(&dir);
                }
            }
            SvnCommitTarget::ToggleAll => {
                if let Some(status) = &self.svn.status {
                    self.svn.commit.toggle_all(status);
                }
            }
            SvnCommitTarget::PrevConflict => {
                self.svn_jump_conflict(false);
            }
            SvnCommitTarget::NextConflict => {
                self.svn_jump_conflict(true);
            }
            SvnCommitTarget::UndoLast => self.svn_undo_last_ask(),
            SvnCommitTarget::ViewLast => self.svn_view_last_commit(),
            SvnCommitTarget::Commit => self.svn_commit_submit(),
            SvnCommitTarget::Update => self.svn_update(),
            SvnCommitTarget::Cleanup => self.svn_cleanup(),
            SvnCommitTarget::Message => self.focus = Focus::CommitMessage,
        }
        self.request_redraw();
    }

    /// 变更列表第 `row` 行（按下标，冲突、更改、未纳入版本控制依次排）：目录行用它响应折叠。
    pub(crate) fn svn_commit_display_row(&self, row: usize) -> Option<SvnCommitRow> {
        let (conflicted, changed, unversioned) = self.svn_commit_rows();
        let mut all = conflicted;
        all.extend(changed);
        all.extend(unversioned);
        all.into_iter().nth(row)
    }

    /// 状态第 `index` 条的文件路径（文件行按状态条目的下标命中，与 git 的提交列表相同）。
    pub(crate) fn svn_commit_row_at(&self, index: usize) -> Option<PathBuf> {
        self.svn
            .status
            .as_ref()?
            .entries
            .get(index)
            .map(|entry| entry.path.clone())
    }

    /// 冲突 `index` 是否仅为文本冲突，因而适用 `mine-conflict` 等内容选择。
    pub(crate) fn svn_text_conflict_at(&self, index: usize) -> bool {
        let Some(status) = self.svn.status.as_ref() else {
            return false;
        };
        let Some(path) = status.entries.get(index).map(|entry| entry.path.as_path()) else {
            return false;
        };
        status
            .text_conflicts
            .iter()
            .any(|conflict| conflict == path)
            && !status
                .property_conflicts
                .iter()
                .any(|conflict| conflict == path)
            && !status
                .tree_conflicts
                .iter()
                .any(|conflict| conflict == path)
    }

    /// 冲突 `index` 是属性、树或未分类冲突，需提示使用专门的 SVN 冲突工具。
    pub(crate) fn svn_external_conflict_at(&self, index: usize) -> bool {
        let Some(status) = self.svn.status.as_ref() else {
            return false;
        };
        let Some(path) = status.entries.get(index).map(|entry| entry.path.as_path()) else {
            return false;
        };
        status
            .property_conflicts
            .iter()
            .any(|conflict| conflict == path)
            || status
                .tree_conflicts
                .iter()
                .any(|conflict| conflict == path)
            || !status
                .text_conflicts
                .iter()
                .any(|conflict| conflict == path)
    }

    /// 菜单里对 SVN 提交视图文件 `index`（状态条目的下标）选中的命令：经 [`SvnCommitTarget`]
    /// 复用文件行的处理（还原、删除先确认；见 [`crate::view::svn_commit`]）。
    pub(in crate::app) fn run_svn_commit_file_command(
        &mut self,
        command: crate::app::input::context_menu::MenuCommand,
        index: usize,
    ) {
        use crate::app::input::context_menu::MenuCommand;
        let target = match command {
            MenuCommand::SvnShowDiff => SvnCommitTarget::OpenFile(index),
            MenuCommand::SvnConflictHelp => {
                if self.svn_external_conflict_at(index) {
                    SvnCommitTarget::ConflictHelp(index)
                } else {
                    return;
                }
            }
            MenuCommand::SvnRevertFile => SvnCommitTarget::Revert(index),
            MenuCommand::SvnDeleteFile => SvnCommitTarget::Delete(index),
            MenuCommand::SvnAddFile => SvnCommitTarget::Add(index),
            MenuCommand::SvnResolve(accept) => SvnCommitTarget::Resolve(index, accept),
            _ => return,
        };
        self.press_svn_commit(target);
    }

    /// 变更列表中各文件行：(内容坐标的纵向位置（组标题、目录、文件各占一格，逻辑像素，与
    /// [`crate::view::svn_commit`] 的绘制一致）、状态条目的下标、路径）。收起的目录下的文件
    /// 不在其中。
    fn svn_commit_file_slots(&self) -> Vec<(f32, usize, PathBuf)> {
        let (conflicted, changed, unversioned) = self.svn_commit_rows();
        let mut slots = Vec::new();
        let mut y = 0.0;
        for rows in [&conflicted, &changed, &unversioned] {
            if rows.is_empty() {
                continue;
            }
            y += crate::app::svn::commit::GROUP;
            for row in rows {
                match row {
                    SvnCommitRow::Dir { .. } => y += crate::app::svn::commit::ROW,
                    SvnCommitRow::File { index, .. } => {
                        if let Some(path) = self.svn_commit_row_at(*index) {
                            slots.push((y, *index, path));
                        }
                        y += crate::app::svn::commit::ROW;
                    }
                }
            }
        }
        slots
    }

    /// 处理改动列表中的按键：`↑` `↓` `Home` `End` 在文件行之间移动选中，空格切换选中文件的
    /// 勾选，`Esc` 回编辑区；`⌘↓` 在 [`App::on_key_svn_commit_list`] 里打开差异。
    pub(in crate::app) fn svn_commit_list_key(&mut self, key: &Key) {
        let slots = self.svn_commit_file_slots();
        if slots.is_empty() {
            return;
        }
        let last = slots.len() - 1;
        // 选中文件在文件行中的位置；没有选中或被折叠看不见时为 `None`。
        let at = self.svn.commit.selected.as_ref().and_then(|selected| {
            slots
                .iter()
                .position(|(_, _, path)| path.as_path() == selected.as_path())
        });
        // 没有可见的选中：`↓` 从第一个文件开始，`↑` 从最后一个文件开始。
        let moved = match key {
            Key::Named(NamedKey::ArrowDown) => Some(at.map_or(0, |i| (i + 1).min(last))),
            Key::Named(NamedKey::ArrowUp) => Some(at.map_or(last, |i| i.saturating_sub(1))),
            Key::Named(NamedKey::Home) => Some(0),
            Key::Named(NamedKey::End) => Some(last),
            _ => None,
        };
        if let Some(next) = moved {
            let (_, _, path) = &slots[next];
            self.svn.commit.selected = Some(path.clone());
            self.svn_reveal_selection(next, &slots);
        }
        match key {
            Key::Named(NamedKey::Space) => {
                if let Some(i) = at {
                    let path = slots[i].2.clone();
                    self.svn_commit_toggle(&path);
                }
            }
            Key::Named(NamedKey::Escape) if self.editor.active.is_some() => {
                self.focus = Focus::Editor;
            }
            _ => {}
        }
        self.request_redraw();
    }

    /// 处理改动列表中的按键；`⌘↓`（Windows、Linux 的 `Ctrl+↓`）打开选中文件的差异，与点
    /// 文件行（[`SvnCommitTarget::OpenFile`]）相同。
    pub(in crate::app) fn on_key_svn_commit_list(&mut self, event: &KeyEvent) {
        // 修饰键在指针状态里（键盘的 `ModifiersChanged` 先到），见 `crate::app::input::keyboard`。
        if event.state == winit::event::ElementState::Pressed
            && event.logical_key == Key::Named(NamedKey::ArrowDown)
            && self.pointer.modifiers.super_key()
        {
            self.svn_open_selected_diff();
            return;
        }
        self.svn_commit_list_key(&event.logical_key);
    }

    /// `⌘↓`：打开选中文件的差异；没有选中的文件时不动。
    pub(in crate::app) fn svn_open_selected_diff(&mut self) {
        if let Some(path) = self.svn.commit.selected.clone() {
            self.fetch_changes(&path, crate::app::git::Target::Open);
        }
        self.request_redraw();
    }

    /// 让文件行 `next`（[`App::svn_commit_file_slots`] 的下标）进入可视区域：选中的行在视口
    /// 上方时滚到它的上一行，在下方时滚到视口内，与 git 的改动列表同一取舍。
    fn svn_reveal_selection(&mut self, next: usize, slots: &[(f32, usize, PathBuf)]) {
        let (y, ..) = slots[next];
        let parts = self.svn_commit_parts();
        let max = (self.svn_commit_content_high() - parts.list.h).max(0.0);
        if y < self.svn.commit.scroll {
            self.svn.commit.scroll = (y - crate::app::svn::commit::ROW).max(0.0);
        } else if y + crate::app::svn::commit::ROW > self.svn.commit.scroll + parts.list.h {
            self.svn.commit.scroll = (y + crate::app::svn::commit::ROW - parts.list.h).min(max);
        }
    }

    /// SVN 提交信息里的按键：⌘↩ 提交、↩ 换行、`Esc` 回编辑器，其余交给输入框的通用处理。
    pub(in crate::app) fn on_key_svn_message(&mut self, event: &KeyEvent, base: &str, cmd: bool) {
        if event.state != winit::event::ElementState::Pressed {
            return;
        }
        match event.logical_key {
            Key::Named(NamedKey::Enter) if cmd => self.svn_commit_submit(),
            Key::Named(NamedKey::Enter) => self.edit_field(|f| f.insert("\n")),
            Key::Named(NamedKey::Escape) => {
                self.ime.field_preedit.clear();
                self.focus = Focus::Editor;
            }
            _ => self.on_key_field(event, base, cmd),
        }
        self.request_redraw();
    }

    /// `path` 是否在当前开启的 SVN 工作副本中（SVN 模块开着且不在 Git 仓库里）。
    pub(in crate::app) fn svn_in_working_copy(&self, path: &Path) -> bool {
        self.svn_enabled()
            && self
                .git
                .root
                .as_deref()
                .is_none_or(|git_root| !path.starts_with(git_root))
            && self
                .svn
                .root
                .as_deref()
                .is_some_and(|root| path.starts_with(root))
    }

    /// 右键点在 SVN 提交视图的一个文件行上：选中它（焦点给列表），返回状态条目的下标。
    pub(in crate::app) fn svn_commit_context_target(&mut self, x: f32, y: f32) -> Option<usize> {
        if !self.svn_commit_shown() {
            return None;
        }
        let index = match crate::layout::hit(&self.hits.svn_commit, x, y)? {
            SvnCommitTarget::OpenFile(i)
            | SvnCommitTarget::Pick(i)
            | SvnCommitTarget::Revert(i)
            | SvnCommitTarget::Delete(i)
            | SvnCommitTarget::Add(i)
            | SvnCommitTarget::Resolve(i, _)
            | SvnCommitTarget::ConflictHelp(i) => i,
            _ => return None,
        };
        self.svn.status.as_ref()?.entries.get(index)?;
        self.focus = Focus::CommitList;
        self.svn.commit.selected = self.svn_commit_row_at(index);
        Some(index)
    }

    /// SVN 提交视图的文件菜单：菜单项按该文件的变化过滤（冲突三项解决、未跟踪加入、
    /// 其余还原、标记删除）；命令经 `press_svn_commit` 复用文件行的处理。
    pub(in crate::app) fn svn_commit_file_menu(
        &self,
        index: usize,
    ) -> Vec<crate::app::input::context_menu::MenuEntry> {
        use crate::app::input::context_menu::{MenuCommand, MenuEntry};
        let change = self
            .svn
            .status
            .as_ref()
            .and_then(|s| s.entries.get(index))
            .and_then(|e| e.unstaged);
        match change {
            Some(Change::Conflicted) if self.svn_text_conflict_at(index) => vec![
                MenuEntry::Item(MenuCommand::SvnShowDiff, true),
                MenuEntry::Separator,
                MenuEntry::Item(MenuCommand::SvnResolve("mine-conflict"), true),
                MenuEntry::Item(MenuCommand::SvnResolve("theirs-conflict"), true),
                MenuEntry::Item(MenuCommand::SvnResolve("working"), true),
            ],
            Some(Change::Conflicted) => vec![
                MenuEntry::Item(MenuCommand::SvnShowDiff, true),
                MenuEntry::Separator,
                MenuEntry::Item(MenuCommand::SvnConflictHelp, true),
            ],
            Some(Change::Untracked) => vec![MenuEntry::Item(MenuCommand::SvnAddFile, true)],
            Some(_) => vec![
                MenuEntry::Item(MenuCommand::SvnShowDiff, true),
                MenuEntry::Separator,
                MenuEntry::Item(MenuCommand::SvnRevertFile, true),
                MenuEntry::Item(MenuCommand::SvnDeleteFile, true),
            ],
            None => vec![],
        }
    }
}
