//! 侧栏的 SVN 提交视图：标题行（修订版本与更新、清理按钮）、按「冲突、更改、未纳入版本控制」
//! 分组的变更列表，以及底部的提交信息框和提交按钮。
//!
//! 与 Git 的提交视图（[`crate::view::git::commit`]）同一位置的界面：每个文件占一行，左端勾选框
//! （默认勾选），其后状态字母与文件名；悬停时行尾出现该文件可用的操作按钮。坐标均为逻辑像素，
//! 列表超出可视高度时截断，末行提示总数（列表的滚动随后续版本接入）。

use std::borrow::Cow;
use std::path::PathBuf;

use winc_editor::git::Change;
use winc_i18n::t;

use crate::app::svn::commit::{SvnCommitRow, SvnCommitTarget};
use crate::app::{App, Focus, Hover};
use crate::icons;
use crate::view::workspace::sidebar::git_color;
use crate::view::*;
use winc_render::Rect;

/// 列表一行的行高（逻辑像素）。
const ROW: f32 = 24.0;
/// 一组标题行的行高（逻辑像素）。
const GROUP: f32 = 26.0;
/// 标题行（修订版本与更新、清理按钮）的行高（逻辑像素）。
const TITLE: f32 = 32.0;
/// 勾选框的边长（逻辑像素）。
const CHECK: f32 = 12.0;
/// 底部提交条的高度（逻辑像素）：信息框和提交按钮所在的一行。
const FOOTER: f32 = 40.0;
/// 行内容的左缩进（逻辑像素）：勾选框左边留白。
const LEAD: f32 = 10.0;
/// 勾选框与状态字母之间的间隔（逻辑像素）。
const GAP: f32 = 8.0;

/// 绘制 SVN 提交视图，返回提交信息里光标的矩形（供输入法定位候选框）。
pub(in crate::view) fn draw_svn_commit(app: &mut App, frame: &mut Frame<'_>) -> Option<Rect> {
    let sidebar = app.layout.sidebar;
    let list_top = app.layout.sidebar_header.bottom();
    let footer = Rect::new(
        sidebar.x,
        sidebar.bottom() - FOOTER,
        sidebar.w,
        FOOTER,
    );
    let list = Rect::new(
        sidebar.x,
        list_top,
        sidebar.w,
        (footer.y - list_top).max(0.0),
    );

    app.hits.svn_commit.clear();

    // 标题行：修订版本、更新与清理按钮。
    let title = Rect::new(list.x, list.y, list.w, TITLE);
    draw_title(app, frame, title);

    // 变更列表：三组，超出可视高度时截断。
    let (conflicted, changed, unversioned) = app.svn_commit_rows();
    let total = conflicted.len() + changed.len() + unversioned.len();
    let rows_area = Rect::new(
        list.x,
        title.bottom(),
        list.w,
        (list.bottom() - title.bottom()).max(0.0),
    );
    let mut y = rows_area.y;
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
    let p = app.palette;
    if total == 0 && app.svn.status.is_some() {
        ui_text_small(
            frame,
            app,
            rows_area.x + LEAD,
            Rect::new(rows_area.x, y, rows_area.w, GROUP.min(rows_area.bottom() - y)),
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
                y,
                rows_area.w,
                GROUP.min((rows_area.bottom() - y).max(0.0)),
            ),
            &text,
            p.text_dim,
            rows_area,
        );
    }

    // 底部提交条：信息框与提交按钮。
    draw_footer(app, frame, footer)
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
        let button = Rect::new(right - w, rect.y + (TITLE - 26.0) / 2.0, w, 26.0);
        let dim = app.svn.commit.running && target == SvnCommitTarget::Update;
        ui_text(frame, app, button.x + 6.0, rect, &key, if dim { p.text_dim } else { p.text }, rect);
        app.hits.svn_commit.push((button, target));
        right = button.x - 10.0;
    }
}

/// 一组标题与它的各行；`y` 是当前的绘制位置，离开时指向下一行。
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
    if *y < area.bottom() {
        let p = app.palette;
        let text = format!("{title} ({})", rows.len());
        ui_text_small(
            frame,
            app,
            area.x + LEAD,
            Rect::new(area.x, *y, area.w, GROUP.min(area.bottom() - *y)),
            &text,
            p.text_dim,
            area,
        );
    }
    *y += GROUP;
    for row in rows {
        if *y + ROW > area.bottom() {
            break;
        }
        draw_row(app, frame, Rect::new(area.x, *y, area.w, ROW), row, *row_index, area);
        *y += ROW;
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
    let cy = rect.y + ROW / 2.0;
    let check = Rect::new(rect.x + LEAD, cy - CHECK / 2.0, CHECK, CHECK);
    frame.rect_clipped(check, p.sidebar_bg, CHECK / 2.0, clip);
    if row.picked {
        frame.rect_clipped(check, p.git_added, CHECK / 2.0, clip);
        icons::check(frame, (check.x + CHECK / 2.0, check.y + CHECK / 2.0), 8.0, p.sidebar_bg, clip);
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
            Change::Untracked => vec![(Cow::Borrowed(t!("svn-add")), SvnCommitTarget::Add(index))],
            Change::Conflicted => Vec::new(),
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

/// 底部提交条：提交信息输入框与提交按钮，返回信息框中光标的矩形（供输入法定位）。
fn draw_footer(app: &mut App, frame: &mut Frame<'_>, rect: Rect) -> Option<Rect> {
    let p = app.palette;
    let size = app.fonts.ui;
    // 顶部分隔线。
    frame.rect(Rect::new(rect.x, rect.y, rect.w, 1.0), p.hover);
    let focused = app.focus == Focus::CommitMessage && app.svn_message_shown();
    let label: Cow<str> = Cow::Borrowed(t!("svn-commit-button"));
    let button_w = frame.measure(FontKind::Ui, size, &label) + 24.0;
    let field = Rect::new(
        rect.x + LEAD,
        rect.y + 8.0,
        (rect.w - LEAD * 2.0 - button_w - 8.0).max(0.0),
        FOOTER - 16.0,
    );
    // 信息框：底色与边框（聚焦时用强调色）。
    frame.rect_clipped(field, p.sidebar_bg, 4.0, rect);
    if focused {
        frame.rect_clipped(field, p.accent, 4.0, rect);
    }
    let text = app.svn.commit.message.text();
    let text_w = frame.measure(FontKind::Ui, size, text);
    ui_text(
        frame,
        app,
        field.x + 8.0,
        field,
        text,
        p.text,
        Rect::new(field.x + 8.0, field.y, (field.w - 12.0).max(0.0), field.h),
    );
    app.hits.svn_commit.push((field, SvnCommitTarget::Message));
    let caret = focused.then(|| {
        Rect::new(field.x + 8.0 + text_w, field.y + 6.0, 1.5, field.h - 12.0)
    });
    // 提交按钮：可以提交时用强调色，否则灰。
    let (count, ok) = svn_commit_count(app);
    let enabled = ok && !app.svn.commit.running;
    let label = match count {
        Some(n) => Cow::Owned(format!("{label} ({n})")),
        None => Cow::Borrowed(t!("svn-commit-button")),
    };
    let button = Rect::new(
        rect.right() - LEAD - button_w,
        rect.y + 8.0,
        button_w,
        FOOTER - 16.0,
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
