//! `query` 的测试：直接给出的文件按「包含」「排除」过滤。

use std::path::Path;

use super::*;

/// 直接给出的文件与遍历出的文件同样过滤：「包含」只留下匹配的文件，「排除」的目录之下的文件
/// 一并排除，两者都为空时都留下。
#[test]
fn given_files_follow_include_and_exclude() {
    let root = Path::new("/code/project");
    let file = |path: &str| root.join(path);
    let admits = |include, exclude, path: &str| {
        Filter::new(root, include, exclude)
            .unwrap()
            .admits(&file(path))
    };
    assert!(admits("", "", "src/main.rs"));
    assert!(admits("*.rs", "", "src/main.rs"));
    assert!(!admits("*.rs", "", "README.md"));
    assert!(admits("src", "", "src/deep/lib.rs"));
    assert!(!admits("", "target", "target/debug/build.rs"));
    assert!(!admits("", "*.min.js", "web/app.min.js"));
    assert!(admits("", "target", "src/target.rs"));
    assert!(!admits("*.rs", "src", "src/main.rs"));
}
