//! 复制图片的测试：图片预览、SVG 预览和文件树中的「复制图片」，以及复制期间剪贴板被替换。

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use super::*;

/// 返回剪贴板中图片的大小（像素）。
fn copied_size(app: &App) -> (u32, u32) {
    let png = app
        .clipboard
        .copied_image
        .as_deref()
        .expect("剪贴板中有图片");
    let picture = winc_preview::image::load_bytes(png).unwrap();
    (picture.width, picture.height)
}

#[test]
fn right_clicking_a_picture_copies_its_pixels() {
    let (mut app, dir) = small_image("copy-picture");
    let area = app.layout.editor;
    right_click(&mut app, (area.x + area.w / 2.0, area.y + area.h / 2.0));
    let menu = app.overlays.context_menu.as_ref().unwrap();
    assert!(matches!(menu.target, MenuTarget::Picture));
    assert_eq!(menu_commands(&app), [(MenuCommand::CopyImage, true)]);
    app.clipboard.copied = Some("旧内容".into());
    app.run_menu_command(MenuCommand::CopyImage);
    app.wait_for_copied_image();
    assert_eq!(copied_size(&app), (8, 8));
    assert_eq!(app.clipboard.copied, None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn svgs_are_copied_at_their_declared_size() {
    let (mut app, dir) = large_image("copy-svg");
    app.copy_shown_picture();
    app.wait_for_copied_image();
    assert_eq!(copied_size(&app), (1200, 800));
    std::fs::remove_dir_all(dir).unwrap();
}

/// 回归条件：复制图片尚未完成时又复制了文字，图片不能覆盖较新的文字。
#[test]
fn later_copies_win_over_a_pending_image() {
    let (mut app, dir) = small_image("copy-stale");
    app.copy_shown_picture();
    assert!(app.clipboard.set_text("新内容".into(), false));
    app.wait_for_copied_image();
    assert_eq!(app.clipboard.copied.as_deref(), Some("新内容"));
    assert_eq!(app.clipboard.copied_image, None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 回归条件：上一张图片尚未写入时又复制了另一张，剪贴板中应是后复制的那一张。
#[test]
fn the_last_copied_picture_wins() {
    let (mut app, dir) = small_image("copy-twice");
    std::fs::write(dir.join("wide.svg"), SVG).unwrap();
    app.copy_image_file(dir.join("image.jpg"));
    app.copy_image_file(dir.join("wide.svg"));
    app.wait_for_copied_image();
    app.wait_for_copied_image();
    assert_eq!(copied_size(&app), (1200, 800));
    std::fs::remove_dir_all(dir).unwrap();
}

/// 在另一个窗口中复制的内容同样取代尚未写入的图片。
#[test]
fn copies_in_another_window_win_over_a_pending_image() {
    let (mut app, dir) = small_image("copy-other-window");
    let mut other = app_with(&dir, false);
    let writes = Arc::new(AtomicU64::new(0));
    app.clipboard.share_writes(Arc::clone(&writes));
    other.clipboard.share_writes(writes);
    app.copy_shown_picture();
    assert!(other.clipboard.set_text("另一个窗口".into(), false));
    app.wait_for_copied_image();
    assert_eq!(app.clipboard.copied_image, None);
    std::fs::remove_dir_all(dir).unwrap();
}
