//! 在文件中跳转 SVN 冲突标记：含 `<<<<<<<`、`=======`、`>>>>>>>` 标记的文件打开时，识别其中的
//! 各段冲突（[`winc_editor::git::merge::find_conflicts`]，与 git 的合并识别同一套），提供
//! 上一处、下一处的跳转。
//!
//! 入口在提交视图冲突组的标题行（[`crate::view::svn_commit`]）：当前文件里有冲突标记时，
//! 标题行右端出现上一处、下一处两个箭头按钮；`⌘⌥↑`／`⌘⌥↓`（[`crate::keymap::Action::
//! PreviousDifference`]、`NextDifference`）同样在这类文件里跳。解决冲突本身在提交视图的
//! 冲突文件行上发起（`svn resolve --accept`），与 git 的合并卡片（[`crate::app::git::merge`]）
//! 不同，这里不提供采用一侧的按钮。

use std::sync::Arc;

use winc_core::Lines;
use winc_editor::DocumentId;
use winc_editor::git::merge::{self, Conflict};
use winc_i18n::t;

use crate::app::App;
use crate::app::scroll::set_scroll_line;

/// 冲突标记识别的状态。
#[derive(Default)]
pub(crate) struct SvnMergeState {
    /// 识别出的冲突，按（文档，版本号）缓存，文档不变时无需每帧重新扫描；与 git 的
    /// [`crate::app::git::merge::MergeState`] 同一形态。
    cache: Option<(DocumentId, u64, Arc<Vec<Conflict>>)>,
}

impl App {
    /// 返回第 `index` 个标签中的冲突标记。
    ///
    /// SVN 模块关闭、标签不显示文本或文档为大文件时没有冲突。
    pub(crate) fn svn_conflicts(&mut self, index: usize) -> Arc<Vec<Conflict>> {
        let Some(doc) = self.editor.documents.get(index) else {
            return Arc::default();
        };
        let key = (doc.id, doc.revision);
        if let Some((id, revision, found)) = &self.svn.merge.cache
            && (*id, *revision) == key
        {
            return found.clone();
        }
        let found = match doc.text().rope() {
            Some(rope) if self.svn_vcs_active() && doc.shows_text() => {
                Arc::new(merge::find_conflicts(rope))
            }
            _ => Arc::default(),
        };
        self.svn.merge.cache = Some((key.0, key.1, found.clone()));
        found
    }

    /// 跳到当前文件的下一段（`forward`）或上一段冲突标记：光标移到 `<<<<<<<` 那一行，滚动
    /// 保持它在视口里。
    ///
    /// 当前文件没有冲突标记时返回 `false`（[`crate::keymap::Action::NextDifference`] 换下一种
    /// 跳转），与 git 的 [`crate::app::git::merge`] 同一约定。
    pub(in crate::app) fn svn_jump_conflict(&mut self, forward: bool) -> bool {
        let Some(index) = self.editor.active else {
            return false;
        };
        let conflicts = self.svn_conflicts(index);
        if conflicts.is_empty() {
            return false;
        }
        let doc = &self.editor.documents[index];
        let caret = doc.text().pos_to_line_col(doc.selection.head).0;
        let target = if forward {
            conflicts.iter().find(|c| c.start > caret)
        } else {
            conflicts.iter().rev().find(|c| c.end < caret)
        };
        match target {
            Some(conflict) => {
                let pos = doc.text().line_start(conflict.start);
                self.select(pos, pos);
                let doc = &mut self.editor.documents[index];
                let row = doc.row_of(conflict.start);
                set_scroll_line(doc, row.saturating_sub(3) as f64);
                self.clamp_scroll();
            }
            None if forward => self.flash(t!("git-merge-no-next")),
            None => self.flash(t!("git-merge-no-previous")),
        }
        true
    }
}
