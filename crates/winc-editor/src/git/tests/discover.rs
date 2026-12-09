//! 查找仓库的测试：按层数查找目录中的仓库，读状态时发现嵌套的仓库。

use super::*;

#[test]
fn scanning_finds_nested_repositories_within_the_depth() {
    let dir = crate::test_util::scratch("git-scan");
    let mark = |path: &str| {
        let dot = dir.join(path).join(".git");
        std::fs::create_dir_all(&dot).unwrap();
        std::fs::write(dot.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    };
    mark("a");
    mark("group/b");
    mark("group/deep/c");
    // 找到仓库后继续查找其中的目录，嵌套的仓库同样找到；依赖目录、隐藏目录都跳过。
    mark("a/inner");
    mark("node_modules/pkg");
    mark(".cache/d");

    let names = |depth| -> Vec<PathBuf> {
        scan_repositories(&dir, depth, &Cancel::default())
            .into_iter()
            .map(|path| path.strip_prefix(&dir).unwrap().to_path_buf())
            .collect()
    };
    assert_eq!(names(1), [PathBuf::from("a")]);
    assert_eq!(
        names(2),
        [
            PathBuf::from("a"),
            PathBuf::from("a/inner"),
            PathBuf::from("group/b"),
        ]
    );
    assert_eq!(
        names(3),
        [
            PathBuf::from("a"),
            PathBuf::from("a/inner"),
            PathBuf::from("group/b"),
            PathBuf::from("group/deep/c"),
        ]
    );

    let cancelled = Cancel::default();
    cancelled.cancel();
    assert!(scan_repositories(&dir, 3, &cancelled).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 仓库里嵌套的另一个仓库（未被跟踪）不列为未跟踪的目录，记在 `nested` 中；普通的未跟踪目录照常
/// 列出。
#[test]
fn nested_repositories_are_not_untracked_files() {
    let Some(git) = real_git() else {
        return;
    };
    let dir = crate::test_util::scratch("git-nested-status");
    let sh = |dir: &Path, args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::create_dir_all(dir.join("libs/b")).unwrap();
    std::fs::create_dir_all(dir.join("notes")).unwrap();
    std::fs::write(dir.join("a.rs"), "a\n").unwrap();
    init_repo(&dir);
    sh(&dir, &["add", "a.rs"]);
    sh(&dir, &["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("libs/b/b.rs"), "b\n").unwrap();
    init_repo(&dir.join("libs/b"));
    std::fs::write(dir.join("notes/n.md"), "n\n").unwrap();

    let root = winc_config::files::canonicalize(&dir).unwrap();
    let status = git.status(&root, &Cancel::default()).unwrap();
    let paths: Vec<_> = status.entries.iter().map(|e| e.path.clone()).collect();
    assert_eq!(paths, [root.join("notes/n.md")]);
    assert_eq!(status.nested, [root.join("libs/b")]);
    let _ = remove_repo(&dir);
}

/// 只有 `info/exclude` 的残缺 `.git` 目录不算仓库，往上找到外层的仓库。
#[test]
fn incomplete_git_dir_without_head_is_not_a_repository() {
    let dir = crate::test_util::scratch("git-incomplete-dir");
    let parent_dot = dir.join(".git");
    std::fs::create_dir_all(&parent_dot).unwrap();
    std::fs::write(parent_dot.join("HEAD"), "ref: refs/heads/main\n").unwrap();

    let incomplete = dir.join("incomplete");
    std::fs::create_dir_all(incomplete.join(".git/info")).unwrap();
    std::fs::write(incomplete.join(".git/info/exclude"), "*.log\n").unwrap();

    let child = incomplete.join("sub");
    std::fs::create_dir_all(&child).unwrap();

    assert!(!is_repository(&incomplete));
    assert_eq!(are_repositories(&[&dir, &incomplete]), vec![true, false]);
    assert_eq!(find_root(&incomplete), Some(dir.clone()));
    assert_eq!(find_root(&child), Some(dir.clone()));
    assert_eq!(find_repositories(&dir), vec![dir.clone()]);
    assert!(scan_repositories(&dir, 2, &Cancel::default()).is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// 工作树和子模块的 `.git` 是文件，不读其内容即算仓库；与目录混在一起时结果逐项对应。
#[test]
fn a_git_file_marks_a_repository() {
    let dir = crate::test_util::scratch("git-file-marker");
    let linked = dir.join("linked");
    let plain = dir.join("plain");
    std::fs::create_dir_all(&linked).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(
        linked.join(".git"),
        "gitdir: ../main/.git/worktrees/linked\n",
    )
    .unwrap();

    assert!(is_repository(&linked));
    assert!(!is_repository(&plain));
    assert_eq!(are_repositories(&[&plain, &linked]), vec![false, true]);
    assert_eq!(find_root(&linked.join("src")), Some(linked.clone()));

    let _ = std::fs::remove_dir_all(&dir);
}
