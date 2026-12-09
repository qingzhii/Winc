//! 公开给其他程序的选中内容：编辑区与可编辑预览中的主选区、只读预览与终端中选中的文字，输入框
//! 中的文字不公开；macOS 上经辅助功能接口公开，Linux 上写入 PRIMARY 选区。

use winc_core::Selection;
use winc_editor::PreviewMode;

use super::*;
use crate::app::Focus;
use crate::app::selected::Picked;

/// 打开内容为 `text` 的文件 `name`，焦点在编辑区。
fn open(dir_name: &str, name: &str, text: &str) -> (App, PathBuf) {
    let dir = sample_folder(dir_name);
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    let mut app = app_with(&path, false);
    app.focus = Focus::Editor;
    paint(&mut app);
    (app, dir)
}

/// 返回当前选中的文字与范围（UTF-16 码元）；没有选区时返回 `None`。
fn selected(app: &App) -> Option<(String, (usize, usize))> {
    let selected = app.selected_for(app.picked_selection())?;
    Some((selected.text(), selected.range))
}

#[test]
fn the_editor_selection_is_read_by_utf16_offsets() {
    let (mut app, dir) = open("ax-editor", "a.txt", "😀 你好 world\n");
    // 没有选区时不公开。
    assert_eq!(app.picked_selection(), Picked::Nothing);
    assert_eq!(selected(&app), None);

    // 表情占两个 UTF-16 码元：「你好」从第 3 个码元起。
    app.editor.active_mut().unwrap().selection = Selection::new(2, 4);
    assert_eq!(selected(&app), Some(("你好".to_owned(), (3, 2))));
    let picked = app.picked_selection();

    // 文字改变后标识随之改变；输入框持有焦点时不公开。
    app.run(winc_editor::Command::DocEnd { extend: false });
    app.run(winc_editor::Command::Insert("!".into()));
    app.editor.active_mut().unwrap().selection = Selection::new(2, 4);
    assert_ne!(app.picked_selection(), picked);
    app.focus = Focus::Search;
    assert_eq!(app.picked_selection(), Picked::Nothing);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn previews_report_their_selected_text() {
    let (mut app, dir) = open("ax-preview", "a.md", "# Title\n\nsome **bold** text\n");
    app.set_preview_mode(PreviewMode::Preview);
    for _ in 0..4 {
        app.wait_for_markdown();
        paint(&mut app);
    }
    // 可编辑的预览：选区即文档的选区，按原文公开。
    assert!(app.markdown_live());
    let at = "# Title\n\nsome ".chars().count();
    app.editor.active_mut().unwrap().selection = Selection::new(at, at + "**bold**".len());
    assert_eq!(
        selected(&app).map(|(text, _)| text).as_deref(),
        Some("**bold**")
    );

    // 只读的预览：公开预览中选中的文字。
    app.toggle_read_only();
    paint(&mut app);
    assert!(app.markdown_focused());
    assert_eq!(app.picked_selection(), Picked::Nothing);
    app.markdown_select_all();
    let (text, range) = selected(&app).unwrap();
    assert!(text.contains("Title") && text.contains("bold") && !text.contains("**"));
    assert_eq!(range, (0, text.encode_utf16().count()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn the_terminal_selection_is_read_as_text() {
    use crate::app::terminal::{Point, Selection, Unit};
    let mut app = blank_app(false);
    super::terminal::show_terminal(&mut app, "hello world\r\n");
    assert_eq!(app.picked_selection(), Picked::Nothing);
    let line = app.terminal.tab().unwrap().top();
    app.terminal.tab_mut().unwrap().selection = Some(Selection {
        anchor: Point { line, col: 6 },
        head: Point { line, col: 11 },
        unit: Unit::Char,
    });
    assert!(matches!(app.picked_selection(), Picked::Terminal { .. }));
    assert_eq!(selected(&app), Some(("world".to_owned(), (0, 5))));
}

/// 窗口有焦点时每帧按选区公开；失去焦点时撤下，没有焦点期间不再公开。
#[cfg(target_os = "macos")]
#[test]
fn selections_are_published_while_focused_and_withdrawn_on_blur() {
    let (mut app, dir) = open("ax-publish", "a.txt", "one two\n");
    app.editor.active_mut().unwrap().selection = Selection::new(0, 3);
    app.publish_selection();
    assert_eq!(app.window.published, Some(app.picked_selection()));
    app.focus_changed(false);
    assert_eq!(app.window.published, None);
    app.publish_selection();
    assert_eq!(app.window.published, None);
    app.focus_changed(true);
    app.publish_selection();
    assert!(matches!(app.window.published, Some(Picked::Doc { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 选区确定后写入 PRIMARY 选区，不改变剪贴板；拖动期间不写入，选区未变时不重复写入，取消选区
/// 时保持原来的内容。
#[test]
fn settled_selections_go_to_the_primary_selection() {
    let (mut app, dir) = open("ax-primary", "a.txt", "one two three\n");
    let copied = app.clipboard.copied.clone();
    app.editor.active_mut().unwrap().selection = Selection::new(4, 7);
    app.share_primary_selection();
    assert_eq!(app.clipboard.primary.as_deref(), Some("two"));
    assert_eq!(app.clipboard.copied, copied);

    // 选区不变时不再写入。
    app.clipboard.primary = None;
    app.share_primary_selection();
    assert_eq!(app.clipboard.primary, None);

    // 拖动选择期间不写入，松开后写入。
    let start = app.layout.text;
    app.on_mouse_move(start.x + 4.0, start.y + 4.0);
    app.on_mouse_down(winit::event::MouseButton::Left);
    app.on_mouse_move(start.x + 200.0, start.y + 4.0);
    app.share_primary_selection();
    assert_eq!(app.clipboard.primary, None);
    app.on_mouse_up(winit::event::MouseButton::Left);
    app.share_primary_selection();
    assert!(
        app.clipboard
            .primary
            .as_deref()
            .is_some_and(|t| t.starts_with("one"))
    );

    // 取消选区时保持原来的内容。
    let before = app.clipboard.primary.clone();
    app.editor.active_mut().unwrap().selection = Selection::point(0);
    app.share_primary_selection();
    assert_eq!(app.clipboard.primary, before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 大文件按需从磁盘读取：只公开不超过上限的选区，大段的选区不在界面线程上读出。
#[test]
fn large_files_expose_only_short_selections() {
    let dir = sample_folder("ax-large");
    let path = dir.join("big.txt");
    let line = "large file line 0123456789\n";
    let count = winc_editor::LARGE_FILE as usize / line.len() + 2;
    std::fs::write(&path, line.repeat(count)).unwrap();
    let mut app = app_with(&path, false);
    app.focus = Focus::Editor;
    paint(&mut app);
    assert!(app.editor.active().unwrap().is_large());

    app.editor.active_mut().unwrap().selection = Selection::new(0, 10);
    assert_eq!(
        selected(&app).map(|(text, _)| text).as_deref(),
        Some("large file")
    );
    let far = 70 * 1024;
    app.editor.active_mut().unwrap().selection = Selection::new(0, far);
    assert!(matches!(app.picked_selection(), Picked::Doc { .. }));
    assert_eq!(selected(&app), None);
    let _ = std::fs::remove_dir_all(&dir);
}
