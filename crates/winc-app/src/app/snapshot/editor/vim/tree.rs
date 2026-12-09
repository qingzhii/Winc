//! 文件树中的 Vim 按键：按 netrw 的约定新建文件和目录、重命名、删除，以及在目录中查找；
//! `gg`、`G` 等跳转不带原按键的修饰键，避免 `G` 触发扩选。

use super::*;
use winc_editor::EntryKind;

/// 选中文件树中名为 `name` 的一行，焦点移到文件树。
fn select(app: &mut App, name: &str) {
    let ws = app.editor.workspace.as_mut().unwrap();
    let row = ws.rows().iter().position(|row| row.name == name).unwrap();
    ws.select(Some(row));
    app.focus = Focus::Tree;
}

#[test]
fn the_file_tree_creates_renames_and_deletes_with_netrw_keys() {
    let (mut app, dir) = vim_app("vim-tree-keys", "one\n");
    app.show_files();
    paint(&mut app);
    let key = |c: &str| Key::Character(c.into());

    // `%` `d` 在选中的行所在的目录中新建文件、目录。
    for (typed, kind) in [("%", EntryKind::File), ("d", EntryKind::Dir)] {
        select(&mut app, "vim.txt");
        assert!(app.vim_list_key(&key(typed), typed), "{typed}");
        let input = app.panels.name_input.take().expect("开始输入名字");
        assert_eq!(
            (input.kind, input.rename.is_none()),
            (kind, true),
            "{typed}"
        );
    }

    // `R` 重命名选中的项。
    select(&mut app, "vim.txt");
    assert!(app.vim_list_key(&key("R"), "R"));
    let input = app.panels.name_input.take().expect("开始重命名");
    assert!(
        input
            .rename
            .is_some_and(|(path, _)| path.ends_with("vim.txt"))
    );

    // `/` 在选中的目录中查找；`Ctrl-D` 是翻页，不作为文件操作。
    select(&mut app, "vim.txt");
    assert!(app.vim_list_key(&key("/"), "/"));
    assert_ne!(app.focus, Focus::Tree);
    select(&mut app, "vim.txt");
    app.pointer.modifiers = ModifiersState::CONTROL;
    assert!(app.vim_list_key(&key("d"), "d"));
    assert!(app.panels.name_input.is_none());
    app.pointer.modifiers = ModifiersState::empty();

    // `D` 删除选中的项（测试中没有窗口，不弹出确认框）。
    select(&mut app, "vim.txt");
    assert!(app.vim_list_key(&key("D"), "D"));
    assert!(!dir.join("vim.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vim_capital_g_in_file_tree_jumps_without_extending_selection() {
    let (mut app, dir) = vim_app("vim-tree-jump-end", "one\n");
    app.show_files();
    paint(&mut app);
    app.focus = Focus::Tree;
    let key = |c: &str| Key::Character(c.into());

    let (first, last, count) = {
        let ws = app.editor.workspace.as_ref().unwrap();
        let rows = ws.rows();
        assert!(rows.len() >= 3);
        (
            rows[0].path.clone(),
            rows[rows.len() - 1].path.clone(),
            rows.len(),
        )
    };

    // `gg` 跳到第一行，只选中第一行。
    assert!(app.vim_list_key(&key("g"), "g"));
    assert!(app.vim_list_key(&key("g"), "g"));
    {
        let ws = app.editor.workspace.as_ref().unwrap();
        assert_eq!(ws.selected, Some(0));
        assert_eq!(ws.selection(), vec![first.clone()]);
        assert!(!ws.multi_selected());
    }

    // 按住 `Shift` 键入 `G`：跳到最后一行且只选中最后一行，不扩选全部文件，并恢复原修饰键状态。
    app.pointer.modifiers = ModifiersState::SHIFT;
    assert!(app.vim_list_key(&key("G"), "g"));
    assert_eq!(app.pointer.modifiers, ModifiersState::SHIFT);
    {
        let ws = app.editor.workspace.as_ref().unwrap();
        assert_eq!(ws.selected, Some(count - 1));
        assert_eq!(ws.selection(), vec![last.clone()]);
        assert!(!ws.multi_selected());
    }

    // 回到第一行后，`Shift+Down` 与 `Shift+End` 仍正常扩选。
    app.pointer.modifiers = ModifiersState::empty();
    assert!(app.vim_list_key(&key("g"), "g"));
    assert!(app.vim_list_key(&key("g"), "g"));
    app.pointer.modifiers = ModifiersState::SHIFT;
    assert!(!app.vim_list_key(&Key::Named(NamedKey::ArrowDown), ""));
    app.on_key_tree(&Key::Named(NamedKey::ArrowDown));
    assert_eq!(app.editor.workspace.as_ref().unwrap().selection().len(), 2);
    assert!(!app.vim_list_key(&Key::Named(NamedKey::End), ""));
    app.on_key_tree(&Key::Named(NamedKey::End));
    assert_eq!(
        app.editor.workspace.as_ref().unwrap().selection().len(),
        count
    );

    // 已有范围多选时再按 `G`，收回为只选中最后一行。
    assert!(app.vim_list_key(&key("G"), "g"));
    {
        let ws = app.editor.workspace.as_ref().unwrap();
        assert_eq!(ws.selected, Some(count - 1));
        assert_eq!(ws.selection(), vec![last]);
        assert!(!ws.multi_selected());
    }
    app.pointer.modifiers = ModifiersState::empty();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `v` 之后的移动扩展选区，状态栏显示「可视」，`Esc` 结束可视选择、选区收回到当前行；`f` 打开
/// 文件树的过滤框（#878）。
#[test]
fn the_file_tree_selects_with_v_and_filters_with_f() {
    let (mut app, dir) = vim_app("vim-tree-visual", "one\n");
    app.show_files();
    paint(&mut app);
    let key = |c: &str| Key::Character(c.into());
    app.editor.workspace.as_mut().unwrap().select(Some(0));
    app.focus = Focus::Tree;
    for typed in ["v", "j", "j"] {
        assert!(app.vim_list_key(&key(typed), typed), "{typed}");
    }
    let ws = app.editor.workspace.as_ref().unwrap();
    assert_eq!((0..3).filter(|&i| ws.is_selected(i)).count(), 3);
    assert_eq!(ws.selected, Some(2));
    assert_eq!(app.vim_status().as_deref(), Some("可视"));
    app.on_key_tree(&Key::Named(NamedKey::Escape));
    let ws = app.editor.workspace.as_ref().unwrap();
    assert!(!ws.multi_selected() && ws.selected == Some(2));
    assert_eq!(app.vim_status(), None);
    // 可视选择中点到编辑区：可视选择结束，回到文件树后的移动不再扩选。
    assert!(app.vim_list_key(&key("v"), "v"));
    let text = app.layout.text;
    click(&mut app, (text.x + 40.0, text.y + 10.0));
    app.focus = Focus::Tree;
    assert!(app.vim_list_key(&key("k"), "k"));
    assert!(!app.editor.workspace.as_ref().unwrap().multi_selected());

    assert!(app.vim_list_key(&key("f"), "f"));
    assert_eq!(app.focus, Focus::TreeFilter);
    let _ = std::fs::remove_dir_all(&dir);
}
