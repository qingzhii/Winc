//! 分栏预览的位置、鼠标交互与设置写回。

use winc_config::SplitPosition;

use super::*;
use crate::app::input::context_menu::MenuCommand;
use crate::layout::SettingControl;

#[test]
fn markdown_settings_save_split_preview_position_and_relayout_immediately() {
    let (mut app, dir) = readme("md-split-position-setting", false, PreviewMode::Split);
    let config_path = dir.join("settings.json");
    app.store.config_path = Some(config_path.clone());
    app.open_settings();
    app.settings_show_page(SettingsPage::Markdown);
    paint(&mut app);

    let setting = Setting::SplitPreviewPosition;
    assert_eq!(setting.control(), SettingControl::Choice);
    let commands = SplitPosition::ALL.map(MenuCommand::SplitPreviewPosition);
    use SplitPosition::*;
    for position in [Left, Bottom, Top, Right] {
        app.settings_open_menu(setting);
        assert_eq!(menu_commands(&app), commands.map(|c| (c, true)));
        let selected = MenuCommand::SplitPreviewPosition(position);
        app.run_menu_command(selected);
        for command in commands {
            assert_eq!(app.menu_checked(command), command == selected);
        }
        assert_eq!(app.config.split_preview_position, Some(position));
        let (saved, problems) = Config::load_from(&config_path);
        assert!(problems.is_empty());
        assert_eq!(saved.split_preview_position, Some(position));
        let (source, preview) = (app.layout.editor, app.layout.split);
        let first = if position.vertical() {
            preview.y < source.y
        } else {
            preview.x < source.x
        };
        assert_eq!(first, position.preview_first());
    }
    app.settings.search.set_text(setting.label());
    app.settings_search_changed();
    assert!(app.settings_layout().row(setting).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 上下分栏时分隔线上下拖动，改变两边的高度；双击恢复各占一半。
#[test]
fn the_split_divider_drags_across_the_split() {
    let (mut app, dir) = readme("md-split-rows", false, PreviewMode::Split);
    app.config.split_preview_position = Some(SplitPosition::Top);
    app.relayout();
    paint(&mut app);
    let (source, preview) = (app.layout.editor, app.layout.split);
    assert_eq!(preview.bottom() + 1.0, source.y);

    let divider = app.layout.split_divider;
    let (x, y) = (divider.x + divider.w / 2.0, divider.y + divider.h / 2.0);
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(x + 30.0, y + 60.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert_eq!(app.layout.split.h, preview.h + 60.0);
    assert_eq!(app.layout.editor.h, source.h - 60.0);

    let divider = app.layout.split_divider;
    double_click(&mut app, (x, divider.y + divider.h / 2.0));
    paint(&mut app);
    assert_eq!((app.layout.split, app.layout.editor), (preview, source));
    let _ = std::fs::remove_dir_all(&dir);
}
