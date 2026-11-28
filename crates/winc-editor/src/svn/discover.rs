//! 查找工作副本：目录所在的工作副本、目录下面的工作副本。
//!
//! 只查文件系统（各目录的 `.svn`），不运行 `svn`。Subversion 1.7 起每个工作副本只有根目录一个
//! `.svn` 目录，因此向上找到的第一个 `.svn` 就是根；`svn:external` 的工作副本各自带一个
//! `.svn`，嵌套扫描也能找到。
//!
//! 与 git 的仓库发现（`git::discover`）结构相同，标记换成 `.svn`。

use std::path::{Path, PathBuf};

use crate::tools::shell::process::Cancel;

/// `scan_repositories` 最多查看的目录项数（个）：在后台运行，比 `SCAN_ENTRIES` 宽松，又不至于
/// 在放着海量文件的目录里长时间读磁盘。
const SCAN_DEEP_ENTRIES: usize = 65_536;
/// `scan_repositories` 不进入的目录：依赖和构建产物，里面不会有用户自己的工作副本，文件却很多。
const SCAN_SKIPPED: [&str; 4] = ["node_modules", "target", "vendor", "__pycache__"];
/// `find_repositories` 最多查看的目录项数（个，取自调参）：放着大量文件的目录不拖慢打开。
const SCAN_ENTRIES: usize = 4096;

/// 从 `dir` 往上找工作副本的根目录：第一个含有 `.svn` 目录的祖先。
///
/// 只查文件系统，不运行 `svn`。
pub fn find_root(dir: &Path) -> Option<PathBuf> {
    let ancestors: Vec<&Path> = dir.ancestors().collect();
    // 各级的 `.svn` 一次查完。
    let markers: Vec<PathBuf> = ancestors.iter().map(|d| d.join(".svn")).collect();
    let found = winc_backend::fs::metadata_many(&markers);
    (ancestors.into_iter().zip(found))
        .find(|(_, metadata)| {
            metadata.as_ref().is_ok_and(|metadata| metadata.is_dir())
        })
        .map(|(dir, _)| dir.to_path_buf())
}

/// 返回打开目录 `dir` 时可用的工作副本：`dir` 所在的工作副本（如果有，排在最前面），之后是第一层
/// 子目录里的工作副本，按名字排序。
///
/// 只查文件系统，不运行 `svn`。目录项很多时只看前一部分（`SCAN_ENTRIES`）。
pub fn find_repositories(dir: &Path) -> Vec<PathBuf> {
    let candidates: Vec<PathBuf> = winc_backend::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .take(SCAN_ENTRIES)
        .filter(|entry| entry.kind.is_dir() || entry.kind.is_symlink())
        .map(|entry| entry.path())
        .collect();
    let markers: Vec<PathBuf> = candidates.iter().map(|path| path.join(".svn")).collect();
    let found = winc_backend::fs::metadata_many(&markers);
    let mut children: Vec<PathBuf> = (candidates.into_iter().zip(found))
        .filter(|(_, metadata)| metadata.is_ok())
        .map(|(path, _)| path)
        .collect();
    children.sort_by_cached_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
    });
    find_root(dir).into_iter().chain(children).collect()
}

/// 在 `dir` 下面最多 `depth` 层里查找工作副本，按路径排序，不含 `dir` 本身。
///
/// 按层往下找，较浅的目录优先用完额度（`SCAN_DEEP_ENTRIES`）。找到工作副本后继续查找其中的
/// 目录，`svn:external` 的工作副本同样找到；跳过隐藏目录（含 `.svn`）、依赖和构建产物目录
/// （`SCAN_SKIPPED`），不跟随符号链接。取消时返回已找到的部分。
pub fn scan_repositories(dir: &Path, depth: usize, cancel: &Cancel) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut level = vec![dir.to_path_buf()];
    let mut budget = SCAN_DEEP_ENTRIES;
    for _ in 0..depth {
        let mut next = Vec::new();
        for parent in &level {
            if cancel.is_cancelled() || budget == 0 {
                found.sort();
                return found;
            }
            let Ok(entries) = winc_backend::fs::read_dir(parent) else {
                continue;
            };
            let mut candidates = Vec::new();
            for entry in entries.flatten().take(budget) {
                budget -= 1;
                let name = entry.name.to_string_lossy();
                let skipped = name.starts_with('.') || SCAN_SKIPPED.contains(&name.as_ref());
                if !skipped && entry.kind.is_dir() {
                    candidates.push(entry.path());
                }
            }
            // 这一个目录下各项的 `.svn` 一次查完。
            let markers: Vec<PathBuf> = candidates.iter().map(|path| path.join(".svn")).collect();
            let copies = winc_backend::fs::metadata_many(&markers);
            for (path, copy) in candidates.into_iter().zip(copies) {
                if copy.is_ok() {
                    found.push(path.clone());
                }
                next.push(path);
            }
        }
        level = next;
    }
    found.sort();
    found
}
