//! 语言服务器会话管理中独立函数的测试。用到符号链接，只在 Unix 上编译。

use super::*;

/// 主目录是符号链接时同时给出链接写法和真实路径；不是链接时只有一种写法。
#[test]
fn home_spellings_include_the_real_path_of_a_linked_home() {
    let dir = std::env::temp_dir().join(format!("winc-lsp-home-spellings-{}", std::process::id()));
    let real = dir.join("real-home");
    let link = dir.join("home");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let real = winc_config::files::canonicalize(&real).unwrap();
    assert_eq!(home_spellings(Some(link.clone())), [link, real.clone()]);
    assert_eq!(home_spellings(Some(real.clone())), [real]);
    assert!(home_spellings(None).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
