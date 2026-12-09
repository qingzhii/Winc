use super::*;

#[test]
fn terminal_sidebar_toggle_keeps_terminal_focus() {
    let dir = sample_folder("terminal-sidebar-toggle");
    let mut app = blank_app(false);
    app.editor.workspace = Some(winc_editor::Workspace::open(&dir).unwrap());
    show_terminal(&mut app, "$ ");
    app.set_sidebar(true);
    for view in [SidebarView::Files, SidebarView::Search, SidebarView::Commit] {
        app.set_sidebar_view(view);
        assert!(app.sidebar_open());
        let focus = app.focus;
        app.toggle_sidebar();
        assert!(!app.sidebar_open());
        assert_eq!(app.focus, focus);
        app.toggle_sidebar();
        assert!(app.sidebar_open());
        assert_eq!(app.focus, focus);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
