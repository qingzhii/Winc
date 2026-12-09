//! SSH 终端中 `winc` 命令的测试：打开请求按来源终端的主机打开文件和目录。

use std::os::unix::ffi::OsStrExt;

use winc_pty::protocol::{Event, FromHelper};

use super::*;

/// 打开请求按来源终端的主机打开文件、在读取完成后转到指定位置、打开文件树尚未列出的目录。
#[test]
fn opens_from_an_ssh_pane_follow_its_host() {
    let _connections = remote_test();
    let dir = sample_folder("terminal-remote-open");
    let main = dir.join("src/main.rs");
    let bytes = |p: &Path| p.as_os_str().as_bytes().to_vec();
    let source = loopback("ssh-open-source");
    let other = loopback("ssh-open-active");
    let root = winc_backend::virtual_path(&source, &bytes(&dir));
    let file = winc_backend::virtual_path(&source, &bytes(&main));

    // 两台主机上各开一个终端，同一标签中后开的终端成为活动终端，请求来自先开的终端。
    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_shell_integration = Some(false);
    app.config.open_folder_in_new_window = Some(false);
    app.open_folder(&root);
    app.terminal.primary.open = true;
    app.attach_recording_helper(&dir);
    app.new_terminal_tab_in(bytes(&root));
    let source_id = app.terminal.tab().unwrap().id;
    app.terminal.split_into = Some(source_id);
    app.new_terminal_tab_in(bytes(&winc_backend::virtual_path(&other, &bytes(&dir))));
    let active = app.terminal.tab().unwrap();
    assert_ne!(active.id, source_id);
    assert_eq!(active.pane_count(), 2);
    assert_eq!(active.remote_target.as_ref(), Some(&other));

    let open = |path: &Path, directory, line, col| FromHelper::Event {
        tab: source_id,
        event: Event::Open {
            path: bytes(path),
            directory,
            line,
            col,
        },
    };
    let caret = |app: &App| {
        let doc = app.editor.active().unwrap();
        doc.text().pos_to_line_col(doc.selection.head)
    };

    // 文件在来源终端的主机上打开；测试中的读取立即完成，光标随即转到第 2 行第 5 列。
    app.terminal_message(open(&main, false, 2, 5));
    assert_eq!(
        app.editor.active().unwrap().path.as_deref(),
        Some(file.as_path())
    );
    assert_eq!(caret(&app), (1, 4));

    // 文件尚在读取时，转到指定位置推迟到读取完成。
    let pending_path = dir.join("short.rs");
    let pending = winc_backend::virtual_path(&source, &bytes(&pending_path));
    let index = app.editor.open_tab_or_new(&pending);
    let job = app.editor.begin_load(index).unwrap();
    let ticket = app.disk.loads.tickets.issue(job.id());
    app.terminal_message(open(&pending_path, false, 2, 9));
    assert!(app.editor.active().unwrap().is_pending());
    assert_eq!(app.disk.loads.then.len(), 1);
    let id = job.id();
    let loaded = remote::allow_blocking(|| job.run());
    app.disk.loads.results.0.send((id, ticket, loaded)).unwrap();
    app.poll_loads();
    assert_eq!(caret(&app), (1, 8));

    // 文件树尚未列出的目录仍按目录打开为工作区。
    let nested = dir.join("src/hidden/deep");
    std::fs::create_dir_all(&nested).unwrap();
    let folder = winc_backend::virtual_path(&source, &bytes(&nested));
    assert!(!app.is_folder(&folder));
    app.terminal_message(open(&nested, true, 0, 0));
    assert_eq!(app.editor.root(), Some(folder.as_path()));

    drop(app);
    remote::disconnect(&source);
    remote::disconnect(&other);
    let _ = std::fs::remove_dir_all(dir);
}
