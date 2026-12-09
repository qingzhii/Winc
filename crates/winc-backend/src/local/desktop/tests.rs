//! 桌面目录判断的测试：路径的比较方式。

use super::*;

#[test]
fn same_dir_ignores_case_and_trailing_separators() {
    assert!(same_dir(
        Path::new("/Users/Ann/Desktop"),
        Path::new("/users/ann/desktop/")
    ));
    assert!(same_dir(
        Path::new("/Users/Ann/./Desktop"),
        Path::new("/Users/Ann/Desktop")
    ));
}

#[test]
fn same_dir_rejects_other_directories() {
    let desktop = Path::new("/Users/Ann/Desktop");
    assert!(!same_dir(desktop, Path::new("/Users/Ann/Desktop/notes")));
    assert!(!same_dir(desktop, Path::new("/Users/Ann")));
    assert!(!same_dir(desktop, Path::new("/Users/Ann/Desktop2")));
}

#[test]
fn only_windows_has_desktop_directories() {
    if cfg!(not(windows)) {
        assert!(!is_desktop(Path::new("/Users/Ann/Desktop")));
    }
}
