use super::*;
use terminal::ViewRow;

#[test]
fn terminal_prompt_remains_visible_through_window_resize() {
    let mut app = blank_app(false);
    let mut term = show_terminal(&mut app, "\x1b]133;A;redraw=1\x07old> ");
    let before = app.terminal_size();
    let id = app.terminal.tab().unwrap().id;
    let visible_text = |app: &App| {
        let tab = app.terminal.tab().unwrap();
        tab.view()
            .into_iter()
            .filter_map(|row| match row {
                ViewRow::Line(line) => tab.line(line),
                ViewRow::Fold(..) => None,
            })
            .map(|line| line.text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
    };

    app.frame.renderer = Some(offscreen(&app, (SIZE.0 - 200.0, SIZE.1), SCALE));
    app.relayout();
    app.clamp_scroll();
    let size = app.terminal_size();
    assert!(size.cols < before.cols);
    assert_eq!(visible_text(&app), ["old>"]);

    term.resize(size);
    let frame = term.take_frame().unwrap();
    assert_eq!(frame.cols, size.cols);
    app.terminal_message(FromHelper::Frame { tab: id, frame });
    assert_eq!(visible_text(&app), ["old>"]);

    term.feed(b"\r\x1b[Jnew> ");
    let frame = term.take_frame().unwrap();
    app.terminal_message(FromHelper::Frame { tab: id, frame });
    assert_eq!(visible_text(&app), ["new>"]);
}

fn resize_window(app: &mut App, width: f32, height: f32) {
    app.frame.renderer = Some(offscreen(app, (width, height), SCALE));
    app.relayout();
    app.clamp_scroll();
}

#[test]
fn a_resized_terminal_follows_inline_output_above_empty_rows() {
    let mut app = blank_app(false);
    app.terminal.primary.maximized = true;
    let mut term = show_terminal(&mut app, "\x1b[?25lprevious output\r\nworking…\x1b[999B\r");
    let original = app.terminal_size();
    let id = app.terminal.tab().unwrap().id;
    let lh = app.fonts.terminal_line_height;
    let visible = |app: &App| {
        let tab = app.terminal.tab().unwrap();
        let (first, _) = tab.viewport();
        assert!(
            tab.rows_from(first, tab.grid_rows() as u64)
                .iter()
                .any(|row| tab
                    .line(row.line(tab))
                    .is_some_and(|line| line.text == "working…")),
            "视口从第 {first} 行开始，屏幕内容为 {:?}",
            tab.rows.iter().map(|line| &line.text).collect::<Vec<_>>()
        );
        assert_eq!(tab.scroll_position().0, 0.0);
    };
    visible(&app);
    for (width, height) in [
        (SIZE.0, SIZE.1 - 8.0 * lh),
        (SIZE.0, SIZE.1 - 12.0 * lh),
        (SIZE.0, SIZE.1 - 4.0 * lh),
        (SIZE.0 - 200.0, SIZE.1 - 8.0 * lh),
        (SIZE.0, SIZE.1),
    ] {
        let old_rows = app.terminal.tab().unwrap().rows.len();
        resize_window(&mut app, width, height);
        let size = app.terminal_size();
        assert_ne!(usize::from(size.rows), old_rows);
        assert_eq!(app.terminal.tab().unwrap().rows.len(), old_rows);
        visible(&app);

        term.resize(size);
        let frame = term.take_frame().unwrap();
        assert_eq!(frame.rows, size.rows);
        assert_eq!(frame.cols, size.cols);
        app.terminal_message(FromHelper::Frame { tab: id, frame });
        assert_eq!(
            app.terminal.tab().unwrap().rows.len(),
            usize::from(size.rows)
        );
        visible(&app);
    }
    assert_eq!(app.terminal_size(), original);
}

#[test]
fn a_terminal_height_resize_keeps_the_scrolled_line_in_place() {
    let mut app = blank_app(false);
    app.terminal.primary.maximized = true;
    let mut output: String = (0..120).map(|i| format!("line {i}\r\n")).collect();
    output.push_str("\x1b[?25lworking…");
    let mut term = show_terminal(&mut app, &output);
    let tab = app.terminal.tab_mut().unwrap();
    let id = tab.id;
    let anchor = tab.history.1 - 8;
    tab.scroll_to(anchor, 0);
    serve(&mut app, &term);
    let visible = |app: &App| {
        let tab = app.terminal.tab().unwrap();
        assert_eq!(tab.top(), anchor);
        assert_eq!(
            tab.line(tab.top()).unwrap().trimmed(),
            &format!("line {anchor}")
        );
    };
    visible(&app);

    let lh = app.fonts.terminal_line_height;
    for height in [SIZE.1 - 8.0 * lh, SIZE.1] {
        let old_rows = app.terminal.tab().unwrap().rows.len();
        resize_window(&mut app, SIZE.0, height);
        let size = app.terminal_size();
        assert_ne!(usize::from(size.rows), old_rows);
        visible(&app);

        term.resize(size);
        let frame = term.take_frame().unwrap();
        assert!(!frame.full);
        app.terminal_message(FromHelper::Frame { tab: id, frame });
        visible(&app);
    }
}

/// 大小连续变化时（例如拖着窗口边缘）：静止之后的第一次变化立即发，紧接着的变化等大小稳定后
/// 只发最后的尺寸；中途回到已发出的尺寸时不发。
#[test]
fn rapid_size_changes_send_only_the_final_size() {
    let dir = sample_folder("terminal-resize-burst");
    let mut app = app_with(&dir.join("short.rs"), false);
    show_terminal(&mut app, "$ ");
    let log = app.attach_recording_helper(&dir);
    let resized = |app: &App| {
        (app.sent_to_helper(&log).iter())
            .filter_map(|m| match m {
                winc_pty::protocol::ToHelper::Resize { size, .. } => Some(size.cols),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    settle_terminal_size(&mut app);
    let start = app.terminal_size().cols;
    let toggle = |app: &mut App| {
        app.toggle_sidebar();
        app.relayout();
        // 上一个尺寸重排好的一帧已经回来。
        app.terminal.tabs[0].resizing = None;
    };
    toggle(&mut app);
    let wide = app.terminal_size().cols;
    assert_ne!(wide, start);
    assert_eq!(resized(&app), [wide]);
    // 紧接着的几次变化：调试构建中两次之间可能超过 `RESIZE_SETTLE`，先把上一次变化记为刚刚发生。
    for _ in 0..3 {
        let tab = &mut app.terminal.tabs[0];
        tab.settling = tab
            .settling
            .map(|(size, _)| (size, std::time::Instant::now()));
        toggle(&mut app);
    }
    assert_eq!(resized(&app), [wide], "仍在变化时不发");
    settle_terminal_size(&mut app);
    assert_eq!(resized(&app), [wide, start]);
    std::fs::remove_dir_all(&dir).unwrap();
}
