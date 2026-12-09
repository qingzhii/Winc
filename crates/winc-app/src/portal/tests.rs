//! `portal` 的测试：文件 URI 转换为路径，认出门户没有文件选择接口。

use super::*;

#[test]
fn file_uris_become_paths() {
    assert_eq!(
        file_path("file:///home/me/a%20b/%E4%B8%AD.rs"),
        Some(PathBuf::from("/home/me/a b/中.rs"))
    );
    assert_eq!(
        file_path("file://localhost/tmp/x"),
        Some(PathBuf::from("/tmp/x"))
    );
    assert_eq!(file_path("https://example.com/x"), None);
    assert_eq!(file_path("file:///bad%2"), None);
}

/// 门户在运行而没有文件选择接口：读取版本时的回答算作没有门户，改用内置的面板。
#[test]
fn a_portal_without_the_file_chooser_counts_as_missing() {
    let reply = "No such interface 'org.freedesktop.portal.FileChooser'";
    let error = zbus::fdo::Error::InvalidArgs(reply.into());
    assert!(missing(&zbus::Error::from(error)));
    assert!(!missing(&zbus::Error::Failure("x".into())));
}
