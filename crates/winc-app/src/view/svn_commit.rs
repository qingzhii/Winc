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

    // 底部提交条：信息框与提交按钮。
    draw_footer(app, frame, parts.footer)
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
fn draw_footer(app: &mut App, frame: &mut Frame<'_>, rect: Rect) -> Option<Rect> {
    let p = app.palette;
    let size = app.fonts.ui;
    frame.rect(Rect::new(rect.x, rect.y, rect.w, 1.0), p.separator);
    let focused = app.focus == Focus::CommitMessage && app.svn_message_shown();
    let label: Cow<'_, str> = Cow::Borrowed(t!("svn-commit-button"));
    let button_w = frame.measure(FontKind::Ui, size, &label) + 24.0;
    let field = Rect::new(
        rect.x + LEAD,
        rect.y + 8.0,
        (rect.w - LEAD * 2.0 - button_w - 8.0).max(0.0),
        rect.h - 16.0,
    );
    // 信息框：底色与边框。边框始终画（未聚焦用分隔色），聚焦时用强调色——没有边框时
    // 空的信息框会和侧栏背景融为一体，看起来不存在。
    frame.rect_clipped(field, p.sidebar_bg, 4.0, rect);
    frame.rect_clipped(field, if focused { p.accent } else { p.border }, 4.0, rect);
    let text = app.svn.commit.message.text();
    let line_h = crate::app::svn::commit::MESSAGE_ROW;
    let scroll = app.svn.commit.message.view.scroll;
    let mut caret = None;
    let text_clip = Rect::new(
        field.x + 8.0,
        field.y + 6.0,
        (field.w - 12.0).max(0.0),
        field.h - 12.0,
    );
    if text.is_empty() {
        // 占位文字：空的信息框没有它就看不见。
        ui_text(
            frame,
            app,
            text_clip.x,
            field,
            t!("svn-commit-placeholder"),
            p.text_dim,
            text_clip,
        );
        if focused {
            caret = Some(Rect::new(text_clip.x, field.y + 6.0, 1.5, line_h - 4.0));
        }
    } else {
        let lines: Vec<&str> = text.split('\n').collect();
        for (i, line) in lines.iter().enumerate() {
            let row = Rect::new(
                text_clip.x,
                field.y + 6.0 + i as f32 * line_h - scroll,
                text_clip.w,
                line_h,
            );
            if row.bottom() < field.y || row.y > field.bottom() {
                continue;
            }
            ui_text(frame, app, row.x, row, line, p.text, text_clip);
            // 光标画在最后一行的文字末尾。
            if focused && i + 1 == lines.len() {
                let x = row.x + frame.measure(FontKind::Ui, size, line);
                caret = Some(Rect::new(x, row.y + 2.0, 1.5, line_h - 4.0));
            }
        }
    }
    app.hits.svn_commit.push((field, SvnCommitTarget::Message));
    // 提交按钮：可以提交时用强调色，否则灰。
    let (count, ok) = svn_commit_count(app);
    let enabled = ok && !app.svn.commit.running;
    let label = match count {
        Some(n) if n > 0 => Cow::Owned(format!("{label} ({n})")),
        _ => Cow::Borrowed(t!("svn-commit-button")),
    };
    let button = Rect::new(
        rect.right() - LEAD - button_w,
        rect.y + (rect.h - (crate::app::svn::commit::FOOTER - 16.0)) / 2.0,
        button_w,
        crate::app::svn::commit::FOOTER - 16.0,
    );
    frame.rect_clipped(button, if enabled { p.git_added } else { p.hover }, 4.0, rect);
    let label_w = frame.measure(FontKind::Ui, size, &label);
    ui_text(
        frame,
        app,
        button.x + (button.w - label_w) / 2.0,
        button,
        &label,
        if enabled { p.sidebar_bg } else { p.text_dim },
        rect,
    );
    app.hits.svn_commit.push((button, SvnCommitTarget::Commit));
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
