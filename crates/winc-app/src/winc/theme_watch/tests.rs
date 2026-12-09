use std::fs;

use notify::event::{AccessKind, CreateKind, RenameMode};

use super::*;
use winc_config::{Config, ThemeChoice};

#[test]
fn theme_paths_exclude_other_config_files() {
    let config = Path::new("/config");
    let dir = config.join("themes");
    let create = |path: &str| {
        notify::Event::new(EventKind::Create(CreateKind::Any)).add_path(config.join(path))
    };
    for path in ["themes", "themes/dark.json", "themes/.dark.json.tmp"] {
        assert!(theme_event(&dir, &create(path)), "{path}");
    }
    for path in [
        "config.json",
        "state.json",
        "backups/file",
        "themes-old/dark.json",
    ] {
        assert!(!theme_event(&dir, &create(path)), "{path}");
    }
    let read =
        notify::Event::new(EventKind::Access(AccessKind::Read)).add_path(dir.join("dark.json"));
    assert!(!theme_event(&dir, &read));
    let rename = notify::Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
        .add_path(dir.join("dark.json"))
        .add_path(config.join("archived.json"));
    assert!(theme_event(&dir, &rename));
}

#[test]
fn theme_reload_updates_every_window_and_retains_the_configured_id() {
    let root = std::env::temp_dir().join(format!("winc-theme-reload-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("themes");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("custom.json");
    let config_path = root.join("config.json");
    let config_text = r#"{"theme":"dark","darkTheme":"custom"}"#;
    fs::write(&config_path, config_text).unwrap();
    let custom =
        |colour| format!(r##"{{"dark":true,"name":"Custom","colors":{{"frame":"#{colour}"}}}}"##);
    let themes = Arc::new(Themes::built_in());
    let template = Template {
        state_path: None,
        config_path: Some(config_path.clone()),
        backup_root: None,
        themes: Arc::clone(&themes),
    };
    let mut winc = Winc::new(None, Some(template));
    let dark = winc.add_detached(App::for_test(
        Editor::default(),
        Config {
            theme: Some(ThemeChoice::Dark),
            dark_theme: Some("custom".to_owned()),
            ..Config::default()
        },
    ));
    let light = winc.add_detached(App::for_test(
        Editor::default(),
        Config {
            theme: Some(ThemeChoice::Light),
            ..Config::default()
        },
    ));
    let light_palette = Arc::clone(&winc.app(light).palette);
    winc.app(dark).store.config_path = Some(config_path.clone());
    winc.app(dark).window.focused = false;

    let reload = |winc: &mut Winc| {
        let (themes, problems) = Themes::load(Some(&dir));
        winc.apply_theme_reload(Instant::now(), themes, problems);
    };
    fs::write(&file, custom("123456")).unwrap();
    reload(&mut winc);
    let loaded = Arc::clone(&winc.template.as_ref().unwrap().themes);
    assert_eq!(loaded.list(true).last().unwrap().name(), "Custom");
    for key in [dark, light] {
        assert!(Arc::ptr_eq(&winc.app(key).themes, &loaded));
    }
    assert_eq!(
        winc.app(dark).palette.frame_bg,
        cpui_render::Color::hex(0x123456)
    );
    assert!(Arc::ptr_eq(&winc.app(light).palette, &light_palette));

    reload(&mut winc);
    assert!(Arc::ptr_eq(
        &loaded,
        &winc.template.as_ref().unwrap().themes
    ));
    for key in [dark, light] {
        assert!(Arc::ptr_eq(&winc.app(key).themes, &loaded));
    }

    fs::write(&file, custom("654321")).unwrap();
    reload(&mut winc);
    assert_eq!(
        winc.app(dark).palette.frame_bg,
        cpui_render::Color::hex(0x654321)
    );

    let edited_at = Instant::now();
    if let Some(stale_started) = edited_at.checked_sub(Duration::from_secs(1)) {
        let (stale_themes, stale_problems) = Themes::load(Some(&dir));
        fs::remove_file(&file).unwrap();
        let (fresh_themes, _) = Themes::load(Some(&dir));
        let app = winc.app(dark);
        app.themes_edited_at = Some(edited_at);
        app.reload_themes(Arc::new(fresh_themes));
        winc.apply_theme_reload(stale_started, stale_themes, stale_problems);
        assert!(winc.app(dark).themes.index_of(true, "custom").is_none());
    } else {
        fs::remove_file(&file).unwrap();
    }
    reload(&mut winc);
    let app = winc.app(dark);
    assert_eq!(app.palette, themes.list(true)[0].palette);
    assert_eq!(app.config.dark_theme.as_deref(), Some("custom"));
    assert_eq!(fs::read_to_string(config_path).unwrap(), config_text);

    fs::write(&file, custom("654321")).unwrap();
    reload(&mut winc);
    assert_eq!(
        winc.app(dark).palette.frame_bg,
        cpui_render::Color::hex(0x654321)
    );

    let broken = dir.join("broken.json");
    fs::write(&broken, "{").unwrap();
    winc.app(light).window.focused = true;
    reload(&mut winc);
    assert!(winc.app(dark).notices.is_empty());
    assert_eq!(winc.app(light).notices.kind(), Some(NoticeKind::Warning));
    assert!(
        winc.app(light)
            .notices
            .take_text()
            .unwrap()
            .contains("broken.json")
    );
    reload(&mut winc);
    assert!(winc.app(light).notices.is_empty());

    fs::remove_file(&broken).unwrap();
    reload(&mut winc);
    fs::write(&broken, "{").unwrap();
    winc.app(light).window.focused = false;
    reload(&mut winc);
    assert_eq!(winc.app(dark).notices.kind(), Some(NoticeKind::Warning));
    assert!(
        winc.app(dark)
            .notices
            .text()
            .unwrap()
            .contains("broken.json")
    );
    assert!(winc.app(light).notices.is_empty());
    fs::remove_dir_all(root).unwrap();
}
