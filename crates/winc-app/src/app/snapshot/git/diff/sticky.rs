//! 展开未改动的内容时，跳转到一段改动后它不被顶部固定的行遮住。

use super::*;

/// 改动包在五层块中的 Rust 源码：块头从第 30 行起每隔三行一个，改动的一行 `line` 在第
/// [`NESTED_CHANGE`] 行。跳转后改动上方只留三行时，五层块头都已滚过顶部，固定的五行会遮住它。
fn nested_source(line: &str) -> String {
    let mut text: String = (0..30).map(|i| format!("fn filler_{i}() {{}}\n")).collect();
    let open = [
        "impl App {",
        "    fn run(&self) {",
        "        if ready {",
        "            match state {",
        "                State::On => {",
    ];
    for (depth, header) in open.iter().enumerate() {
        text += &format!("{header}\n");
        text += &format!("{}work();\n", " ".repeat(depth * 4 + 4)).repeat(2);
    }
    text += &format!("                    {line}\n");
    text += &"                    work();\n".repeat(40);
    for depth in (0..open.len()).rev() {
        text += &format!("{}}}\n", " ".repeat(depth * 4));
    }
    text
}

/// [`nested_source`] 中改动所在的行（从 0 起）。
const NESTED_CHANGE: usize = 45;

/// 顶部固定的行数：两侧的固定区域合为一条，取较深的一侧。
fn pinned_rows(app: &App) -> usize {
    use winc_editor::diff_view::LEFT;

    [LEFT, RIGHT]
        .map(|side| {
            (app.hits.diff.iter())
                .filter(|(_, t)| matches!(t, DiffTarget::Sticky(s, _) if *s == side))
                .count()
        })
        .into_iter()
        .max()
        .unwrap()
}

/// 返回第 `side` 侧第 `line` 行位于顶部之下的显示行数（在顶部时为 0），并排与单栏均可。
fn row_below_top(app: &App, side: usize, line: usize) -> f64 {
    let doc = app.editor.active().unwrap();
    let view = doc.diff.as_deref().unwrap();
    let visible = f64::from(app.diff_parts(view).body.h / app.fonts.line_height);
    let row = view.row_of(side, line) as f64;
    if view.is_unified() {
        view.pos_of(side, row) - doc.scroll_line
    } else {
        row - view.side_scroll(side, doc.scroll_line, visible)
    }
}

/// 回归（#753）：展开未改动的内容时，打开比较或跳转到一段改动后，包在多层块中的改动不被
/// 顶部固定的行遮住。固定的层数多于改动上方留出的三行时，滚动让出这些固定行。
#[test]
fn diff_jumps_keep_the_change_below_the_pinned_headers() {
    use winc_editor::diff_view::{DiffSide, DiffView, LEFT};

    let dir = sample_folder("diff-sticky-jump");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.editor.diff_collapse = false;
    let language = winc_syntax::detect("short.rs");
    let view = DiffView::new(
        DiffSide::new("old", &nested_source("same();"), None, language),
        DiffSide::new("new", &nested_source("changed();"), None, language),
    );

    // 打开时定位到第一处改动。
    app.show_compare("short.rs", view);
    paint(&mut app);
    assert_eq!(pinned_rows(&app), 5, "五层块都固定在顶部");
    assert_eq!(
        row_below_top(&app, RIGHT, NESTED_CHANGE),
        5.0,
        "改动紧接在固定行之下"
    );

    // 从开头跳转到这一处改动。
    app.editor.active_mut().unwrap().scroll_line = 0.0;
    app.go_to_hunk(0);
    paint(&mut app);
    assert_eq!(pinned_rows(&app), 5);
    assert_eq!(row_below_top(&app, RIGHT, NESTED_CHANGE), 5.0);

    // 单栏：改动以删除的一行开头。
    let doc = app.editor.active_mut().unwrap();
    doc.diff.as_deref_mut().unwrap().set_unified(true);
    doc.scroll_line = 0.0;
    app.go_to_hunk(0);
    paint(&mut app);
    assert_eq!(pinned_rows(&app), 5);
    assert_eq!(row_below_top(&app, LEFT, NESTED_CHANGE), 5.0);

    // 关闭粘滞滚动时仍在改动上方留出三行。
    app.config.sticky_scroll = Some(false);
    app.go_to_hunk(0);
    paint(&mut app);
    assert_eq!(pinned_rows(&app), 0);
    assert_eq!(row_below_top(&app, LEFT, NESTED_CHANGE), 3.0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 回归（#753）：展开未改动的内容时，在提交视图中打开文件的改动，第一处改动显示在顶部固定
/// 的行之下。
#[test]
fn opened_git_diffs_show_the_first_change_below_the_pinned_headers() {
    let Some((mut app, root)) = git_app("git-diff-sticky-open", false) else {
        return;
    };
    let file = root.join("nested.rs");
    std::fs::write(&file, nested_source("same();")).unwrap();
    git_in(&root, &["add", "nested.rs"]);
    git_in(&root, &["commit", "-q", "-m", "nested"]);
    std::fs::write(&file, nested_source("changed();")).unwrap();
    app.editor.diff_collapse = false;
    app.git_refresh();
    app.git_preview_changes(&file);
    paint(&mut app);
    assert_eq!(pinned_rows(&app), 5, "五层块都固定在顶部");
    assert_eq!(
        row_below_top(&app, RIGHT, NESTED_CHANGE),
        5.0,
        "改动紧接在固定行之下"
    );
    let _ = std::fs::remove_dir_all(&root);
}
