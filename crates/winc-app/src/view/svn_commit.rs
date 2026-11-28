//! 侧栏的 SVN 提交视图：标题行（修订版本与更新、清理按钮）、按「冲突、更改、未纳入版本控制」
//! 分组的变更列表（可滚动），以及底部的提交信息框（随内容长高，最多四行）和提交按钮。
//!
//! 与 Git 的提交视图（[`crate::view::git::commit`]）同一位置的界面：每个文件占一行，左端勾选框
//! （默认勾选），其后状态字母与文件名；悬停时行尾出现该文件可用的操作按钮。布局由
//! [`crate::app::svn::commit::SvnCommitParts`] 给出，绘制与滚轮共用同一份坐标。坐标均为逻辑像素。

use std::borrow::Cow;
use std::path::PathBuf;

use winc_editor::git::Change;
use winc_i18n::t;

use crate::app::svn::commit::{SvnCommitRow, SvnCommitTarget};
use crate::app::{App, Focus, Hover};
use crate::icons;
use winc_render::FontKind;
use crate::view::workspace::sidebar::git_color;
use crate::view::*;

/// 勾选框的边长（逻辑像素）。
const CHECK: f32 = 12.0;
/// 行内容的左缩进（逻辑像素）：勾选框左边留白。
const LEAD: f32 = 10.0;
/// 勾选框与状态字母之间的间隔（逻辑像素）。
const GAP: f32 = 8.0;

/// 绘制 SVN 提交视图，返回提交信息里光标的矩形（供输入法定位候选框）。
pub(in crate::view) fn draw_svn_commit(app: &mut App, frame: &mut Frame<'_>) -> Option<Rect> {
    let parts = app.svn_commit_parts();
    app.hits.svn_commit.clear();

    draw_title(app, frame, parts.title);

    // 变更列表：滚动位置按内容的高度收紧，组标题随内容一起滚动。
    // 列表的下沿在卡片上方留出与组标题相同的间隔。
    let content_high = app.svn_commit_content_high();
    let max_scroll = (content_high - parts.list.h).max(0.0);
    let scroll = app.svn.commit.scroll.min(max_scroll);
    let rows_area = parts.list;
    let (conflicted, changed, unversioned) = app.svn_commit_rows();
    let total = conflicted.len() + changed.len() + unversioned.len();
    let p = app.palette;
    let mut y = rows_area.y - scroll;
    let mut row_index = 0usize;
    draw_group(
        app,
        frame,
        &mut y,
        rows_area,
        t!("svn-group-conflicted"),
        &conflicted,
        &mut row_index,
    );
    draw_group(
        app,
        frame,
        &mut y,
        rows_area,
        t!("svn-group-changed"),
        &changed,
        &mut row_index,
    );
    draw_group(
        app,
        frame,
        &mut y,
        rows_area,
        t!("svn-group-unversioned"),
        &unversioned,
        &mut row_index,
    );
    if total == 0 && app.svn.status.is_some() {
        ui_text_small(
            frame,
            app,
            rows_area.x + LEAD,
            rows_area,
            t!("svn-no-changes"),
            p.text_dim,
            rows_area,
        );
    }
    if total > row_index {
        let text = t!("svn-more-rows", count = total - row_index);
        ui_text_small(
            frame,
            app,
            rows_area.x + LEAD,
            Rect::new(
                rows_area.x,
                (rows_area.bottom() - 20.0).max(rows_area.y),
                rows_area.w,
                20.0,
            ),
            &text,
            p.text_dim,
            rows_area,
        );
    }

    // 滚动条：内容超高时显示在列表的右缘。
    if let Some(thumb) = scrollbar_thumb(rows_area, scroll, content_high + 0.0) {
        frame.rect(thumb, p.scrollbar);
    }

    // 底部的提交卡片：整张卡片就是提交信息的输入框，底行是提交按钮。
    draw_footer(app, frame, &parts)
}

/// 标题行：左端「SVN」与修订版本，右端「更新」「清理」按钮。
fn draw_title(app: &mut App, frame: &mut Frame<'_>, rect: Rect) {
    let p = app.palette;
    let size = app.fonts.ui;
    let mut x = rect.x + LEAD;
    ui_text(frame, app, x, rect, "SVN", p.text, rect);
    x += frame.measure(FontKind::Ui, size, "SVN") + 8.0;
    if let Some(revision) = app.svn_commit_revision_text() {
        ui_text(frame, app, x, rect, &revision, p.text_dim, rect);
    }
    // 右端的两个文字按钮：更新、清理；操作进行中时「更新」淡显。
    let mut right = rect.right() - LEAD;
    for (key, target) in [
        (t!("svn-cleanup").to_owned(), SvnCommitTarget::Cleanup),
        (t!("svn-update").to_owned(), SvnCommitTarget::Update),
    ] {
        let w = frame.measure(FontKind::Ui, size, &key) + 12.0;
        let button = Rect::new(right - w, rect.y + (rect.h - 26.0) / 2.0, w, 26.0);
        let dim = app.svn.commit.running && target == SvnCommitTarget::Update;
        ui_text(
            frame,
            app,
            button.x + 6.0,
            rect,
            &key,
            if dim { p.text_dim } else { p.text },
            rect,
        );
        app.hits.svn_commit.push((button, target));
        right = button.x - 10.0;
    }
}

/// 一组标题与它的各行；`y` 是当前的绘制位置（滚动区域的坐标，已减去滚动量）。
///
/// 只绘制落在可视区域内（`area`）的部分，行下标按全部行连续编号（命中目标用它找文件）。
fn draw_group(
    app: &mut App,
    frame: &mut Frame<'_>,
    y: &mut f32,
    area: Rect,
    title: &str,
    rows: &[SvnCommitRow],
    row_index: &mut usize,
) {
    if rows.is_empty() {
        return;
    }
    let group_h = crate::app::svn::commit::GROUP;
    let group = Rect::new(area.x, *y, area.w, group_h);
    if group.bottom() > area.y && group.y < area.bottom() {
        let p = app.palette;
        let text = format!("{title} ({})", rows.len());
        ui_text_small(frame, app, area.x + LEAD, group, &text, p.text_dim, area);
    }
    *y += group_h;
    let row_h = crate::app::svn::commit::ROW;
    for row in rows {
        let rect = Rect::new(area.x, *y, area.w, row_h);
        *y += row_h;
        if rect.bottom() <= area.y || rect.y >= area.bottom() {
            continue;
        }
        draw_row(app, frame, rect, row, *row_index, area);
        *row_index += 1;
    }
}

/// 一行文件：勾选框、状态字母、文件名；悬停时行尾显示该文件可用的操作。
fn draw_row(
    app: &mut App,
    frame: &mut Frame<'_>,
    rect: Rect,
    row: &SvnCommitRow,
    index: usize,
    clip: Rect,
) {
    let p = app.palette;
    let size = app.fonts.ui;
    let hovered = matches!(
        app.pointer.hover,
        Hover::SvnCommit(SvnCommitTarget::OpenFile(i)) | Hover::SvnCommit(SvnCommitTarget::Pick(i))
            if i == index
    );

    if hovered {
        frame.rect_clipped(rect, p.hover, 0.0, clip);
    }

    // 勾选框。
    let cy = rect.y + crate::app::svn::commit::ROW / 2.0;
    let check = Rect::new(rect.x + LEAD, cy - CHECK / 2.0, CHECK, CHECK);
    frame.rect_clipped(check, p.sidebar_bg, CHECK / 2.0, clip);
    if row.picked {
        frame.rect_clipped(check, p.git_added, CHECK / 2.0, clip);
        icons::check(
            frame,
            (check.x + CHECK / 2.0, check.y + CHECK / 2.0),
            8.0,
            p.sidebar_bg,
            clip,
        );
    }
    app.hits.svn_commit.push((check, SvnCommitTarget::Pick(index)));

    // 状态字母与文件名。
    let letter_x = check.right() + GAP;
    let letter = row.change.letter().to_string();
    let letter_w = frame.measure(FontKind::Ui, size, &letter);
    ui_text(frame, app, letter_x, rect, &letter, git_color(p, row.change), clip);
    let name = winc_editor::display_name(&row.path);
    let name_x = letter_x + letter_w + GAP;
    let name_w = (rect.right() - name_x - 4.0).max(0.0);
    ui_text(
        frame,
        app,
        name_x,
        rect,
        &name,
        p.text,
        Rect::new(name_x, rect.y, name_w, rect.h),
    );
    // 名字与整行的可点击区域（打开差异）。
    let open = Rect::new(rect.x, rect.y, (name_x + name_w - rect.x).max(0.0), rect.h);
    app.hits.svn_commit.push((open, SvnCommitTarget::OpenFile(index)));

    // 悬停时行尾的操作按钮。
    if hovered {
        let buttons: Vec<(Cow<'_, str>, SvnCommitTarget)> = match row.change {
            Change::Untracked => {
                vec![(Cow::Borrowed(t!("svn-add")), SvnCommitTarget::Add(index))]
            }
            Change::Conflicted => vec![
                (
                    Cow::Borrowed(t!("svn-resolve-mine")),
                    SvnCommitTarget::Resolve(index, "mine-conflict"),
                ),
                (
                    Cow::Borrowed(t!("svn-resolve-theirs")),
                    SvnCommitTarget::Resolve(index, "theirs-conflict"),
                ),
                (
                    Cow::Borrowed(t!("svn-resolve-working")),
                    SvnCommitTarget::Resolve(index, "working"),
                ),
            ],
            _ => vec![
                (Cow::Borrowed(t!("svn-delete")), SvnCommitTarget::Delete(index)),
                (Cow::Borrowed(t!("svn-revert")), SvnCommitTarget::Revert(index)),
            ],
        };
        let mut right = rect.right() - 8.0;
        for (label, target) in buttons {
            let w = frame.measure(FontKind::Ui, size, &label) + 10.0;
            let button = Rect::new(right - w, cy - 11.0, w, 22.0);
            frame.rect_clipped(button, p.hover, 4.0, clip);
            ui_text(frame, app, button.x + 5.0, rect, &label, p.text, clip);
            app.hits.svn_commit.push((button, target));
            right = button.x - 6.0;
        }
    }
}

/// 底部提交条：提交信息输入框（随内容长高，最多四行）与提交按钮，返回信息框中光标的矩形。
///
/// 信息按行绘制（换行符分隔），超出框高的行不显示；框内的滚动由滚轮处理（见
/// [`crate::app::scroll::target::ScrollTarget::SvnCommitMessage`]）。输入框内的光标不随移动键
/// 变化，只画在文字的末尾。
/// 绘制提交卡片：整张卡片就是提交信息的输入框（折行、组字和光标用 git 提交卡片同一套
/// 管线），底行右边是提交按钮。返回信息里光标的矩形（供输入法定位候选框）。
///
/// 卡片平时铺一层比侧栏深一点的中性色、无边框；聚焦时换成编辑区底色加强调色外环
/// （[`field_box`]），与搜索框、git 的提交卡片一致。
fn draw_footer(
    app: &mut App,
    frame: &mut Frame<'_>,
    parts: &crate::app::svn::commit::SvnCommitParts,
) -> Option<Rect> {
    let p = app.palette;
    let focused = app.focus == Focus::CommitMessage && app.svn_message_shown();
    field_box(app, frame, parts.card, p.sidebar_bg, focused, false);

    // 折行：宽度按信息文字区的内边距算（与 git 的 `message_area` 相同的内缩）。
    let side = crate::app::MESSAGE_PAD
        + (crate::app::svn::commit::MESSAGE_ROW - app.fonts.ui).max(0.0) / 2.0;
    let width = (parts.message.w - 2.0 * side).max(0.0);
    let mut field = std::mem::take(&mut app.svn.commit.message);
    let wrap = wrap_area_field(app, frame, width, &mut field, focused);
    app.svn.commit.message_lines = wrap.lines();
    app.svn.commit.message = field;

    let key = if cfg!(target_os = "macos") { "⌘↩" } else { "Ctrl+Enter" };
    let placeholder = t!("svn-commit-placeholder", key = key);
    let mut field = std::mem::take(&mut app.svn.commit.message);
    let caret = frame.within(parts.card, |frame| {
        draw_area_field(app, frame, parts.message, &mut field, wrap, &placeholder, focused)
    });
    app.svn.commit.message = field;
    // 卡片整体响应点击。命中的查找取第一个匹配的区域，因此提交按钮必须排在整张卡片
    // 之前，否则点按钮时命中的是卡片（信息框），按钮永远按不到。

    // 提交按钮：底行右对齐。可以提交时强调色底 + 强调底上的文字；否则淡强调色。
    let (count, ok) = svn_commit_count(app);
    let ready = ok && !app.svn.commit.running;
    let size = app.fonts.ui;
    let label = match count {
        Some(n) if n > 0 => Cow::Owned(format!("{} ({n})", t!("svn-commit-button"))),
        _ => Cow::Borrowed(t!("svn-commit-button")),
    };
    let w = frame.measure(FontKind::Ui, size, &label) + 24.0;
    let button = Rect::new(
        parts.button_row.right() - w,
        parts.button_row.y,
        w,
        parts.button_row.h,
    );
    let (fill, ink) = if ready {
        (p.accent_fill, p.text_on_accent)
    } else {
        (p.accent.alpha(0.12), p.accent.alpha(0.6))
    };
    frame.rounded(button, fill, crate::theme::RADIUS_ROW);
    let label_w = frame.measure(FontKind::Ui, size, &label);
    ui_text(
        frame,
        app,
        button.x + (button.w - label_w) / 2.0,
        button,
        &label,
        ink,
        parts.card,
    );
    // 提交按钮的命中区域排在整张卡片之前（见上）：点按钮命中按钮，点其余区域命中卡片。
    app.hits.svn_commit.push((button, SvnCommitTarget::Commit));
    app.hits.svn_commit.push((parts.card, SvnCommitTarget::Message));
    caret
}

/// 当前勾选的文件数与是否可以提交；不可以提交时按钮置灰。
fn svn_commit_count(app: &App) -> (Option<usize>, bool) {
    let Some(status) = &app.svn.status else {
        return (None, false);
    };
    let picked: Vec<PathBuf> = status
        .entries
        .iter()
        .filter(|entry| app.svn.commit.picked(&entry.path) && entry.unstaged.is_some())
        .map(|entry| entry.path.clone())
        .collect();
    let message_ok = !app.svn.commit.message.text().trim().is_empty();
    (Some(picked.len()), !picked.is_empty() && message_ok)
}
