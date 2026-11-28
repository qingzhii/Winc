//! SVN 提交视图的状态与动作：变更列表的勾选、提交信息的输入，以及提交和文件操作的发起。
//!
//! 与 Git 的提交视图（[`crate::app::git::commit`]）同一形态的界面，但按 svn 的模型精简：
//! 没有暂存区，全部改动按「冲突、更改、未纳入版本控制」三组列出；默认勾选全部文件，
//! 用户取消勾选的记下来。绘制见 [`crate::view::svn_commit`]。

use std::collections::HashSet;
use std::path::PathBuf;

use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use crate::app::svn::Operation;
use crate::app::{App, Focus, UserEvent, MESSAGE_LINE, MESSAGE_PAD};
use crate::field::TextField;
use winc_render::Rect;
use crate::theme::{SIDEBAR_HEADER, TOP_BAR_END};
use winc_i18n::t;

/// 标题行（修订版本与更新、清理按钮）的行高（逻辑像素）。
pub(crate) const TITLE: f32 = 32.0;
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
/// 提交信息框显示的行数范围（行）：空的信息也有两行高，与 git 相同。
const MESSAGE_MIN_LINES: usize = 2;
const MESSAGE_MAX_LINES: usize = 6;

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
    /// `working`）解决该行（列表中的下标）的冲突。
    Resolve(usize, &'static str),
    /// 底部的提交按钮：提交勾选的文件。
    Commit,
    /// 标题行的「更新」：更新工作副本到最新修订版本。
    Update,
    /// 标题行的「清理」：清理工作副本的残留锁。
    Cleanup,
    /// 底部的提交信息输入框。
    Message,
}

/// 提交视图的状态。
#[derive(Default)]
pub(crate) struct SvnCommitState {
    /// 用户取消勾选的文件：列表默认全部勾选，只记去掉的（新文件出现时自动是勾上的）。
    unpicked: HashSet<PathBuf>,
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
    /// 变更列表（不含标题行，含组标题）。
    pub list: Rect,
    /// 提交卡片：整张卡片就是提交信息的输入框（git 的提交卡片同一形态）。
    pub card: Rect,
    /// 卡片中的信息文字区。
    pub message: Rect,
    /// 卡片内信息区下方的一行：提交按钮。
    pub button_row: Rect,
}



/// 变更列表的一行：文件与它的状态（提交视图按行绘制、按行命中）。
pub(crate) struct SvnCommitRow {
    /// 文件的绝对路径。
    pub path: PathBuf,
    /// 该文件的变化。
    pub change: winc_editor::git::Change,
    /// 是否已勾选。
    pub picked: bool,
}

impl SvnCommitState {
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

    /// 提交视图的各行，分三组：冲突、更改、未纳入版本控制。按工作副本的树序排列；
    /// 状态还没读到时各组为空（绘制「正在读取」）。
    pub(crate) fn svn_commit_rows(
        &self,
    ) -> (
        Vec<SvnCommitRow>,
        Vec<SvnCommitRow>,
        Vec<SvnCommitRow>,
    ) {
        let mut conflicted = Vec::new();
        let mut changed = Vec::new();
        let mut unversioned = Vec::new();
        if let Some(status) = &self.svn.status {
            for entry in &status.entries {
                let Some(change) = entry.unstaged else {
                    continue;
                };
                let row = SvnCommitRow {
                    path: entry.path.clone(),
                    change,
                    picked: self.svn.commit.picked(&entry.path),
                };
                match change {
                    winc_editor::git::Change::Conflicted => conflicted.push(row),
                    winc_editor::git::Change::Untracked => unversioned.push(row),
                    _ => changed.push(row),
                }
            }
        }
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
        if !self.svn_commit_shown() || self.svn.commit.running {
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
        let picked: Vec<PathBuf> = status
            .entries
            .iter()
            .filter(|entry| self.svn.commit.picked(&entry.path) && entry.unstaged.is_some())
            .map(|entry| entry.path.clone())
            .collect();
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
                // 未纳入版本控制的文件先加入，失败时中止；再提交勾选的全部文件。
                Ok(svn) => match svn.add(&root, &unversioned, &cancel) {
                    Ok(()) => {
                        Operation::Committed(svn.commit(&root, &message, &picked, &cancel, None).map(|_| ()))
                    }
                    Err(e) => Operation::Committed(Err(e)),
                },
                Err(e) => Operation::Committed(Err(e)),
            };
            let _ = sender.send(outcome);
        });
        self.request_redraw();
    }

    /// 提交完成后收尾：提示、清空信息、记入历史、刷新状态。
    pub(super) fn svn_commit_finished(&mut self, result: Result<(), String>) {
        self.svn.commit.running = false;
        match result {
            Ok(()) => {
                let message = self.svn.commit.message.text().trim().to_owned();
                if !message.is_empty() {
                    self.update_state(move |state| state.remember_commit_message(&message));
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
        if !self.svn_enabled() || self.svn.operating {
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
        let card_h = message_h + FOOTER_GAP + FOOTER_H + CARD_INSET;
        let card = Rect::new(inner_x, panel.bottom() - MARGIN - card_h, inner_w, card_h);
        let message = Rect::new(card.x, card.y, card.w, message_h);
        let button_row = Rect::new(
            card.x + CARD_INSET,
            message.bottom() + FOOTER_GAP,
            (card.w - 2.0 * CARD_INSET).max(0.0),
            FOOTER_H,
        );
        let list = Rect::new(
            title.x,
            title.bottom(),
            title.w,
            (card.y - crate::theme::SIDEBAR_LIST_GAP - title.bottom()).max(0.0),
        );
        SvnCommitParts {
            title,
            list,
            card,
            message,
            button_row,
        }
    }

    /// 变更列表的内容高度（逻辑像素）：三组的组标题与各文件行。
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
                    self.svn_commit_toggle(&path);
                }
            }
            SvnCommitTarget::OpenFile(row) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.focus = Focus::Editor;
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
                    self.svn_run_paths(vec![path], |svn, root, paths, cancel| match svn.add(root, paths, cancel) {
                        Ok(()) => Operation::Added(Ok(())),
                        Err(e) => Operation::Failed(e),
                    });
                }
            }
            SvnCommitTarget::Resolve(row, accept) => {
                if let Some(path) = self.svn_commit_row_at(row) {
                    self.svn_run_paths(vec![path], |svn, root, paths, cancel| match svn.resolve(root, paths, accept, cancel) {
                        Ok(()) => Operation::Resolved(Ok(())),
                        Err(e) => Operation::Failed(e),
                    });
                }
            }
            SvnCommitTarget::Commit => self.svn_commit_submit(),
            SvnCommitTarget::Update => self.svn_update(),
            SvnCommitTarget::Cleanup => self.svn_cleanup(),
            SvnCommitTarget::Message => self.focus = Focus::CommitMessage,
        }
        self.request_redraw();
    }

    /// 列表第 `row` 行（按下标，冲突、更改、未纳入版本控制依次排）的文件路径。
    pub(crate) fn svn_commit_row_at(&self, row: usize) -> Option<PathBuf> {
        let (conflicted, changed, unversioned) = self.svn_commit_rows();
        let mut all = conflicted;
        all.extend(changed);
        all.extend(unversioned);
        all.into_iter().nth(row).map(|r| r.path)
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
}
