//! 侧栏的 SVN 提交视图：标题行（修订版本与更新、清理按钮）、按「冲突、更改、未纳入版本控制」
//! 分组、组内按目录排成树（可折叠）的变更列表（可滚动），以及底部的提交信息框（随内容长高，
//! 最多四行）和提交按钮。
//!
//! 与 Git 的提交视图（[`crate::view::git::commit`]）同一位置的界面：目录行是折叠箭头、目录里
//! 最显眼的变化字母与目录名，点击折叠或展开；文件行左端勾选框（默认勾选），其后状态字母、
//! 文件图标与文件名；悬停时行尾出现该文件可用的操作按钮。布局由
//! [`crate::app::svn::commit::SvnCommitParts`] 给出，绘制与滚轮共用同一份坐标。坐标均为逻辑像素。

use std::borrow::Cow;
use std::f32::consts::FRAC_PI_2;

use winc_editor::git::Change;
use winc_i18n::t;

use crate::app::svn::commit::{SvnCommitRow, SvnCommitTarget};
use crate::app::{App, Focus, Hover};
use crate::icons;
use crate::view::workspace::sidebar::git_color;
use crate::view::*;

/// 勾选框的边长（逻辑像素）。
const CHECK: f32 = 12.0;
/// 行内容的左缩进（逻辑像素）：勾选框左边留白。
const LEAD: f32 = 10.0;
/// 勾选框与状态字母之间的间隔（逻辑像素）。
const GAP: f32 = 8.0;
/// 每深一层目录的缩进（逻辑像素），与 git 的提交列表、文件树的树缩进相同。
const INDENT: f32 = crate::theme::TREE_INDENT;
/// 目录行折叠箭头的边长（逻辑像素）：与 git 的提交列表的箭头相同。
const ARROW: f32 = 6.0;
/// 冲突组标题行「上一处」「下一处」按钮的边长（逻辑像素）：比组标题行（26）矮一圈，与
/// git 的合并卡片的箭头按钮（`BUTTON_SMALL`，24）同一形态。
const CONFLICT_JUMP: f32 = 20.0;
/// 「更新」按钮运行中加载圆弧占的列宽（逻辑像素）：圆弧直径 8（半径 4），左右各留 2。
const SPIN_ICON: f32 = 12.0;

/// 绘制 SVN 提交视图，返回提交信息里光标的矩形（供输入法定位候选框）。
pub(in crate::view) fn draw_svn_commit(app: &mut App, frame: &mut Frame<'_>) -> Option<Rect> {
    let parts = app.svn_commit_parts();
    app.hits.svn_commit.clear();

    draw_title(app, frame, parts.title);
    draw_summary(app, frame, parts.summary);

    // 变更列表：滚动位置按内容的高度收紧，组标题随内容一起滚动。
    // 列表的下沿在卡片上方留出与组标题相同的间隔。
    let content_high = app.svn_commit_content_high();
    let max_scroll = (content_high - parts.list.h).max(0.0);
    let scroll = app.svn.commit.scroll.min(max_scroll);
    let rows_area = parts.list;
    let (conflicted, changed, unversioned) = app.svn_commit_rows();
    let total = conflicted.len() + changed.len() + unversioned.len();
    let p = app.palette.clone();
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
    // 冲突组的标题行（列表顶端的第一行）右端在当前文件里有冲突标记时提供上一处、下一处
    // 跳转（见 [`crate::app::svn::merge`]）。
    if !conflicted.is_empty() {
        let group = Rect::new(
            rows_area.x,
            rows_area.y - scroll,
            rows_area.w,
            crate::app::svn::commit::GROUP,
        );
        if group.bottom() > rows_area.y && group.y < rows_area.bottom() {
            draw_conflict_jumps(app, frame, group, rows_area);
        }
    }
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

    // 「上次提交」一行：撤销、查看上次提交，画在提交卡片的上方。
    draw_last_commit(app, frame, &parts);

    // 底部的提交卡片：整张卡片就是提交信息的输入框，底行是提交按钮。
    draw_footer(app, frame, &parts)
}

/// 「上次提交」一行：左边「已提交 r123 · 说明首行」，右边「撤销」「查看」两个文字按钮。
///
/// 画法模仿 git 的撤销一行（[`crate::view::git::commit::header`] 的 `draw_undo`）：说明用
/// 次要色，按钮平时次要色、悬停时铺底色并换成正文色。
fn draw_last_commit(
    app: &mut App,
    frame: &mut Frame<'_>,
    parts: &crate::app::svn::commit::SvnCommitParts,
) {
    let Some(rect) = parts.last else {
        return;
    };
    let Some(last) = app.svn.commit.last.as_ref() else {
        return;
    };
    let p = app.palette.clone();
    let size = app.fonts.ui;
    let text = format!(
        "{} · {}",
        t!("svn-last-committed", revision = last.revision.as_str()),
        last.subject
    );
    // 右端先排两个按钮，文字写到第一个按钮左边为止，放不下在截断处淡出（与文件名同一画法）。
    let mut right = rect.right();
    let mut buttons = Vec::new();
    for (target, key) in [
        (SvnCommitTarget::UndoLast, t!("svn-undo")),
        (SvnCommitTarget::ViewLast, t!("svn-view")),
    ] {
        let w = frame.measure(Font::ui(size), key) + 12.0;
        let button = Rect::new(right - w, rect.y, w, rect.h);
        buttons.push((button, target, key));
        right = button.x - 6.0;
    }
    let room = (right - 8.0 - rect.x).max(0.0);
    // 放不下时从尾部截短、写「…」，与 git 的撤销一行同一画法。
    let shown = fit(frame, &text, size, room, false);
    ui_text(frame, app, rect.x, rect, &shown, p.text_dim, rect);
    for (button, target, key) in buttons {
        let hovered = app.pointer.hover == Hover::SvnCommit(target);
        draw_button(frame, &p, button, rect, hovered, false);
        let ink = if hovered { p.text } else { p.text_muted };
        let w = frame.measure(Font::ui(size), key);
        ui_text(
            frame,
            app,
            button.x + (button.w - w) / 2.0,
            rect,
            key,
            ink,
            rect,
        );
        app.hits.svn_commit.push((button, target));
    }
}

/// 标题行：左端「SVN」与修订版本，右端「更新」「清理」按钮。
fn draw_title(app: &mut App, frame: &mut Frame<'_>, rect: Rect) {
    let p = app.palette.clone();
    let size = app.fonts.ui;
    let mut x = rect.x + LEAD;
    let title = app
        .svn
        .commit
        .changelist_filter
        .as_ref()
        .map_or_else(|| "SVN".to_owned(), |(name, _)| format!("SVN · {name}"));
    let title = fit(frame, &title, size, rect.w * 0.52, false);
    ui_text(frame, app, x, rect, &title, p.text, rect);
    x += frame.measure(Font::ui(size), &title) + 8.0;
    if let Some(revision) = app.svn_commit_revision_text() {
        ui_text(frame, app, x, rect, &revision, p.text_dim, rect);
    }
    // 右端的两个文字按钮：更新、清理。转圈画在真正在跑的那个操作的按钮上（更新或清理），
    // 提交的进行中状态在按钮行的文案里——不把别的操作的圆弧画在「更新」上，否则看起来
    // 像点了提交或清理却触发了更新。
    let updating = app.svn.operating_update == Some(true);
    let cleaning = app.svn.operating_update == Some(false);
    let mut right = rect.right() - LEAD;
    for (key, target) in [
        (t!("svn-cleanup").to_owned(), SvnCommitTarget::Cleanup),
        (t!("svn-update").to_owned(), SvnCommitTarget::Update),
    ] {
        let spinning = (updating && target == SvnCommitTarget::Update)
            || (cleaning && target == SvnCommitTarget::Cleanup);
        let icon = spinning.then_some(SPIN_ICON);
        let w = frame.measure(Font::ui(size), &key) + 12.0 + icon.unwrap_or(0.0);
        let button = Rect::new(right - w, rect.y + (rect.h - 26.0) / 2.0, w, 26.0);
        if let Some(icon) = icon {
            let cy = button.y + button.h / 2.0;
            icons::spinner(
                frame,
                (button.x + 6.0 + icon / 2.0, cy),
                4.0,
                icons::spin_turn(),
                p.text_dim,
                rect,
            );
        }
        ui_text(
            frame,
            app,
            button.x + 6.0 + icon.unwrap_or(0.0),
            rect,
            &key,
            if spinning { p.text_dim } else { p.text },
            rect,
        );
        app.hits.svn_commit.push((button, target));
        right = button.x - 10.0;
    }
}

/// 文件选择摘要与全选操作；选择范围遵循当前的 Changelist 筛选。
fn draw_summary(app: &mut App, frame: &mut Frame<'_>, rect: Rect) {
    let p = app.palette.clone();
    frame.rect_clipped(rect, 0.0, p.sidebar_bg, rect);
    frame.rect_clipped(
        Rect::new(rect.x, rect.bottom() - 1.0, rect.w, 1.0),
        0.0,
        p.separator,
        rect,
    );
    let (selected, total) = svn_selection_counts(app);
    let summary = t!("svn-selection-summary", selected = selected, total = total);
    ui_text_small(
        frame,
        app,
        rect.x + LEAD,
        rect,
        &summary,
        p.text_muted,
        rect,
    );
    let label = if total > 0 && selected == total {
        t!("svn-selection-none")
    } else {
        t!("svn-selection-all")
    };
    let size = app.fonts.ui;
    let width = frame.measure(Font::ui(size), label) + 16.0;
    let button = Rect::new(
        rect.right() - LEAD - width,
        rect.y + 3.0,
        width,
        rect.h - 6.0,
    );
    let hovered = app.pointer.hover == Hover::SvnCommit(SvnCommitTarget::ToggleAll);
    draw_button(frame, &p, button, rect, hovered, false);
    let text_width = frame.measure(Font::ui(size), label);
    ui_text(
        frame,
        app,
        button.x + (button.w - text_width) / 2.0,
        button,
        label,
        if hovered { p.text } else { p.accent },
        rect,
    );
    app.hits
        .svn_commit
        .push((button, SvnCommitTarget::ToggleAll));
}

/// 一组标题与它的各行；`y` 是当前的绘制位置（滚动区域的坐标，已减去滚动量）。
///
/// 只绘制落在可视区域内（`area`）的部分，行下标按全部行连续编号（折叠目标用它找目录）。
/// 标题里的数目只数文件：目录只是归拢它们的。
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
        let p = app.palette.clone();
        let files = rows
            .iter()
            .filter(|row| matches!(row, SvnCommitRow::File { .. }))
            .count();
        let text = format!("{title} ({files})");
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
        match row {
            SvnCommitRow::Dir { .. } => draw_dir_row(app, frame, rect, row, *row_index, area),
            SvnCommitRow::File { .. } => draw_row(app, frame, rect, row, area),
        }
        *row_index += 1;
    }
}

/// 冲突组标题行右端的「上一处」「下一处」按钮：当前文件里有冲突标记时才有。画法与 git 的
/// 合并卡片的箭头按钮（[`crate::view::git::merge`]）相同：无底色的图标按钮，悬停时铺底色。
fn draw_conflict_jumps(app: &mut App, frame: &mut Frame<'_>, group: Rect, clip: Rect) {
    // 只有当前打开的文件里有冲突标记时才提供跳转：没有标记可跳的两个按钮只添乱。
    let marked = app
        .editor
        .active
        .is_some_and(|index| !app.svn_conflicts(index).is_empty());
    if !marked {
        return;
    }
    let p = app.palette.clone();
    let buttons = [
        (SvnCommitTarget::PrevConflict, icons::Direction::Up),
        (SvnCommitTarget::NextConflict, icons::Direction::Down),
    ];
    let mut right = group.right() - LEAD;
    for (target, direction) in buttons {
        let rect = Rect::new(
            right - CONFLICT_JUMP,
            group.y + (group.h - CONFLICT_JUMP) / 2.0,
            CONFLICT_JUMP,
            CONFLICT_JUMP,
        );
        let hovered = app.pointer.hover == Hover::SvnCommit(target);
        draw_button(frame, &p, rect, clip, hovered, false);
        icons::chevron(
            frame,
            center(rect),
            7.0,
            direction,
            if hovered { p.text } else { p.text_muted },
            clip,
        );
        app.hits.svn_commit.push((rect, target));
        right = rect.x - 4.0;
    }
}

/// 一行目录：折叠箭头（展开朝下、收起朝右）、目录里最显眼的变化字母（与文件行的状态字母
/// 同一画法，颜色见 [`git_color`]）、目录图标与名字；点击折叠或展开。
fn draw_dir_row(
    app: &mut App,
    frame: &mut Frame<'_>,
    rect: Rect,
    row: &SvnCommitRow,
    index: usize,
    clip: Rect,
) {
    let SvnCommitRow::Dir {
        dir,
        label,
        depth,
        change,
        ..
    } = row
    else {
        return;
    };
    let p = app.palette.clone();
    let size = app.fonts.ui;
    let hovered =
        matches!(app.pointer.hover, Hover::SvnCommit(SvnCommitTarget::Fold(i)) if i == index);
    if hovered {
        frame.rect_clipped(rect, 0.0, p.hover, clip);
    }
    let open = !app.svn.commit.dir_collapsed(dir);
    let cy = rect.y + crate::app::svn::commit::ROW / 2.0;
    let indent = rect.x + LEAD + *depth as f32 * INDENT;
    let angle = if open { FRAC_PI_2 } else { 0.0 };
    icons::chevron_turned(frame, (indent + ARROW, cy), ARROW, angle, p.text_dim, clip);
    // 最显眼的变化：字母与文件行的状态字母同一列画法。
    let letter = change.letter().to_string();
    let letter_x = indent + 2.0 * ARROW + GAP;
    let letter_w = frame.measure(Font::ui(size), &letter);
    ui_text(
        frame,
        app,
        letter_x,
        rect,
        &letter,
        git_color(&p, *change),
        clip,
    );
    let icon_x = letter_x + letter_w + GAP;
    icons::folder(frame, (icon_x, (cy - 6.0).round()), open, p.folder, clip);
    let name_x = icon_x + icons::FOLDER_WIDTH + GAP;
    let name_w = (rect.right() - name_x - 4.0).max(0.0);
    ui_text(
        frame,
        app,
        name_x,
        rect,
        label,
        p.text,
        Rect::new(name_x, rect.y, name_w, rect.h),
    );
    // 整行名字可点击（折叠、展开）。
    let fold = Rect::new(rect.x, rect.y, (name_x + name_w - rect.x).max(0.0), rect.h);
    app.hits
        .svn_commit
        .push((fold, SvnCommitTarget::Fold(index)));
}

/// 一行文件：勾选框、状态字母、文件图标与文件名；悬停时行尾显示该文件可用的操作。
///
/// 文件行按 `Status::entries` 的下标命中（目录折叠后行号会变，下标不变），与 git 的提交
/// 列表相同。
fn draw_row(app: &mut App, frame: &mut Frame<'_>, rect: Rect, row: &SvnCommitRow, clip: Rect) {
    let SvnCommitRow::File { index, depth } = row else {
        return;
    };
    let Some(entry) = app.svn.status.as_ref().and_then(|s| s.entries.get(*index)) else {
        return;
    };
    let Some(change) = entry.unstaged else {
        return;
    };
    let p = app.palette.clone();
    let size = app.fonts.ui;
    let picked = app.svn.commit.picked(&entry.path);
    let hovered = matches!(
        app.pointer.hover,
        Hover::SvnCommit(
            SvnCommitTarget::OpenFile(i)
                | SvnCommitTarget::Pick(i)
                | SvnCommitTarget::Revert(i)
                | SvnCommitTarget::Delete(i)
                | SvnCommitTarget::Add(i)
                | SvnCommitTarget::Resolve(i, _)
                | SvnCommitTarget::ConflictHelp(i)
        ) if i == *index
    );
    // 键盘（或右键）选中的行铺选中色，悬停的行铺浅色；与 git 的改动列表（[`row_color`]）
    // 同一画法，选中在焦点不在列表上时减半。
    let selected = app.svn.commit.selected.as_deref() == Some(entry.path.as_path());
    if let Some(color) = row_color(&p, selected, app.focus == Focus::CommitList, hovered) {
        frame.rect_clipped(rect, 0.0, color, clip);
    }

    // 勾选框：比所在目录的箭头再缩进一层。
    let cy = rect.y + crate::app::svn::commit::ROW / 2.0;
    let indent = rect.x + LEAD + *depth as f32 * INDENT;
    let check = Rect::new(indent, cy - CHECK / 2.0, CHECK, CHECK);
    frame.rect_clipped(check, CHECK / 2.0, p.sidebar_bg, clip);
    if picked {
        frame.rect_clipped(check, CHECK / 2.0, p.git_added, clip);
        icons::check(
            frame,
            (check.x + CHECK / 2.0, check.y + CHECK / 2.0),
            8.0,
            p.sidebar_bg,
            clip,
        );
    }
    app.hits
        .svn_commit
        .push((check, SvnCommitTarget::Pick(*index)));

    // 状态字母、文件图标与文件名。
    let letter_x = check.right() + GAP;
    let letter = change.letter().to_string();
    let letter_w = frame.measure(Font::ui(size), &letter);
    ui_text(
        frame,
        app,
        letter_x,
        rect,
        &letter,
        git_color(&p, change),
        clip,
    );
    let name = winc_editor::display_name(&entry.path);
    let icon_x = letter_x + letter_w + GAP;
    let icon_right = draw_file_icon(frame, &p, (icon_x, cy), &name, clip);
    let name_x = icon_right + GAP;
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
    app.hits
        .svn_commit
        .push((open, SvnCommitTarget::OpenFile(*index)));

    // 悬停时行尾的操作按钮。
    if hovered {
        let buttons: Vec<(Cow<'_, str>, SvnCommitTarget)> = match change {
            Change::Untracked => {
                vec![(Cow::Borrowed(t!("svn-add")), SvnCommitTarget::Add(*index))]
            }
            Change::Conflicted if app.svn_text_conflict_at(*index) => vec![
                (
                    Cow::Borrowed(t!("svn-resolve-mine")),
                    SvnCommitTarget::Resolve(*index, "mine-conflict"),
                ),
                (
                    Cow::Borrowed(t!("svn-resolve-theirs")),
                    SvnCommitTarget::Resolve(*index, "theirs-conflict"),
                ),
                (
                    Cow::Borrowed(t!("svn-resolve-working")),
                    SvnCommitTarget::Resolve(*index, "working"),
                ),
            ],
            Change::Conflicted => vec![(
                Cow::Borrowed(t!("svn-conflict-help-short")),
                SvnCommitTarget::ConflictHelp(*index),
            )],
            _ => vec![
                (
                    Cow::Borrowed(t!("svn-delete")),
                    SvnCommitTarget::Delete(*index),
                ),
                (
                    Cow::Borrowed(t!("svn-revert")),
                    SvnCommitTarget::Revert(*index),
                ),
            ],
        };
        let mut right = rect.right() - 8.0;
        for (label, target) in buttons {
            let w = frame.measure(Font::ui(size), &label) + 10.0;
            let button = Rect::new(right - w, cy - 11.0, w, 22.0);
            frame.rect_clipped(button, 4.0, p.hover, clip);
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
    let p = app.palette.clone();
    let focused = app.focus == Focus::CommitMessage && app.svn_message_shown();
    field_box(app, frame, parts.card, p.sidebar_bg, focused, false);
    ui_text_small(
        frame,
        app,
        parts.message_label.x,
        parts.message_label,
        t!("svn-commit-message-label"),
        p.text_muted,
        parts.card,
    );
    frame.rect_clipped(
        Rect::new(
            parts.message_label.x,
            parts.message_label.bottom() - 1.0,
            parts.message_label.w,
            1.0,
        ),
        0.0,
        p.separator,
        parts.card,
    );

    // 折行：宽度按信息文字区的内边距算（与 git 的 `message_area` 相同的内缩）。
    let side = crate::app::MESSAGE_PAD
        + (crate::app::svn::commit::MESSAGE_ROW - app.fonts.ui).max(0.0) / 2.0;
    let width = (parts.message.w - 2.0 * side).max(0.0);
    let mut field = std::mem::take(&mut app.svn.commit.message);
    let wrap = wrap_area_field(app, frame, width, &mut field, focused);
    app.svn.commit.message_lines = wrap.lines();
    app.svn.commit.message = field;

    let key = if cfg!(target_os = "macos") {
        "⌘↩"
    } else {
        "Ctrl+Enter"
    };
    let placeholder = t!("svn-commit-placeholder", key = key);
    let mut field = std::mem::take(&mut app.svn.commit.message);
    let caret = frame.within(parts.card, |frame| {
        draw_area_field(
            app,
            frame,
            parts.message,
            &mut field,
            wrap,
            &placeholder,
            focused,
        )
    });
    app.svn.commit.message = field;
    // 卡片整体响应点击。命中的查找取第一个匹配的区域，因此提交按钮必须排在整张卡片
    // 之前，否则点按钮时命中的是卡片（信息框），按钮永远按不到。

    // 按钮行左端的运行状态：提交或更新、清理进行中时淡色显示，结束清除（不用右上角的
    // 通知条；清理与更新共用一句，见 `SvnState::operating`）。
    if let Some(status) = app.svn_progress_text() {
        ui_text_small(
            frame,
            app,
            parts.button_row.x,
            parts.button_row,
            &status,
            p.text_dim,
            parts.card,
        );
    }

    // 提交按钮：底行右对齐。可以提交时强调色底 + 强调底上的文字；否则淡强调色。
    let (count, ok) = svn_commit_count(app);
    let ready = ok && !app.svn.commit.running;
    let size = app.fonts.ui;
    let label = match count {
        Some(n) if n > 0 => Cow::Owned(format!("{} ({n})", t!("svn-commit-button"))),
        _ => Cow::Borrowed(t!("svn-commit-button")),
    };
    let w = frame.measure(Font::ui(size), &label) + 24.0;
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
    frame.rounded(button, crate::theme::RADIUS_ROW, fill);
    let label_w = frame.measure(Font::ui(size), &label);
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
    app.hits
        .svn_commit
        .push((parts.card, SvnCommitTarget::Message));
    caret
}

/// 当前筛选范围内的已选与总文件数。
fn svn_selection_counts(app: &App) -> (usize, usize) {
    let Some(status) = &app.svn.status else {
        return (0, 0);
    };
    let mut selected = 0;
    let mut total = 0;
    for entry in &status.entries {
        if entry.unstaged.is_none()
            || app
                .svn
                .commit
                .changelist_filter
                .as_ref()
                .is_some_and(|(_, paths)| !paths.contains(&entry.path))
        {
            continue;
        }
        total += 1;
        selected += usize::from(app.svn.commit.picked(&entry.path));
    }
    (selected, total)
}

/// 当前勾选的文件数与是否可以提交；不可以提交时按钮置灰。
fn svn_commit_count(app: &App) -> (Option<usize>, bool) {
    let Some(_) = &app.svn.status else {
        return (None, false);
    };
    let (selected, _) = svn_selection_counts(app);
    let message_ok = !app.svn.commit.message.text().trim().is_empty();
    (Some(selected), selected > 0 && message_ok)
}
