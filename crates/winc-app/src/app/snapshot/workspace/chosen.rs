//! 用户为文件选择的语言和编码：为扩展名记下的语言，以及热退出、重新启动后的恢复。

use super::session::backup_root;
use super::*;

/// 在状态栏为内置规则认不出的扩展名选了语言：写入配置，已打开和之后打开的同扩展名文件（不区分
/// 大小写）都改用它，在哪个文件上改选都一起改；改选纯文本时取消。内置规则认得的扩展名不记。
#[test]
fn a_language_chosen_for_an_unrecognized_extension_applies_to_its_files() {
    let dir = sample_folder("extension-languages");
    for name in ["first.ux", "second.UX", "third.ux"] {
        std::fs::write(dir.join(name), "<template>\n  <p>Hello</p>\n</template>\n").unwrap();
    }
    let mut app = app_with(&dir, false);
    let open = |app: &mut App, name: &str| {
        app.open_path(&dir.join(name));
        app.editor.active().unwrap().id
    };
    let language = |app: &App, id| app.editor.document(id).unwrap().highlighter.language().id;
    let vue = (winc_syntax::languages().iter())
        .position(|language| language.id == "vue")
        .unwrap();

    let second = open(&mut app, "second.UX");
    let first = open(&mut app, "first.ux");
    assert_eq!(language(&app, first), "text");
    app.run_status_command(MenuCommand::UseLanguage(vue), first);
    let expected = |id: &str| std::collections::BTreeMap::from([("ux".to_owned(), id.to_owned())]);
    assert_eq!(app.config.extension_languages, expected("vue"));
    assert_eq!(language(&app, second), "vue");
    let third = open(&mut app, "third.ux");
    assert_eq!(language(&app, third), "vue");

    let html = (winc_syntax::languages().iter())
        .position(|language| language.id == "html")
        .unwrap();
    app.run_status_command(MenuCommand::UseLanguage(html), third);
    for id in [first, second, third] {
        assert_eq!(language(&app, id), "html");
    }

    let rust = open(&mut app, "short.rs");
    app.run_status_command(MenuCommand::UseLanguage(vue), rust);
    assert_eq!(app.config.extension_languages, expected("html"));

    open(&mut app, "first.ux");
    app.run_status_command(MenuCommand::UsePlainText, first);
    assert!(app.config.extension_languages.is_empty());
    for id in [first, second, third] {
        assert_eq!(language(&app, id), "text");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：开启热退出时，在状态栏改过语言的未命名文档重新启动后回到纯文本。
#[test]
fn chosen_languages_return_after_a_hot_exit() {
    let dir = search_folder("hot-exit-language");
    let root = backup_root("hot-exit-language");
    let language = |id| winc_syntax::by_id(id).unwrap();
    let mut app = app_with(&dir.join("src/main.rs"), false);
    app.backup.root = Some(root.clone());
    app.new_file();
    app.run(Command::Insert("{}".into()));
    app.use_language(language("json"));
    app.open_path(&dir.join("Cargo.toml"));
    app.use_language(language("text"));
    app.open_path(&dir.join("src/config.rs"));
    app.use_language(language("markdown"));
    // 「自动检测」回到按文件名识别：不再记下语言。
    app.activate_tab(0);
    app.use_language(language("markdown"));
    let id = app.editor.active().unwrap().id;
    app.run_status_command(MenuCommand::DetectLanguage, id);
    assert!(app.editor.active().unwrap().chosen_language().is_none());
    app.activate_tab(1);

    app.request_quit();
    assert!(app.closing.prompt.is_none() && app.closing.quit_requested);
    app.save_session();
    let session = app.state.last_session().cloned().unwrap();
    let expected = [
        (dir.join("Cargo.toml"), "text".to_owned()),
        (dir.join("src/config.rs"), "markdown".to_owned()),
    ];
    assert_eq!(session.languages, expected);

    // 下次启动：未命名文档的语言取自备份，文件的语言取自现场，尚未读取的标签读取后仍保留。
    drop(app);
    let mut editor = Editor::default();
    assert!(crate::open_session_folder(&mut editor, &session));
    let restored = crate::app::restore_at_launch(&mut editor, Some(&session), Some(&root));
    let mut next = App::for_test(editor, Config::default());
    next.backup.root = Some(root.clone());
    next.adopt_restored(restored);
    assert!(next.editor.load(3));
    let languages: Vec<_> = (next.editor.documents.iter())
        .map(|doc| {
            (
                doc.highlighter.language().id,
                doc.chosen_language().is_some(),
            )
        })
        .collect();
    let expected = [
        ("rust", false),
        ("json", true),
        ("text", true),
        ("markdown", true),
    ];
    assert_eq!(languages, expected);
    assert_eq!(next.editor.active, Some(1));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&root);
}

/// 回归：没有未保存修改的文件「通过编码重新打开」选的编码，重新启动后回到自动识别的编码；
/// 有备份的文件恢复后不再记着该编码，之后从磁盘重读时按自动识别的编码解码。
#[test]
fn reopened_encodings_return_after_a_restart() {
    use winc_editor::encoding::CHOICES;
    let dir = search_folder("session-encoding");
    let root = backup_root("session-encoding");
    let choice = CHOICES.iter().position(|(_, name)| name.contains("GBK"));
    let (choice, gbk) = (choice.unwrap(), CHOICES[choice.unwrap()].0);
    let files = [dir.join("a.txt"), dir.join("b.txt"), dir.join("c.txt")];
    for file in &files {
        std::fs::write(file, gbk.encode("简体中文").unwrap()).unwrap();
    }
    let mut app = app_with(&dir.join("src/main.rs"), false);
    app.backup.root = Some(root.clone());
    for file in &files {
        app.open_path(file);
        let id = app.editor.active().unwrap().id;
        assert_ne!(app.editor.active().unwrap().encoding, gbk);
        app.run_status_command(MenuCommand::ReopenEncoding(choice), id);
        assert_eq!(app.editor.active().unwrap().encoding, gbk);
    }
    // 第三个文件有未保存的修改，内容取自备份。
    app.run(Command::Insert("x".into()));
    app.activate_tab(0);
    app.request_quit();
    assert!(app.closing.prompt.is_none() && app.closing.quit_requested);
    app.save_session();
    let session = app.state.last_session().cloned().unwrap();
    let expected = files.clone().map(|file| (file, "GBK".to_owned()));
    assert_eq!(session.encodings, expected);

    // 下次启动：前两个文件尚未读取，读取时按 GBK 解码；没有读取的标签再次退出时仍记着编码。
    drop(app);
    let mut editor = Editor::default();
    assert!(crate::open_session_folder(&mut editor, &session));
    let restored = crate::app::restore_at_launch(&mut editor, Some(&session), Some(&root));
    let mut next = App::for_test(editor, Config::default());
    next.backup.root = Some(root.clone());
    next.adopt_restored(restored);
    let pending: Vec<_> = (next.editor.documents.iter())
        .map(winc_editor::Document::is_pending)
        .collect();
    assert_eq!(pending, [false, true, true, false]);
    next.activate_tab(2);
    next.poll_loads();
    next.save_session();
    let again = next.state.last_session().unwrap();
    assert_eq!(again.encodings, expected);
    assert!(next.editor.load(1));
    let docs = &next.editor.documents[1..];
    for (doc, text) in docs.iter().zip(["简体中文", "简体中文", "x简体中文"]) {
        assert_eq!((doc.encoding, doc.chosen_encoding()), (gbk, Some(gbk)));
        assert_eq!(doc.text().rope().unwrap().to_string(), text);
    }

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&root);
}
