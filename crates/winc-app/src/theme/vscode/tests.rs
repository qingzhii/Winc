use super::*;

#[test]
fn inherited_jsonc_preserves_colors_and_ignores_language_specific_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("base.json");
    let path = dir.path().join("Dark+.jsonc");
    std::fs::write(&base, r##"{
        "colors":{"editor.background":"#202020","editor.foreground":"#eee","editor.selectionBackground":"#ffffff80","terminal.ansiBrightRed":"#ff4422"},
        "tokenColors":[{"scope":"comment","settings":{"foreground":"#ABCDEF"}}]
    }"##).unwrap();
    std::fs::write(
        &path,
        r##"{ // exported or installed JSONC
        "include":"./base.json",
        "colors":{"editorLineNumber.foreground":"#765432"},
        "tokenColors":[
            {"scope":["source.js comment","comment.line.js"],"settings":{"foreground":"#f00"}},
            {"scope":"entity.name.function, support.function","settings":{"foreground":"#DCDCAA"}},
        ],
        "semanticTokenColors":{"function:rust":"#012345"}
    }"##,
    )
    .unwrap();
    let theme = convert(&path, None, false).unwrap();
    assert_eq!(theme.name, "Dark+");
    assert!(theme.palette.dark);
    assert_eq!(theme.tokens.card, Color::hex(0x202020));
    assert_eq!(theme.tokens.syntax[0], Color::hex(0xEEEEEE));
    assert_eq!(theme.tokens.syntax[5], Color::hex(0xABCDEF));
    assert_eq!(theme.tokens.syntax[6], Color::hex(0xDCDCAA));
    assert_eq!(theme.tokens.ansi[9], Color::hex(0xFF4422));
    assert_eq!(theme.skipped, 2);
    let file = theme.file("Saved copy");
    assert!(file.contains(r##""selection": "#909090""##));
    std::fs::remove_file(base).unwrap();
    std::fs::remove_file(path).unwrap();
    let (loaded, warnings) = custom::parse_theme("saved", &file).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(
        loaded.palette.syntax_function,
        theme.palette.syntax_function
    );
}

#[test]
fn malformed_sources_report_the_failing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("theme.json");
    for (file, error) in [
        (r#"{"include":"missing.json"}"#, "missing.json"),
        (r#"{"include":"theme.json"}"#, "theme.json"),
        ("{}", "theme.json"),
        (
            r#"{"colors":{"editor.background":"bad"}}"#,
            "editor.background",
        ),
        (r#"{"tokenColors":{}}"#, "tokenColors"),
    ] {
        std::fs::write(&path, file).unwrap();
        assert!(convert(&path, None, false).unwrap_err().contains(error));
    }
}

#[test]
fn installed_variants_use_manifest_names_and_appearance() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("test")).unwrap();
    std::fs::write(root.join("extensions.json"),r#"[{"relativeLocation":"test","identifier":{"id":"pub.test"}},{"relativeLocation":"gone"}]"#).unwrap();
    std::fs::write(root.join("test/package.json"),r#"{"contributes":{"themes":[{"label":"Light","uiTheme":"hc-light","path":"a.json"},{"label":"Dark","uiTheme":"vs-dark","path":"b.json"}]}}"#).unwrap();
    std::fs::write(
        root.join("test/a.json"),
        r##"{"name":"internal","tokenColors":"rules.tmTheme"}"##,
    )
    .unwrap();
    std::fs::write(root.join("test/rules.tmTheme"),r##"<?xml version="1.0"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist><dict><key>settings</key><array><dict><key>scope</key><string>comment</string><key>settings</key><dict><key>foreground</key><string>#124578</string></dict></dict></array></dict></plist>"##).unwrap();
    let (sources, errors) = installed(root);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("gone"));
    assert_eq!(sources.len(), 2);
    let source = &sources[1];
    assert_eq!(source.extension, "pub.test");
    let theme = convert(&source.path, Some(source), true).unwrap();
    assert_eq!(theme.name, "Light");
    assert!(!theme.palette.dark);
    assert_eq!(theme.tokens.syntax[5], Color::hex(0x124578));
}
