//! 预览链接右键菜单的测试：复制显示文字和地址，以及控件和空白处的命中。

use super::*;

fn preview_source(dir: &Path, source: &str) -> App {
    let path = dir.join("links.md");
    std::fs::write(&path, source).unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Split);
    settle(&mut app);
    app
}

fn centre(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

fn link_position(app: &App, url: &str) -> (f32, f32) {
    centre(
        app.hits
            .markdown_links
            .iter()
            .find(|(_, target, _)| target == url)
            .unwrap()
            .0,
    )
}

fn copy_at(app: &mut App, at: (f32, f32), command: MenuCommand, expected: &str) {
    right_click(app, at);
    assert!(menu_commands(app).contains(&(command, true)));
    app.run_menu_command(command);
    assert_eq!(app.clipboard.copied.as_deref(), Some(expected));
}

#[test]
fn preview_link_menu_copies_the_label_and_relative_url_in_both_modes() {
    use crate::app::input::context_menu::MenuEntry;
    use MenuCommand::{CopyLinkText, CopyLinkUrl};

    let url = "../docs/./guide%20page.md#setup";
    let source = format!("[Read **the** `guide`]({url}) and [other label]({url})\n");
    let dir = sample_folder("md-link-copy");
    let mut app = preview_source(&dir, &source);
    for mode in [PreviewMode::Split, PreviewMode::Preview] {
        app.set_preview_mode(mode);
        settle(&mut app);
        let first = link_position(&app, url);
        let last = centre(
            app.hits
                .markdown_links
                .iter()
                .rfind(|(_, target, _)| target == url)
                .unwrap()
                .0,
        );
        right_click(&mut app, first);
        let entries = &app.overlays.context_menu.as_ref().unwrap().entries;
        assert_eq!(
            entries[..3],
            [
                MenuEntry::Item(CopyLinkText, true),
                MenuEntry::Item(CopyLinkUrl, true),
                MenuEntry::Separator,
            ]
        );
        app.run_menu_command(CopyLinkText);
        assert_eq!(app.clipboard.copied.as_deref(), Some("Read the guide"));
        copy_at(&mut app, first, CopyLinkUrl, url);
        copy_at(&mut app, last, CopyLinkText, "other label");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_link_menu_handles_images_autolinks_and_fragments() {
    use MenuCommand::{CopyLinkText, CopyLinkUrl};

    let url = "https://example.com";
    let source = format!(
        "[![Badge](badge.svg)](badge.html)\n\n<{url}>\n\n[Heading](#heading)[^note]\n\n\
         ## Heading\n\n[^note]: A footnote.\n"
    );
    let dir = sample_folder("md-link-kinds");
    std::fs::write(dir.join("badge.svg"), LOGO).unwrap();
    let mut app = preview_source(&dir, &source);
    app.set_preview_mode(PreviewMode::Preview);
    settle(&mut app);
    let image = centre(app.hits.markdown_pictures[0].0);
    copy_at(&mut app, image, CopyLinkText, "Badge");
    copy_at(&mut app, image, CopyLinkUrl, "badge.html");
    let auto = link_position(&app, url);
    copy_at(&mut app, auto, CopyLinkText, url);
    copy_at(&mut app, auto, CopyLinkUrl, url);
    let fragment = link_position(&app, "#heading");
    copy_at(&mut app, fragment, CopyLinkUrl, "#heading");
    let footnote = link_position(&app, "#fn-1");
    right_click(&mut app, footnote);
    assert!(!menu_commands(&app).iter().any(|(c, _)| *c == CopyLinkUrl));
    app.run_menu_command(CopyLinkText);
    assert_eq!(app.clipboard.copied.as_deref(), Some("[1]"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_link_menu_copies_links_in_docx_and_epub_reading_views() {
    use MenuCommand::{CopyLinkText, CopyLinkUrl};

    let dir = sample_folder("md-link-reading");
    let url = "https://example.com/guide";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let document = format!(
        "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
         xmlns:r=\"{rel}\"><w:body><w:p><w:hyperlink r:id=\"guide\">\
         <w:r><w:t>Guide</w:t></w:r></w:hyperlink></w:p></w:body></w:document>"
    );
    let rels = format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"guide\" Type=\"{rel}/hyperlink\" Target=\"{url}\" TargetMode=\"External\"/>\
         </Relationships>"
    );
    let docx = stored_zip(&[
        ("word/document.xml", document.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
    ]);
    let container =
        br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#;
    let package = br#"<package>
        <manifest><item id="page" href="page.xhtml" media-type="application/xhtml+xml"/></manifest>
        <spine><itemref idref="page"/></spine></package>"#;
    let page = format!(
        "<html><body><p><a href=\"{url}\">Guide</a> <a href=\"#chapter\">Chapter</a></p>\
         <h1 id=\"chapter\">Chapter</h1></body></html>"
    );
    let epub = stored_zip(&[
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", container),
        ("book.opf", package),
        ("page.xhtml", page.as_bytes()),
    ]);
    for (name, bytes) in [("guide.docx", docx), ("guide.epub", epub)] {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let mut app = app_with(&path, false);
        settle(&mut app);
        assert!(app.editor.active().unwrap().readonly);
        let at = link_position(&app, url);
        copy_at(&mut app, at, CopyLinkText, "Guide");
        copy_at(&mut app, at, CopyLinkUrl, url);
        if name == "guide.epub" {
            let (rect, ..) = app
                .hits
                .markdown_links
                .iter()
                .find(|(_, target, _)| target.starts_with('#'))
                .unwrap();
            let chapter = centre(*rect);
            right_click(&mut app, chapter);
            assert!(!menu_commands(&app).iter().any(|(c, _)| *c == CopyLinkUrl));
            app.run_menu_command(CopyLinkText);
            assert_eq!(app.clipboard.copied.as_deref(), Some("Chapter"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
