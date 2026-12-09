use super::*;

#[test]
fn a_wire_path_must_be_absolute_and_free_of_nul() {
    for bad in [&b""[..], b"relative", b"/with\0nul"] {
        assert_eq!(parse(bad).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}

#[cfg(unix)]
#[test]
fn unix_paths_cross_unchanged() {
    use std::os::unix::ffi::OsStrExt;

    let raw = b"/home/me/caf\xe9";
    let Wire::Path(path) = parse(raw).unwrap() else {
        panic!("Unix hosts have no separate root");
    };
    assert_eq!(path.as_os_str().as_bytes(), raw);
    assert_eq!(wire(&path), raw);
    assert_eq!(wire(Path::new("../up")), b"../up");
}

#[cfg(windows)]
#[test]
fn windows_paths_put_the_drive_first() {
    let path = |text: &str| Wire::Path(PathBuf::from(text));
    assert_eq!(parse(b"/").unwrap(), Wire::Root);
    assert_eq!(parse(b"/c:").unwrap(), path(r"C:\"));
    assert_eq!(parse(b"/C:/Users/me").unwrap(), path(r"C:\Users\me"));
    assert_eq!(
        parse(b"/UNC/server/share/dir").unwrap(),
        path(r"\\server\share\dir")
    );
    assert!(parse(b"/Users/me").is_err());
    assert!(parse(b"/UNC/server").is_err());

    assert_eq!(wire(Path::new(r"C:\")), b"/C:");
    assert_eq!(wire(Path::new(r"d:\Work\winc")), b"/D:/Work/winc");
    assert_eq!(wire(Path::new(r"\\?\C:\Users\me")), b"/C:/Users/me");
    assert_eq!(
        wire(Path::new(r"\\server\share\dir")),
        b"/UNC/server/share/dir"
    );
    assert_eq!(wire(Path::new(r"..\up\file")), b"../up/file");
    assert_eq!(wire(Path::new(r"\a b\c")), b"/a b/c");
}

#[test]
fn windows_text_converts_both_ways_on_any_system() {
    assert_eq!(
        windows_text(b"/c:/Users/me").as_deref(),
        Some("C:/Users/me")
    );
    assert_eq!(windows_text(b"/D:").as_deref(), Some("D:/"));
    assert_eq!(
        windows_text(b"/UNC/server/share/dir").as_deref(),
        Some("//server/share/dir")
    );
    assert_eq!(windows_text(b"/"), None);
    assert_eq!(windows_text(b"/home/me"), None);

    let wire = |text: &str| from_windows_text(text).map(|bytes| String::from_utf8(bytes).unwrap());
    assert_eq!(wire(r"c:\Users\me\").as_deref(), Some("/C:/Users/me"));
    assert_eq!(wire("C:/").as_deref(), Some("/C:"));
    assert_eq!(
        wire(r"\\server\share\dir").as_deref(),
        Some("/UNC/server/share/dir")
    );
    for relative in [
        "src/main.rs",
        r"src\main.rs",
        "C:relative",
        r"\\server",
        "/home/me",
    ] {
        assert_eq!(wire(relative), None, "{relative}");
    }
}
