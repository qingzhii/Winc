//! 代码折叠的测试：快捷键、行号栏的箭头、折叠行末尾的 `⋯`，以及折叠后的滚动与跳转。

use super::*;
use crate::app::snapshot::editor::navigation::{navigation_folder, press, sticky_file};
use crate::keymap::KeyCode::Char;

/// 返回当前文档的折叠范围，每项为（起始行号，结束行号），均从 0 起。
fn folded(app: &App) -> Vec<(usize, usize)> {
    let doc = app.editor.active().unwrap();
    doc.folds().iter().map(|f| (f.start, f.end)).collect()
}

fn caret_line(app: &App) -> usize {
    let doc = app.editor.active().unwrap();
    doc.text().line_of(doc.selection.head)
}

/// 返回行号栏中第 `line` 行（须未被折叠隐藏）的垂直中点。
///
/// `x` 为距行号栏左边缘的偏移（逻辑像素）。
fn gutter_point(app: &App, line: usize, x: f32) -> (f32, f32) {
    let doc = app.editor.active().unwrap();
    let row = (doc.row_of(line) as f64 - doc.scroll_line) as f32;
    let lh = app.fonts.line_height;
    (
        app.layout.gutter.x + x,
        app.layout.text.y + (row + 0.5) * lh,
    )
}

#[test]
fn folding_from_keys_the_gutter_and_the_dots() {
    crate::app::snapshot::use_vscode_keys();
    let dir = navigation_folder("folding");
    let mut app = app_with(&dir, false);
    app.open_path(&sticky_file(&dir));
    let fold = if cfg!(target_os = "macos") {
        ["alt", "cmd"].as_slice()
    } else {
        ["ctrl", "shift"].as_slice()
    };

    // 光标位于 `load` 内：折叠的是 `load`，光标移到 `def` 所在行的行尾，其后的行随之上移。
    let pos = app.editor.active().unwrap().text().line_start(10);
    app.select(pos, pos);
    assert!(press(&mut app, fold, Char('[')));
    assert_eq!(folded(&app), [(3, 63)]);
    assert_eq!(caret_line(&app), 3);
    assert_eq!(app.editor.active().unwrap().row_of(65), 5);
    // ↓ 跳过被折叠隐藏的行。
    app.run(Command::MoveDown { extend: false });
    assert_eq!(caret_line(&app), 64);

    // 行末的 `⋯`：悬停时高亮，单击展开。
    paint(&mut app);
    let (chip, line) = app.hits.folded[0];
    assert_eq!(line, 3);
    let (x, y) = (chip.x + chip.w / 2.0, chip.y + chip.h / 2.0);
    app.on_mouse_move(x, y);
    assert_eq!(app.pointer.hover, Hover::Folded(3));
    click(&mut app, (x, y));
    assert!(folded(&app).is_empty());

    // 行号栏：鼠标在其上时悬停项为 `Gutter`；点击箭头所在列折叠，再次点击展开；
    // 点击行号仍然选中整行。
    app.select(0, 0);
    paint(&mut app);
    let column = fold_column(app.layout.gutter);
    let arrow = column.x - app.layout.gutter.x + column.w / 2.0;
    let at = gutter_point(&app, 2, arrow);
    app.on_mouse_move(at.0, at.1);
    assert_eq!(app.pointer.hover, Hover::Gutter);
    click(&mut app, at);
    assert_eq!(folded(&app), [(2, 66)]);
    click(&mut app, at);
    assert!(folded(&app).is_empty());
    let number = gutter_point(&app, 0, 4.0);
    click(&mut app, number);
    assert!(folded(&app).is_empty());
    let doc = app.editor.active().unwrap();
    assert_eq!(
        doc.text_range(doc.selection.from(), doc.selection.to())
            .unwrap(),
        "import os\n"
    );
    // 该行不是折叠块的起始行时，点击箭头所在列同样只是选中整行。
    let plain = gutter_point(&app, 5, arrow);
    click(&mut app, plain);
    assert!(folded(&app).is_empty());

    // ⌘K ⌘0 全部折叠，⌘K ⌘J 全部展开；⌘K ⌘2 折叠第二层，光标所在的块除外。
    assert!(press(&mut app, &["cmd"], Char('k')));
    assert!(press(&mut app, &["cmd"], Char('0')));
    assert_eq!(folded(&app), [(2, 66), (3, 63), (65, 66)]);
    assert_eq!(app.editor.active().unwrap().row_count(), 4);
    press(&mut app, &["cmd"], Char('k'));
    press(&mut app, &["cmd"], Char('j'));
    assert!(folded(&app).is_empty());
    let pos = app.editor.active().unwrap().text().line_start(66);
    app.select(pos, pos);
    press(&mut app, &["cmd"], Char('k'));
    press(&mut app, &["cmd"], Char('2'));
    assert_eq!(folded(&app), [(3, 63)]);

    // 转到被折叠隐藏的行时，先展开对应的折叠块。
    app.goto_line("30");
    assert!(folded(&app).is_empty());
    assert_eq!(caret_line(&app), 29);

    // 在上方插入一行：折叠块随之下移一行；撤销后恢复原位。
    app.run_action(crate::keymap::Action::Fold);
    assert_eq!(folded(&app), [(3, 63)]);
    app.select(0, 0);
    app.run(Command::Insert("# top\n".into()));
    assert_eq!(folded(&app), [(4, 64)]);
    app.run(Command::Undo);
    assert_eq!(folded(&app), [(3, 63)]);

    // 滚动位置按显示行计算：滚动到底时，最后一行位于编辑区高度的 60% 处，下方留出 40% 空白；
    // 折叠后内容能在一屏内显示时不滚动。
    app.editor.active_mut().unwrap().scroll_line = 1000.0;
    app.clamp_scroll();
    let doc = app.editor.active().unwrap();
    let view = f64::from(app.scroll_track().h / app.fonts.line_height);
    let rows = doc.row_count() as f64;
    let expected = if rows <= view {
        0.0
    } else {
        rows - view * (1.0 - f64::from(crate::layout::OVERSCROLL))
    };
    assert!((doc.scroll_line - expected).abs() < 1e-3);

    std::fs::remove_dir_all(&dir).unwrap();
}
