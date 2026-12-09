//! 文件树多选的测试：⌘ 单击、⇧ 单击、⇧↑↓ 选中多项，对选中的各项删除、复制、复制路径、
//! 拖动移动（按着 ⌥ 时复制），剪切后粘贴移动，一起打开，比较两个文件。

use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::*;

/// 返回文件树里选中的各项的名字，按显示顺序。
fn selected_names(app: &App) -> Vec<String> {
    app.editor
        .workspace
        .as_ref()
        .unwrap()
        .selection()
        .iter()
        .map(|p| winc_editor::display_name(p).into_owned())
        .collect()
}

/// 按着 `modifiers` 单击文件树第 `index` 行。
fn click_row_with(app: &mut App, index: usize, modifiers: ModifiersState) {
    app.pointer.modifiers = modifiers;
    let at = tree_row_center(app, index);
    click(app, at);
    app.pointer.modifiers = ModifiersState::empty();
}

/// 返回文件树第 `from` 到第 `to` 行（含）的名字。
fn names_between(app: &App, from: usize, to: usize) -> Vec<String> {
    app.editor.workspace.as_ref().unwrap().rows()[from..=to]
        .iter()
        .map(|e| e.name.clone())
        .collect()
}

#[test]
fn command_and_shift_clicks_build_a_selection_and_a_plain_click_resets_it() {
    let dir = sample_folder("tree-multi-select");
    let mut app = app_with(&dir, false);
    paint(&mut app);

    let a = row_of(&app, "a.txt");
    let docker = row_of(&app, "Dockerfile");
    let short = row_of(&app, "short.rs");
    click_row_with(&mut app, a, ModifiersState::empty());
    assert_eq!(app.editor.active().unwrap().name(), "a.txt");

    // ⌘ 单击加选、再点一次移出；只改选区，不打开文件。
    click_row_with(&mut app, docker, command_modifiers());
    assert_eq!(selected_names(&app), ["a.txt", "Dockerfile"]);
    assert_eq!(app.editor.active().unwrap().name(), "a.txt");
    click_row_with(&mut app, a, command_modifiers());
    assert_eq!(selected_names(&app), ["Dockerfile"]);

    // ⇧ 单击从上一次单击的那一行选到这一行。
    click_row_with(&mut app, short, ModifiersState::SHIFT);
    assert_eq!(selected_names(&app), names_between(&app, a, short));

    // 普通单击只选这一行。
    click_row_with(&mut app, docker, ModifiersState::empty());
    assert_eq!(selected_names(&app), ["Dockerfile"]);
    assert_eq!(app.editor.active().unwrap().name(), "Dockerfile");

    // ⇧↓ 往下扩展，Esc 退回只选当前行，再按 Esc 才回到编辑区。
    app.pointer.modifiers = ModifiersState::SHIFT;
    app.on_key_tree(&Key::Named(NamedKey::ArrowDown));
    app.on_key_tree(&Key::Named(NamedKey::ArrowDown));
    app.pointer.modifiers = ModifiersState::empty();
    assert_eq!(
        selected_names(&app),
        names_between(&app, docker, docker + 2)
    );
    app.on_key_tree(&Key::Named(NamedKey::Escape));
    assert_eq!(
        selected_names(&app),
        names_between(&app, docker + 2, docker + 2)
    );
    assert_eq!(app.focus, Focus::Tree);
    app.on_key_tree(&Key::Named(NamedKey::Escape));
    assert_eq!(app.focus, Focus::Editor);

    // 焦点在文件树时 ⌘A 选中所有看得见的行。
    app.focus = Focus::Tree;
    app.run_action(crate::keymap::Action::SelectAll);
    let rows = app.editor.workspace.as_ref().unwrap().rows().len();
    assert_eq!(selected_names(&app).len(), rows);

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_menu_copies_selected_files_as_prompt() {
    let dir = sample_folder("tree-copy-prompt");
    std::fs::write(dir.join("short.rs"), "fn main() {}").unwrap();
    std::fs::write(dir.join("a.txt"), "你好\n").unwrap();
    let mut app = app_with(&dir, false);
    paint(&mut app);

    let code = row_of(&app, "short.rs");
    let text = row_of(&app, "a.txt");
    let binary = row_of(&app, "data.bin");
    let folder = row_of(&app, "src");

    let code_at = tree_row_center(&app, code);
    right_click(&mut app, code_at);
    assert!(menu_commands(&app).contains(&(MenuCommand::CopyAsPrompt, true)));
    app.run_menu_command(MenuCommand::CopyAsPrompt);
    assert_eq!(
        app.clipboard.copied.as_deref(),
        Some("File: short.rs\n```rs\nfn main() {}\n```\n\n")
    );

    let binary_at = tree_row_center(&app, binary);
    let folder_at = tree_row_center(&app, folder);
    let copied = app.clipboard.copied.clone();
    right_click(&mut app, binary_at);
    app.run_menu_command(MenuCommand::CopyAsPrompt);
    assert_eq!(app.clipboard.copied, copied);
    assert_eq!(
        app.notices.kind(),
        Some(NoticeKind::Warning),
        "没有可复制的文件时说明原因"
    );
    right_click(&mut app, folder_at);
    assert!(menu_commands(&app).contains(&(MenuCommand::CopyAsPrompt, true)));
    app.run_menu_command(MenuCommand::CopyAsPrompt);
    assert!(
        app.clipboard
            .copied
            .as_deref()
            .unwrap()
            .starts_with("File: src/main.rs\n")
    );

    click_row_with(&mut app, text, ModifiersState::empty());
    click_row_with(&mut app, binary, command_modifiers());
    click_row_with(&mut app, code, command_modifiers());
    assert_eq!(selected_names(&app), ["a.txt", "data.bin", "short.rs"]);
    right_click(&mut app, code_at);
    assert!(menu_commands(&app).contains(&(MenuCommand::CopyAsPrompt, true)));
    app.run_menu_command(MenuCommand::CopyAsPrompt);
    assert_eq!(
        app.clipboard.copied.as_deref(),
        Some(concat!(
            "File: a.txt\n```txt\n你好\n```\n\n",
            "File: short.rs\n```rs\nfn main() {}\n```\n\n",
        ))
    );

    // 有未保存修改的文件复制编辑器中的内容。
    let short = app.editor.workspace.as_ref().unwrap().root.join("short.rs");
    app.open_path(&short);
    app.select(0, 0);
    app.run(Command::Insert("// edited\n".into()));
    app.copy_as_prompt(vec![short]);
    assert_eq!(
        app.clipboard.copied.as_deref(),
        Some("File: short.rs\n```rs\n// edited\nfn main() {}\n```\n\n")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn copy_as_prompt_respects_ignore_rules_only_when_expanding_folders() {
    let dir = sample_folder("tree-copy-prompt-ignore");
    let selected = dir.join("src");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".gitignore"), "target/\n*.o\n/src/vendor/\n").unwrap();
    std::fs::create_dir_all(selected.join("vendor/.git")).unwrap();
    std::fs::write(selected.join("vendor/.gitignore"), "private.rs\n").unwrap();
    std::fs::write(selected.join("vendor/lib.rs"), "nested repository").unwrap();
    std::fs::write(
        selected.join("vendor/private.rs"),
        "ignored by nested repository",
    )
    .unwrap();
    std::fs::create_dir_all(selected.join("target")).unwrap();
    let compiled = selected.join("target/compiled.rs");
    std::fs::write(&compiled, "generated").unwrap();
    std::fs::write(selected.join("cache.o"), "generated").unwrap();

    let mut app = app_with(&dir, false);
    paint(&mut app);
    let folder_at = tree_row_center(&app, row_of(&app, "src"));
    right_click(&mut app, folder_at);
    assert!(menu_commands(&app).contains(&(MenuCommand::CopyAsPrompt, true)));
    app.run_menu_command(MenuCommand::CopyAsPrompt);
    let copied = app.clipboard.copied.as_deref().unwrap();
    assert!(copied.contains("File: src/main.rs\n"));
    assert!(!copied.contains("generated"));
    assert!(copied.contains("File: src/vendor/lib.rs\n"));
    assert!(!copied.contains("vendor/private.rs"));

    app.copy_as_prompt(vec![selected, compiled.clone(), compiled]);
    let copied = app.clipboard.copied.as_deref().unwrap();
    assert!(copied.contains("File: src/main.rs\n"));
    assert_eq!(copied.matches("File: src/target/compiled.rs\n").count(), 1);
    assert!(!copied.contains("cache.o"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn copy_as_prompt_keeps_explicit_file_symlinks() {
    let dir = sample_folder("tree-copy-prompt-symlink");
    let file = dir.join("short.rs");
    let link = dir.join("symlink.rs");
    std::os::unix::fs::symlink(file, &link).unwrap();
    std::fs::write(dir.join(".gitignore"), "symlink.rs\n").unwrap();

    let mut app = app_with(&dir, false);
    app.copy_as_prompt(vec![link]);
    let copied = app.clipboard.copied.as_deref().unwrap();
    assert!(copied.starts_with("File: symlink.rs\n"));
    assert!(copied.contains("fn main()"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn copy_as_prompt_limits_matching_files_without_replacing_clipboard() {
    let dir = sample_folder("tree-copy-prompt-limits");
    let selected = dir.join("src");
    let mut app = app_with(&dir, false);
    app.set_clipboard("previous".into(), false);
    for i in 0..=winc_editor::MAX_PROMPT_FILES {
        std::fs::write(selected.join(format!("{i}.o")), "generated").unwrap();
    }

    app.copy_as_prompt(vec![selected.clone()]);
    assert_eq!(app.clipboard.copied.as_deref(), Some("previous"));
    assert_eq!(app.notices.kind(), Some(NoticeKind::Warning));

    std::fs::write(dir.join(".gitignore"), "*.o\n").unwrap();
    app.copy_as_prompt(vec![selected]);
    assert!(
        app.clipboard
            .copied
            .as_deref()
            .unwrap()
            .starts_with("File: src/main.rs\n")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_menu_copies_file_and_folder_names() {
    let dir = sample_folder("tree-copy-file-name");
    let mut app = app_with(&dir, false);
    paint(&mut app);

    let src = row_of(&app, "src");
    click_row_with(&mut app, src, ModifiersState::empty());
    let main = row_of(&app, "main.rs");
    for (row, name) in [(main, "main.rs"), (src, "src")] {
        let at = tree_row_center(&app, row);
        right_click(&mut app, at);
        assert!(menu_commands(&app).windows(2).any(|items| items
            == [
                (MenuCommand::CopyRelativePath, true),
                (MenuCommand::CopyFileName, true),
            ]));
        app.run_menu_command(MenuCommand::CopyFileName);
        assert_eq!(app.clipboard.copied.as_deref(), Some(name));
        assert_eq!(
            app.status.message.as_deref(),
            Some(winc_i18n::t!("menu-copied-file-name"))
        );
    }

    click_row_with(&mut app, main, command_modifiers());
    assert_eq!(selected_names(&app), ["src", "main.rs"]);
    let at = tree_row_center(&app, main);
    right_click(&mut app, at);
    app.run_menu_command(MenuCommand::CopyFileName);
    assert_eq!(app.clipboard.copied.as_deref(), Some("src\nmain.rs"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_menu_on_a_selection_copies_and_deletes_every_selected_item() {
    let dir = sample_folder("tree-multi-menu");
    let mut app = app_with(&dir, false);
    app.trash = delete_for_test;
    paint(&mut app);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    let src = row_of(&app, "src");
    let a = row_of(&app, "a.txt");
    let cargo = row_of(&app, "Cargo.toml");
    click_row_with(&mut app, a, ModifiersState::empty());
    click_row_with(&mut app, cargo, command_modifiers());
    click_row_with(&mut app, src, command_modifiers());
    assert_eq!(selected_names(&app), ["src", "a.txt", "Cargo.toml"]);

    // 右键点在选区里：选区不变，菜单只有对多项有意义的几项。
    let at = tree_row_center(&app, cargo);
    right_click(&mut app, at);
    assert_eq!(selected_names(&app), ["src", "a.txt", "Cargo.toml"]);
    let commands: Vec<MenuCommand> = menu_commands(&app).into_iter().map(|(c, _)| c).collect();
    assert_eq!(
        commands,
        [
            MenuCommand::OpenFiles,
            MenuCommand::CompareFiles,
            MenuCommand::Cut,
            MenuCommand::Copy,
            MenuCommand::CopyPath,
            MenuCommand::CopyRelativePath,
            MenuCommand::CopyFileName,
            MenuCommand::CopyAsPrompt,
            MenuCommand::Delete,
        ]
    );

    // 复制路径一行一个，复制的文件按显示顺序。
    app.run_menu_command(MenuCommand::CopyRelativePath);
    assert_eq!(
        app.clipboard.copied.as_deref(),
        Some("src\na.txt\nCargo.toml")
    );
    right_click(&mut app, at);
    app.run_menu_command(MenuCommand::Copy);
    let expected: Vec<PathBuf> = ["src", "a.txt", "Cargo.toml"]
        .iter()
        .map(|n| root.join(n))
        .collect();
    assert_eq!(app.clipboard.copied_files, expected);

    // 删除一次删掉全部。
    right_click(&mut app, at);
    app.run_menu_command(MenuCommand::Delete);
    for path in &expected {
        assert!(!path.exists(), "{}", path.display());
    }
    let moved = format!("已将 3 项移到{}", crate::app::snapshot::trash_name());
    assert_eq!(app.status.message.as_deref(), Some(moved.as_str()));
    assert!(!app.editor.workspace.as_ref().unwrap().multi_selected());

    // 右键点在选区外：只选那一行，菜单是平常的。
    let docker = row_of(&app, "Dockerfile");
    click_row_with(&mut app, docker, ModifiersState::empty());
    click_row_with(&mut app, docker + 1, command_modifiers());
    let at = tree_row_center(&app, docker + 2);
    right_click(&mut app, at);
    assert_eq!(selected_names(&app).len(), 1);
    assert!(
        menu_commands(&app)
            .iter()
            .any(|(c, _)| *c == MenuCommand::Rename)
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn delete_key_trashes_the_selection_and_a_selected_folder_covers_its_children() {
    let dir = sample_folder("tree-multi-delete-key");
    let mut app = app_with(&dir, false);
    app.trash = delete_for_test;
    paint(&mut app);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    // 展开 `src`，连同其中的 `main.rs` 一起选中：只删除 `src` 一次，不会再删除已不存在的
    // `main.rs`。
    let src = row_of(&app, "src");
    click_row_with(&mut app, src, ModifiersState::empty());
    let main = row_of(&app, "main.rs");
    click_row_with(&mut app, main, ModifiersState::SHIFT);
    let a = row_of(&app, "a.txt");
    click_row_with(&mut app, a, command_modifiers());
    assert_eq!(selected_names(&app), ["src", "main.rs", "a.txt"]);
    assert_eq!(app.tree_targets(), [root.join("src"), root.join("a.txt")]);

    app.run_action(crate::keymap::Action::DeleteFile);
    assert!(!root.join("src").exists());
    assert!(!root.join("a.txt").exists());
    let moved = format!("已将 2 项移到{}", crate::app::snapshot::trash_name());
    assert_eq!(app.status.message.as_deref(), Some(moved.as_str()));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn permanent_delete_skips_the_trash() {
    let dir = sample_folder("tree-permanent-delete");
    let mut app = app_with(&dir, false);
    // 用到废纸篓就失败。
    app.trash = |_| Err(std::io::Error::other("trash"));
    paint(&mut app);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    // 确认框说明无法恢复，按钮是「永久删除」；平常的删除是移到废纸篓。
    let file = [root.join("a.txt")];
    let (message, _, button) = app.delete_prompt(&file, true);
    assert_eq!(message, "要永久删除「a.txt」吗？");
    assert_eq!(button, "永久删除");
    let (_, _, button) = app.delete_prompt(&file, false);
    assert_eq!(
        button,
        format!("移到{}", crate::app::snapshot::trash_name())
    );

    let a = row_of(&app, "a.txt");
    click_row_with(&mut app, a, ModifiersState::empty());
    app.run_action(crate::keymap::Action::DeleteFilePermanently);
    assert!(!root.join("a.txt").exists());
    assert_eq!(app.status.message.as_deref(), Some("已删除：a.txt"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn dragging_a_selected_row_moves_the_whole_selection() {
    let dir = sample_folder("tree-multi-drag");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    let mut app = app_with(&dir, false);
    paint(&mut app);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    let a = row_of(&app, "a.txt");
    let short = row_of(&app, "short.rs");
    click_row_with(&mut app, a, ModifiersState::empty());
    click_row_with(&mut app, short, command_modifiers());

    // 按在选区里的一行上拖到 lib：两项一起移过去，移过去以后仍选中这两项。
    let lib = row_of(&app, "lib");
    let (x, y) = tree_row_center(&app, short);
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(selected_names(&app), ["a.txt", "short.rs"]);
    let (_, lib_y) = tree_row_center(&app, lib);
    app.on_mouse_move(x + 10.0, lib_y);
    assert_eq!(app.tree_dragging().unwrap().paths.len(), 2);
    app.on_mouse_up(MouseButton::Left);
    assert!(root.join("lib/a.txt").is_file());
    assert!(root.join("lib/short.rs").is_file());
    assert!(!root.join("a.txt").exists());
    assert_eq!(selected_names(&app), ["a.txt", "short.rs"]);

    // 在选区里的一行上按下又松开（没有拖动）：只选这一行并打开它。
    let moved = row_of(&app, "short.rs");
    click_row_with(&mut app, moved, ModifiersState::empty());
    assert_eq!(selected_names(&app), ["short.rs"]);
    assert_eq!(app.editor.active().unwrap().name(), "short.rs");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cut_and_paste_in_the_tree_moves_the_selection_once() {
    let dir = sample_folder("tree-multi-cut");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    let mut app = app_with(&dir, false);
    paint(&mut app);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    let a = row_of(&app, "a.txt");
    let short = row_of(&app, "short.rs");
    click_row_with(&mut app, a, ModifiersState::empty());
    click_row_with(&mut app, short, command_modifiers());
    app.focus = Focus::Tree;
    app.run_action(crate::keymap::Action::Cut);
    assert_eq!(
        *app.link.shared.cut_files.borrow(),
        [root.join("a.txt"), root.join("short.rs")]
    );
    assert_eq!(
        app.clipboard.copied_files,
        *app.link.shared.cut_files.borrow()
    );
    assert_eq!(app.status.message.as_deref(), Some("已剪切 2 项"));

    // 粘贴到 lib：两项移过去，剪切的记录清掉，移过去的两项选中。
    let lib = row_of(&app, "lib");
    click_row_with(&mut app, lib, ModifiersState::empty());
    app.focus = Focus::Tree;
    app.run_action(crate::keymap::Action::Paste);
    assert!(root.join("lib/a.txt").is_file());
    assert!(root.join("lib/short.rs").is_file());
    assert!(!root.join("a.txt").exists() && !root.join("short.rs").exists());
    assert!(app.link.shared.cut_files.borrow().is_empty());
    assert_eq!(selected_names(&app), ["a.txt", "short.rs"]);

    // 先前剪切过的文件不参与这次复制：按普通复制处理。
    let docker = row_of(&app, "Dockerfile");
    click_row_with(&mut app, docker, ModifiersState::empty());
    app.focus = Focus::Tree;
    app.run_action(crate::keymap::Action::Cut);
    app.run_action(crate::keymap::Action::Copy);
    assert!(app.link.shared.cut_files.borrow().is_empty());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn opening_and_comparing_a_selection() {
    let dir = sample_folder("tree-multi-open");
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(dir.join("short.rs"), "one\nthree\n").unwrap();
    let mut app = app_with(&dir, false);
    paint(&mut app);

    // ⌘↓ 打开选中的各个文件（目录跳过），选区留着。
    let src = row_of(&app, "src");
    let a = row_of(&app, "a.txt");
    let short = row_of(&app, "short.rs");
    click_row_with(&mut app, a, ModifiersState::empty());
    click_row_with(&mut app, short, command_modifiers());
    click_row_with(&mut app, src, command_modifiers());
    app.focus = Focus::Tree;
    app.run_action(crate::keymap::Action::OpenSelected);
    let open: Vec<String> = app
        .editor
        .documents
        .iter()
        .map(|d| d.name().into_owned())
        .collect();
    assert!(open.contains(&"a.txt".to_owned()) && open.contains(&"short.rs".to_owned()));
    assert_eq!(selected_names(&app), ["src", "a.txt", "short.rs"]);
    assert_eq!(app.focus, Focus::Tree);

    // 正好两个文件：菜单里有「比较所选文件」，打开两边的差异。
    let src = row_of(&app, "src");
    click_row_with(&mut app, src, command_modifiers());
    assert_eq!(selected_names(&app), ["a.txt", "short.rs"]);
    let at = tree_row_center(&app, row_of(&app, "a.txt"));
    right_click(&mut app, at);
    app.run_menu_command(MenuCommand::CompareFiles);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.title.as_deref(), Some("a.txt ↔ short.rs"));
    let view = doc.diff.as_deref().unwrap();
    assert_eq!(view.old.title, "a.txt");
    assert_eq!(view.new.title, "short.rs");

    // 两个一样的文件只提示。
    std::fs::write(
        dir.join("same.txt"),
        std::fs::read(dir.join("a.txt")).unwrap(),
    )
    .unwrap();
    let tabs = app.editor.documents.len();
    app.compare_files(&dir.join("a.txt"), &dir.join("same.txt"));
    assert_eq!(app.editor.documents.len(), tabs);
    assert_eq!(
        app.status.message.as_deref(),
        Some("「a.txt」与「same.txt」相同")
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn option_dragging_copies_the_selection_instead_of_moving_it() {
    let dir = sample_folder("tree-multi-copy-drag");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    let mut app = app_with(&dir, false);
    paint(&mut app);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    let a = row_of(&app, "a.txt");
    let short = row_of(&app, "short.rs");
    click_row_with(&mut app, a, ModifiersState::empty());
    click_row_with(&mut app, short, command_modifiers());

    let lib = row_of(&app, "lib");
    let (x, y) = tree_row_center(&app, short);
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    let (_, lib_y) = tree_row_center(&app, lib);
    app.pointer.modifiers = ModifiersState::ALT;
    app.on_mouse_move(x + 10.0, lib_y);
    app.on_mouse_up(MouseButton::Left);
    app.pointer.modifiers = ModifiersState::empty();
    for name in ["a.txt", "short.rs"] {
        assert!(root.join(name).is_file(), "{name}");
        assert!(root.join("lib").join(name).is_file(), "{name}");
    }
    assert_eq!(selected_names(&app), ["a.txt", "short.rs"]);
    assert!(app.editor.workspace.as_ref().unwrap().selection()[0].starts_with(root.join("lib")));

    std::fs::remove_dir_all(&dir).unwrap();
}
