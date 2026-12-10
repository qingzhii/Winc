//! 解析 `svn` 的 XML 输出：`status`、`info`、`log`、`annotate`。
//!
//! XML 由 `svn` 自己生成，体量有界（`status` 不带 `-v` 时只含有变化的条目）；解析失败返回空
//! 结果或笼统的错误说明，不让个别字段的格式差异拖垮状态刷新。修订版本号在条目里写成不带
//! `r` 前缀的十进制字符串，显示时由界面层加 `r`。日期一律是 UTC，换算见 [`time`]。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use winc_i18n::t;

use super::{LogPage, STATUS_LIMIT, SvnStatus, time};
use crate::git::{Blame, BlameCommit, Change, Commit, CommitFile, Entry};

/// 批量补齐追溯说明的修订版本数（个，取自调参）：一批一次往返，50 个一批。
pub(super) const BLAME_DATE_BATCH: usize = 50;

/// `svn --version --quiet` 的输出（如 `1.14.2`）解析成（主版本，次版本）；读不出时为 `None`。
pub(super) fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split(|c: char| !c.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// 解析 `svn status --xml` 的输出，路径按 `root` 换成绝对路径。
///
/// 输出只含有变化的条目（不带 `-v`），`ignored` 条目来自 `--no-ignore`。未跟踪的目录在这里
/// 当作文件，由 [`super::Svn::status`] 查文件系统后记 [`Entry::is_dir`]。
pub(super) fn status(xml: &[u8], root: &Path) -> Result<SvnStatus, String> {
    let text = std::str::from_utf8(xml).map_err(|_| t!("svn-status-unreadable").to_owned())?;
    let doc =
        roxmltree::Document::parse(text).map_err(|_| t!("svn-status-unreadable").to_owned())?;
    let mut status = SvnStatus::default();
    for entry in doc.descendants().filter(|n| n.has_tag_name("entry")) {
        let Some(path) = entry.attribute("path") else {
            continue;
        };
        let path = root.join(relative(path));
        let Some(mark) = entry
            .children()
            .find(|n| n.has_tag_name("wc-status"))
            .and_then(|n| n.attribute("item"))
        else {
            continue;
        };
        let props_modified = entry
            .children()
            .find(|n| n.has_tag_name("wc-status"))
            .and_then(|n| n.attribute("props"))
            .is_some_and(|props| props == "modified");
        match mark {
            "ignored" => status.ignored.push(path),
            "external" => status.externals.push(path),
            _ => {
                // 冲突的痕迹文件（`.mine`、`.r<修订版本>`）：跟着冲突文件一起出现，不是用户
                // 自己的文件，不列进变更。
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let leftover = name.ends_with(".mine")
                    || name.rsplit_once(".r").is_some_and(|(_, suffix)| {
                        !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
                    });
                if leftover {
                    continue;
                }
                let Some(change) = change_of(mark, props_modified) else {
                    continue;
                };
                status.entries.push(Entry {
                    path,
                    from: None,
                    staged: None,
                    unstaged: Some(change),
                    is_dir: false,
                });
                if status.entries.len() >= STATUS_LIMIT {
                    status.truncated = true;
                    break;
                }
            }
        }
    }
    Ok(status)
}

/// `svn status` 的条目种类换成共用的变化类型；`normal`（无变化）只在属性有修改时算修改。
///
/// `incomplete`（整棵树不完整，需要更新）和 `none` 不算变化，跳过。
fn change_of(item: &str, props_modified: bool) -> Option<Change> {
    match item {
        "modified" => Some(Change::Modified),
        "added" => Some(Change::Added),
        "deleted" => Some(Change::Deleted),
        "replaced" => Some(Change::Replaced),
        "conflicted" | "obstructed" => Some(Change::Conflicted),
        "unversioned" => Some(Change::Untracked),
        "missing" => Some(Change::Missing),
        "normal" => props_modified.then_some(Change::Modified),
        _ => None,
    }
}

/// 解析 `svn info --xml` 的输出：（修订版本号，工作副本的仓库地址，仓库根地址）。
pub(super) fn info(xml: &[u8]) -> Option<(String, String, String)> {
    let text = std::str::from_utf8(xml).ok()?;
    let doc = roxmltree::Document::parse(text).ok()?;
    let entry = doc.descendants().find(|n| n.has_tag_name("entry"))?;
    let revision = entry
        .children()
        .find(|n| n.has_tag_name("commit"))?
        .attribute("revision")?
        .to_owned();
    let url = text_of(&entry, "url")?;
    let repository = entry
        .children()
        .find(|n| n.has_tag_name("repository"))
        .and_then(|n| text_of(&n, "root"))?;
    Some((revision, url, repository))
}

/// 解析一页 `svn log --xml` 的输出。
///
/// `max` 是请求的条数：返回满页时按还有下一页处理（下一页从最后一个条目的前一个修订版本
/// 继续），不满时历史已经列完。提交号（[`Commit::oid`]）是修订版本号的十进制写法，父提交
/// 为空——svn 的历史是线性的，提交图据此画出单车道。
pub(super) fn log(xml: &[u8], max: usize) -> Result<LogPage, String> {
    let text = std::str::from_utf8(xml).map_err(|_| t!("svn-status-unreadable").to_owned())?;
    let doc =
        roxmltree::Document::parse(text).map_err(|_| t!("svn-status-unreadable").to_owned())?;
    let offset = time::utc_offset();
    let mut commits = Vec::new();
    for entry in doc.descendants().filter(|n| n.has_tag_name("logentry")) {
        let Some(revision) = entry.attribute("revision") else {
            continue;
        };
        let time = entry
            .children()
            .find(|n| n.has_tag_name("date"))
            .and_then(|n| n.text())
            .and_then(time::parse_svn_date)
            .unwrap_or(0);
        commits.push(Commit {
            oid: revision.to_owned(),
            parents: Vec::new(),
            author: entry
                .children()
                .find(|n| n.has_tag_name("author"))
                .and_then(|n| n.text())
                .unwrap_or_default()
                .to_owned(),
            email: String::new(),
            time,
            local: time::local_text(time, offset),
            refs: Vec::new(),
            subject: entry
                .children()
                .find(|n| n.has_tag_name("msg"))
                .and_then(|n| n.text())
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned(),
        });
    }
    let next_from = (commits.len() >= max)
        .then(|| commits.last())
        .flatten()
        .and_then(|commit| commit.oid.parse::<u64>().ok())
        .filter(|&last| last > 1)
        .map(|last| (last - 1).to_string());
    Ok(LogPage { commits, next_from })
}

/// 解析单个提交的文件列表（`svn log --xml --verbose -r <revision>`）。
///
/// 条目的路径是仓库内的绝对路径（如 `/trunk/src/main.rs`），按仓库根地址和工作副本地址剥出
/// 工作副本内的部分，再按 `root` 换成绝对路径。两处地址剥不出前缀时（仓库根地址缺失，或与
/// 工作副本地址的大小写、端口写法对不上），文件保留仓库内的完整路径：列表仍能显示改了哪些
/// 文件（与其他目录、打不开的文件一并照实列出），只是不再换算成工作副本内的路径。
pub(super) fn log_files(xml: &[u8], root: &Path, url: &str, repository: &str) -> Vec<CommitFile> {
    let Ok(text) = std::str::from_utf8(xml) else {
        return Vec::new();
    };
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return Vec::new();
    };
    // 工作副本的地址在仓库内的部分（如 `/trunk`）：条目路径剥掉它就是工作副本内的路径。
    // 比较大小写不敏感、忽略结尾的斜杠：地址里主机名的写法大小写两处可能不同。
    let prefix = {
        let repository = repository.trim_end_matches('/');
        let url = url.trim_end_matches('/');
        (!repository.is_empty()
            && url.len() >= repository.len()
            && url
                .chars()
                .zip(repository.chars())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b)))
        .then_some(&url[repository.len()..])
    };
    doc.descendants()
        .filter(|n| n.has_tag_name("path"))
        .filter_map(|path| {
            let text = path.text()?;
            let change = match path.attribute("action")? {
                "M" => Change::Modified,
                "A" => Change::Added,
                "D" => Change::Deleted,
                "R" => Change::Replaced,
                _ => return None,
            };
            // 前缀剥得出时按它换算（其他目录的改动跳过）；整个前缀都剥不出（地址缺失或对
            // 不上）时保留完整路径，列表仍能显示改了哪些文件。
            let name = match prefix {
                Some(prefix) => text.strip_prefix(prefix)?.trim_start_matches('/').to_owned(),
                None => text.trim_start_matches('/').to_owned(),
            };
            (!name.is_empty()).then(|| CommitFile {
                path: root.join(relative(&name)),
                from: None,
                change,
                lines: None,
            })
        })
        .collect()
}

/// 解析补日期用的 `svn log --xml -r rN,rM,…`：修订版本号 →（Unix 秒，说明第一行）。
pub(super) fn log_dates(xml: &[u8]) -> HashMap<String, (i64, String)> {
    let Ok(text) = std::str::from_utf8(xml) else {
        return HashMap::new();
    };
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return HashMap::new();
    };
    doc.descendants()
        .filter(|n| n.has_tag_name("logentry"))
        .filter_map(|entry| {
            let revision = entry.attribute("revision")?.to_owned();
            let time = entry
                .children()
                .find(|n| n.has_tag_name("date"))
                .and_then(|n| n.text())
                .and_then(time::parse_svn_date)
                .unwrap_or(0);
            let subject = entry
                .children()
                .find(|n| n.has_tag_name("msg"))
                .and_then(|n| n.text())
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            Some((revision, (time, subject)))
        })
        .collect()
}

/// 解析单个提交的完整说明（`svn log --xml -r <revision>` 的 `msg`）。
pub(super) fn message(xml: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(xml).ok()?;
    let doc = roxmltree::Document::parse(text).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name("msg"))
        .and_then(|n| n.text())
        .map(str::to_owned)
}

/// 正在读的 `Index:` 一节：路径、增删行数、是否二进制、是否在属性一节。
struct Section {
    path: PathBuf,
    added: usize,
    removed: usize,
    binary: bool,
    property: bool,
}

/// 解析 `svn diff -c <revision> --internal-diff` 的输出：改动的各文件及其增删行数，按输出的
/// 顺序；路径相对 diff 的目标（工作副本根），按 `root` 换成绝对路径；二进制文件为 `None`。
///
/// 输出按 `Index: <路径>` 分节。一节里 `@@` 块内的 `+`/`-` 行是增删（块外只有 `---`/`+++`
/// 这样的文件头，内容行都带一个前缀字符，不会被认成新的一节）；`Property changes on:` 一节
/// 是属性变化（块头是 `##`），不计内容行；写着 `Cannot display: file marked as a binary
/// type.` 的一节是二进制。没有块的文本文件（加进来的空文件、只改属性的文件）按 0 增 0 删算。
pub(super) fn diffstat(output: &[u8], root: &Path) -> Vec<(PathBuf, Option<(usize, usize)>)> {
    let text = String::from_utf8_lossy(output);
    let mut stats = Vec::new();
    let mut section: Option<Section> = None;
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("Index: ") {
            if let Some(section) = section.take() {
                let lines = (!section.binary).then_some((section.added, section.removed));
                stats.push((section.path, lines));
            }
            in_hunk = false;
            section = Some(Section {
                path: root.join(relative(path)),
                added: 0,
                removed: 0,
                binary: false,
                property: false,
            });
            continue;
        }
        let Some(section) = section.as_mut() else {
            continue;
        };
        if line.starts_with("Cannot display") {
            section.binary = true;
        } else if line.starts_with("Property changes on:") {
            section.property = true;
        } else if !section.property && line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && !section.property {
            if line.starts_with('+') && !line.starts_with("+++") {
                section.added += 1;
            } else if line.starts_with('-') && !line.starts_with("---") {
                section.removed += 1;
            }
        }
    }
    if let Some(section) = section.take() {
        let lines = (!section.binary).then_some((section.added, section.removed));
        stats.push((section.path, lines));
    }
    stats
}

/// 解析 `svn annotate --xml` 的输出。
///
/// 输出里每行有修订版本号、作者和日期；说明没有，由 [`super::Svn::blame`] 批量补齐。
/// 修订版本 0（工作副本里改过、尚未提交的行）记作未提交。
pub(super) fn blame(xml: &[u8]) -> Blame {
    let mut blame = Blame::default();
    let Ok(text) = std::str::from_utf8(xml) else {
        return blame;
    };
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return blame;
    };
    let offset = time::utc_offset();
    /// 「未提交」的哨兵：正常的提交编号从 0 起，用它暂记未提交的行，最后换成真实的编号。
    const UNCOMMITTED: u32 = u32::MAX;
    let mut commits: Vec<BlameCommit> = Vec::new();
    let mut has_uncommitted = false;
    for entry in doc.descendants().filter(|n| n.has_tag_name("entry")) {
        let Some(line) = entry
            .attribute("line-number")
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|&line| line >= 1)
        else {
            continue;
        };
        let revision = entry
            .children()
            .find(|n| n.has_tag_name("commit"))
            .and_then(|commit| commit.attribute("revision"))
            .unwrap_or("0");
        let index = if revision == "0" {
            has_uncommitted = true;
            UNCOMMITTED
        } else {
            match commits.iter().position(|commit| commit.oid == revision) {
                Some(index) => index as u32,
                None => {
                    let author = entry
                        .children()
                        .find(|n| n.has_tag_name("commit"))
                        .and_then(|commit| commit.children().find(|n| n.has_tag_name("author")))
                        .and_then(|n| n.text())
                        .unwrap_or_default()
                        .to_owned();
                    let time = entry
                        .children()
                        .find(|n| n.has_tag_name("commit"))
                        .and_then(|commit| commit.children().find(|n| n.has_tag_name("date")))
                        .and_then(|n| n.text())
                        .and_then(time::parse_svn_date)
                        .unwrap_or(0);
                    commits.push(BlameCommit {
                        oid: revision.to_owned(),
                        author,
                        time,
                        offset,
                        ..BlameCommit::default()
                    });
                    (commits.len() - 1) as u32
                }
            }
        };
        // 行号比条目多时（格式异常），中间的行按未提交算，不让后面的行错位。
        while blame.lines.len() + 1 < line {
            blame.lines.push(UNCOMMITTED);
            has_uncommitted = true;
        }
        blame.lines.push(index);
    }
    if has_uncommitted {
        // 未提交的提交排在提交列表的末尾，各行里的哨兵换成它的编号。
        let uncommitted = commits.len() as u32;
        commits.push(BlameCommit {
            uncommitted: true,
            ..BlameCommit::default()
        });
        for line in &mut blame.lines {
            if *line == UNCOMMITTED {
                *line = uncommitted;
            }
        }
    }
    blame.commits = commits;
    blame
}

/// `svn update` 的输出里更新到的修订版本号（`Updated to revision 123.`、`At revision 123.`）。
pub(super) fn updated_revision(output: &[u8]) -> Option<String> {
    text_revision(output, &["Updated to revision ", "At revision "])
}

/// `svn commit` 的输出里提交后的修订版本号（`Committed revision 124.`）。
pub(super) fn committed_revision(output: &[u8]) -> Option<String> {
    text_revision(output, &["Committed revision "])
}

/// 在命令输出里找 `markers` 中任一标记后的修订版本号；输出可能有多个条目，取最后一个。
fn text_revision(output: &[u8], markers: &[&str]) -> Option<String> {
    let text = String::from_utf8_lossy(output);
    let rest = markers
        .iter()
        .filter_map(|marker| text.rsplit_once(marker))
        .map(|(_, rest)| rest)
        .next()?;
    let digits = rest
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or_default();
    (!digits.is_empty()).then(|| digits.to_owned())
}

/// XML 里的路径写法（`/` 分隔）换成平台的路径。
fn relative(text: &str) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(text.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(text)
    }
}

/// 取 `node` 的第一个名为 `tag` 的子元素的文字。
fn text_of(node: &roxmltree::Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|child| child.has_tag_name(tag))
        .and_then(|child| child.text())
        .map(str::to_owned)
}
