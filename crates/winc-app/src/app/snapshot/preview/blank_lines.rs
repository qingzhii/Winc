//! 可编辑的预览中块之间多出的空行：每行占一行高度，光标可以停在上面，删除时逐行去掉；
//! 标题开头的回车和任务项的 ⌘↩。

use winit::keyboard::{Key, NamedKey};

use super::*;

/// 在可编辑的预览中按下 `key`（`cmd` 为真时同时按住 ⌘），未处理时按编辑区的处理执行，
/// 之后等待排版。
fn press(app: &mut App, key: NamedKey, cmd: bool) {
    let key = Key::Named(key);
    if !app.markdown_key(&key, cmd) {
        match key {
            Key::Named(NamedKey::Backspace) => app.run(Command::Backspace { word: false }),
            Key::Named(NamedKey::Delete) => app.run(Command::Delete { word: false }),
            // 编辑区逐字移动。
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                let doc = app.editor.active_mut().unwrap();
                let head = doc.selection.head;
                let head = if key == Key::Named(NamedKey::ArrowLeft) {
                    head - 1
                } else {
                    head + 1
                };
                doc.selection = winc_core::Selection::point(head);
            }
            _ => panic!("{key:?} 未处理"),
        }
    }
    settle(app);
}

#[test]
fn enter_at_the_start_of_a_heading_keeps_it() {
    let (mut app, dir) = live_doc("md-heading-enter", "段落\n\n## 标题\n");
    put_caret(&mut app, "标题", false);
    press(&mut app, NamedKey::Enter, false);
    assert_eq!(with_caret(&app), "段落\n\n\n## |标题\n");
    let laid = app.preview.markdown.layout.as_ref().unwrap();
    assert_eq!(laid.blocks.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn command_enter_toggles_task_items() {
    let (mut app, dir) = live_doc("md-task-toggle", "- [ ] 甲\n- [x] 乙\n- 丙\n");
    put_caret(&mut app, "甲", true);
    press(&mut app, NamedKey::Enter, true);
    assert!(
        doc_text(&app).starts_with("- [x] 甲\n"),
        "{}",
        doc_text(&app)
    );
    // 选中的各项有未勾选的时全部勾选，否则全部取消；一次撤销恢复。
    let rope = app.editor.active().unwrap().text().rope().unwrap().clone();
    let end = rope.len_chars();
    app.editor.active_mut().unwrap().selection = winc_core::Selection::new(0, end);
    press(&mut app, NamedKey::Enter, true);
    assert_eq!(doc_text(&app), "- [ ] 甲\n- [ ] 乙\n- 丙\n");
    app.run(Command::Undo);
    assert_eq!(doc_text(&app), "- [x] 甲\n- [x] 乙\n- 丙\n");
    // 不是任务项时不处理。
    put_caret(&mut app, "丙", true);
    assert!(!app.markdown_key(&Key::Named(NamedKey::Enter), true));
    let _ = std::fs::remove_dir_all(&dir);
}
