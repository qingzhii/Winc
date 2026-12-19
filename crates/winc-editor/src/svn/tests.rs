//! svn 模块的测试：XML 输出的解析（手写的真实输出夹具）、时间的换算、追溯的行号映射、
//! 工作副本的发现。普通测试不运行 `svn`；ignored 集成测试使用隔离的本地仓库。

use std::path::{Path, PathBuf};

use super::discover;
use super::parse;
use super::time;
use super::{Svn, SvnStatus, map_blame_lines};
use crate::git::{Blame, BlameCommit, Change, Commit, CommitFile, Entry};
use crate::test_util::scratch;
use crate::tools::shell::{Shell, process::Cancel};

/// `svn status --xml --no-ignore` 的输出夹具：git 侧常见的各种状态各一条，含中文路径和
/// 冲突的痕迹文件。
const STATUS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<status>
<target path=".">
<entry path="src/main.rs">
<wc-status item="modified" props="none" revision="120">
</wc-status>
</entry>
<entry path="新增 文件.txt">
<wc-status item="unversioned" props="none"/>
</entry>
<entry path="src/new.rs">
<wc-status item="added" props="none"/>
</entry>
<entry path="deleted.rs">
<wc-status item="deleted" props="none" revision="120"/>
</entry>
<entry path="missing.rs">
<wc-status item="missing" props="none" revision="120"/>
</entry>
<entry path="replaced.rs">
<wc-status item="replaced" props="none"/>
</entry>
<entry path="conflict.rs">
<wc-status item="conflicted" props="none"/>
</entry>
<entry path="conflict.rs.mine">
<wc-status item="unversioned" props="none"/>
</entry>
<entry path="conflict.rs.r119">
<wc-status item="unversioned" props="none"/>
</entry>
<entry path="props.rs">
<wc-status item="normal" props="modified" revision="120"/>
</entry>
<entry path="build.log">
<wc-status item="ignored" props="none"/>
</entry>
<entry path="ext">
<wc-status item="external" props="none"/>
</entry>
</target>
</status>
"#;

#[test]
fn diffstat_argv_places_revision_after_change_flag() {
    let svn = Svn {
        program: PathBuf::from("svn"),
    };
    let command = svn.diffstat_command(Path::new("."), "123");
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let diff = args.iter().position(|arg| arg == "diff").unwrap();
    assert_eq!(
        &args[diff..diff + 5],
        ["diff", "-c", "123", "--internal-diff", "--"]
    );
}

#[test]
fn revision_file_mapping_uses_segment_boundaries_and_encoded_urls() {
    let xml = r#"<log><logentry revision="3"><paths>
<path action="M" kind="file">/trunk/a b/百分%.txt</path>
<path action="M" kind="file">/trunk-extra/other.txt</path>
<path action="A" kind="dir">/branches/new</path>
</paths></logentry></log>"#;
    let root = PathBuf::from("/wc");
    let files = super::log::parse_revision_files(
        xml.as_bytes(),
        &root,
        "https://SVN.example.com:443/repo/trunk",
        "https://svn.example.com/repo",
    )
    .unwrap();
    assert_eq!(
        files[0].local_path.as_deref(),
        Some(root.join("a b").join("百分%.txt").as_path())
    );
    assert_eq!(
        files[0].repository_url.as_deref(),
        Some("https://svn.example.com/repo/trunk/a%20b/%E7%99%BE%E5%88%86%25.txt")
    );
    assert_eq!(files[1].local_path, None);
    assert!(files[2].is_dir);
    assert_eq!(
        files[2].repository_url.as_deref(),
        Some("https://svn.example.com/repo/branches/new")
    );
    assert!(super::log::parse_revision_files(b"<bad", &root, "", "").is_err());
}

#[test]
fn repository_content_command_encodes_url_and_keeps_revision_and_peg_separate() {
    let svn = Svn {
        program: PathBuf::from("svn"),
    };
    let command = svn
        .repository_content_command(Path::new("."), "file:///tmp/repo/百分%25%20x", "12", "10")
        .unwrap();
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        &args[args.len() - 4..],
        [
            "-r",
            "12",
            "--",
            "file:///tmp/repo/%E7%99%BE%E5%88%86%25%20x@10"
        ]
    );
}

#[test]
fn status_identifies_text_property_and_tree_conflicts() {
    let xml = r#"<status><target path=".">
<entry path="text"><wc-status item="conflicted" props="none"/></entry>
<entry path="props"><wc-status item="modified" props="conflicted"/></entry>
<entry path="tree"><wc-status item="conflicted" props="none" tree-conflicted="true"/></entry>
</target></status>"#;
    let root = PathBuf::from("/wc");
    let status = parse::status(xml.as_bytes(), &root).unwrap();
    assert_eq!(
        status.text_conflicts,
        [root.join("text"), root.join("tree")]
    );
    assert_eq!(status.property_conflicts, [root.join("props")]);
    assert_eq!(status.tree_conflicts, [root.join("tree")]);
}

/// Requires `svn`; this test creates an isolated repository and never touches a user working copy.
#[test]
#[ignore = "runs svnadmin and svn in a private temporary repository"]
fn file_url_repository_integration() {
    let svnadmin = std::process::Command::new("svnadmin")
        .arg("--version")
        .output()
        .expect("svnadmin is required to run this integration test");
    assert!(
        svnadmin.status.success(),
        "svnadmin is required to run this integration test"
    );
    let svn = Svn::find(&Shell::default(), None).expect("svn executable required");
    let temp = scratch("file-url-repository-integration");
    let repo = temp.join("repo");
    assert!(
        std::process::Command::new("svnadmin")
            .args(["create"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    let checkout = temp.join("工作 副本");
    let repo_url = url::Url::from_file_path(&repo).unwrap().to_string();
    assert!(
        std::process::Command::new(svn.program())
            .args(["checkout", &repo_url])
            .arg(&checkout)
            .status()
            .unwrap()
            .success()
    );
    let other = temp.join("second-working-copy");
    assert!(
        std::process::Command::new(svn.program())
            .args(["checkout", &repo_url])
            .arg(&other)
            .status()
            .unwrap()
            .success()
    );
    std::fs::create_dir(checkout.join("子目录")).unwrap();
    std::fs::create_dir(checkout.join("unchanged")).unwrap();
    std::fs::write(
        checkout.join("子目录").join("百分% 空 格.txt"),
        b"revision content\n",
    )
    .unwrap();
    assert!(
        std::process::Command::new(svn.program())
            .current_dir(&checkout)
            .args(["add", "--", "子目录", "unchanged"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new(svn.program())
            .current_dir(&checkout)
            .args(["commit", "-m", "add file"])
            .status()
            .unwrap()
            .success()
    );
    let status = svn.status(&checkout, &Cancel::default()).unwrap();
    let files = svn
        .revision_files(
            &checkout,
            status.url.as_deref().unwrap(),
            status.repository.as_deref().unwrap(),
            "1",
            &Cancel::default(),
        )
        .unwrap();
    let file = files.iter().find(|file| !file.is_dir).unwrap();
    let file_path = checkout.join("子目录").join("百分% 空 格.txt");
    assert_eq!(file.local_path.as_deref(), Some(file_path.as_path()));
    assert_eq!(
        svn.repository_content(
            &checkout,
            file.repository_url.as_deref().unwrap(),
            "1",
            "1",
            &Cancel::default()
        )
        .unwrap(),
        b"revision content\n"
    );
    let stats = svn.diffstat(&checkout, "1", &Cancel::default()).unwrap();
    assert!(
        stats
            .iter()
            .any(|(path, lines)| { path == &file_path && *lines == Some((1, 0)) }),
        "unexpected diffstat: {stats:?}"
    );

    // Change the file through the public SVN operations, then verify both revisions via the URL path.
    std::fs::write(&file_path, b"updated content\n").unwrap();
    assert_eq!(
        svn.commit(
            &checkout,
            "modify file",
            std::slice::from_ref(&file_path),
            &Cancel::default(),
            None,
        )
        .unwrap()
        .as_deref(),
        Some("2")
    );
    let status = svn.status(&checkout, &Cancel::default()).unwrap();
    let files = svn
        .revision_files(
            &checkout,
            status.url.as_deref().unwrap(),
            status.repository.as_deref().unwrap(),
            "2",
            &Cancel::default(),
        )
        .unwrap();
    let file = files.iter().find(|file| !file.is_dir).unwrap();
    assert_eq!(file.change, Change::Modified);
    let url = file.repository_url.as_deref().unwrap();
    assert_eq!(
        svn.repository_content(&checkout, url, "1", "2", &Cancel::default())
            .unwrap(),
        b"revision content\n"
    );
    assert_eq!(
        svn.repository_content(&checkout, url, "2", "2", &Cancel::default())
            .unwrap(),
        b"updated content\n"
    );
    let stats = svn.diffstat(&checkout, "2", &Cancel::default()).unwrap();
    assert!(
        stats
            .iter()
            .any(|(path, lines)| { path == &file_path && *lines == Some((1, 1)) })
    );

    assert!(svn.update(&other, &Cancel::default(), None).is_ok());
    // 仓库全局版本前进后，未改动目录的节点版本与 last-changed revision 不同。
    let updated = svn.status(&other, &Cancel::default()).unwrap();
    assert_eq!(updated.revision.as_deref(), Some("2"));
    assert_eq!(
        std::fs::read(other.join("子目录").join("百分% 空 格.txt")).unwrap(),
        b"updated content\n"
    );
    let unchanged = other.join("unchanged");
    assert_eq!(
        svn.status(&unchanged, &Cancel::default())
            .unwrap()
            .revision
            .as_deref(),
        Some("2")
    );
    let info = std::process::Command::new(svn.program())
        .current_dir(&unchanged)
        .args(["info", "--xml"])
        .output()
        .unwrap();
    assert!(info.status.success());
    let info = String::from_utf8(info.stdout).unwrap();
    let info = roxmltree::Document::parse(&info).unwrap();
    let entry = info
        .descendants()
        .find(|node| node.has_tag_name("entry"))
        .unwrap();
    let changed = entry
        .children()
        .find(|node| node.has_tag_name("commit"))
        .unwrap();
    assert_eq!(entry.attribute("revision"), Some("2"));
    assert_eq!(changed.attribute("revision"), Some("1"));

    assert!(
        svn.delete(
            &checkout,
            std::slice::from_ref(&file_path),
            &Cancel::default()
        )
        .is_ok()
    );
    assert_eq!(
        svn.commit(
            &checkout,
            "delete file",
            std::slice::from_ref(&file_path),
            &Cancel::default(),
            None,
        )
        .unwrap()
        .as_deref(),
        Some("3")
    );
    let status = svn.status(&checkout, &Cancel::default()).unwrap();
    let files = svn
        .revision_files(
            &checkout,
            status.url.as_deref().unwrap(),
            status.repository.as_deref().unwrap(),
            "3",
            &Cancel::default(),
        )
        .unwrap();
    let file = files.iter().find(|file| !file.is_dir).unwrap();
    assert_eq!(file.change, Change::Deleted);
    assert_eq!(file.local_path.as_deref(), Some(file_path.as_path()));
    assert_eq!(
        svn.repository_content(
            &checkout,
            file.repository_url.as_deref().unwrap(),
            "2",
            "2",
            &Cancel::default()
        )
        .unwrap(),
        b"updated content\n"
    );
}

/// 状态的条目种类：修改、未跟踪、新增、删除、缺失、替换、冲突、仅属性修改。
#[test]
fn status_items_map_to_changes() {
    let root = PathBuf::from("C:/wc");
    let status = parse::status(STATUS_XML.as_bytes(), &root).expect("解析失败");
    let change_of = |name: &str| {
        status
            .entries
            .iter()
            .find(|entry| entry.path.file_name().is_some_and(|n| n == name))
            .map(|entry| entry.unstaged)
    };
    assert_eq!(change_of("main.rs"), Some(Some(Change::Modified)));
    assert_eq!(change_of("新增 文件.txt"), Some(Some(Change::Untracked)));
    assert_eq!(change_of("new.rs"), Some(Some(Change::Added)));
    assert_eq!(change_of("deleted.rs"), Some(Some(Change::Deleted)));
    assert_eq!(change_of("missing.rs"), Some(Some(Change::Missing)));
    assert_eq!(change_of("replaced.rs"), Some(Some(Change::Replaced)));
    assert_eq!(change_of("conflict.rs"), Some(Some(Change::Conflicted)));
    // 仅属性修改的条目按修改算。
    assert_eq!(change_of("props.rs"), Some(Some(Change::Modified)));
    // git 侧的条目有两列；svn 的条目只有工作副本这一列。
    assert!(status.entries.iter().all(|entry| entry.staged.is_none()));
}

/// 被忽略和外部引用的条目不进变更列表；冲突的痕迹文件（`.mine`、`.rN`）不列出。
#[test]
fn status_ignored_externals_and_leftovers() {
    let root = PathBuf::from("C:/wc");
    let status = parse::status(STATUS_XML.as_bytes(), &root).expect("解析失败");
    assert_eq!(status.ignored, vec![root.join("build.log")]);
    assert_eq!(status.externals, vec![root.join("ext")]);
    assert!(!status.entries.iter().any(|entry| {
        entry.path.to_string_lossy().ends_with(".mine").to_owned()
            || entry.path.to_string_lossy().ends_with(".r119")
    }));
    // 路径按 root 换成绝对路径。
    assert_eq!(status.entries[0].path, root.join("src").join("main.rs"));
}

/// `svn info --xml` 的解析：修订版本号、工作副本地址、仓库根地址。
#[test]
fn info_fields() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<info>
<entry kind="dir" path="." revision="125">
<url>https://svn.example.com/repo/trunk</url>
<repository>
<root>https://svn.example.com/repo</root>
<uuid>6a2d3e5e-8e2f-4c1e-9f0a-1b2c3d4e5f60</uuid>
</repository>
<commit revision="120">
<author>me</author>
<date>2026-11-27T12:34:56.789012Z</date>
</commit>
</entry>
</info>
"#;
    let (revision, url, repository) = parse::info(xml.as_bytes()).expect("解析失败");
    assert_eq!(revision, "125");
    assert_eq!(url, "https://svn.example.com/repo/trunk");
    assert_eq!(repository, "https://svn.example.com/repo");
}

/// 一页日志的解析：字段、说明的第一行、分页的下一页起点。
#[test]
fn log_page_fields_and_paging() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<log>
<logentry revision="121">
<author>me</author>
<date>2026-11-27T12:34:56.789012Z</date>
<msg>第一行说明

第二段正文</msg>
</logentry>
<logentry revision="120">
<author>you</author>
<date>2026-11-26T08:00:00.000000Z</date>
<msg>上一次的说明</msg>
<paths>
<path action="M" kind="file">/trunk/src/main.rs</path>
</paths>
</logentry>
</log>
"#;
    // 请求 3 条、返回 2 条：历史已经列完，没有下一页。
    let page = parse::log(xml.as_bytes(), 3).expect("解析失败");
    assert_eq!(page.commits.len(), 2);
    assert_eq!(page.next_from, None);
    let Commit {
        oid,
        author,
        subject,
        ..
    } = &page.commits[0];
    assert_eq!(oid, "121");
    assert_eq!(author, "me");
    assert_eq!(subject, "第一行说明");
    // svn 的历史线性：没有父提交，提交图画出单车道。
    assert!(page.commits.iter().all(|commit| commit.parents.is_empty()));
    // 本页条数到达请求的条数：按满页处理，下一页从本页最旧一条（120）的前一个继续。
    let page = parse::log(xml.as_bytes(), 1).expect("解析失败");
    assert_eq!(page.next_from.as_deref(), Some("119"));
}

/// 一次提交的文件列表：仓库内路径剥出工作副本内的部分。
#[test]
fn log_files_strip_url_prefix() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<log>
<logentry revision="120">
<author>me</author>
<date>2026-11-26T08:00:00.000000Z</date>
<msg>说明</msg>
<paths>
<path action="M" kind="file" text-mods="true">/trunk/src/main.rs</path>
<path action="A" kind="file" text-mods="true">/trunk/新文件.txt</path>
<path action="D" kind="file">/trunk/old.rs</path>
<path action="A" kind="dir" copied="true" copyfrom-path="/branches/x">/tags/v1</path>
</paths>
</logentry>
</log>
"#;
    let root = PathBuf::from("C:/wc");
    let files = super::log::parse_revision_files(
        xml.as_bytes(),
        &root,
        "https://svn.example.com/repo/trunk",
        "https://svn.example.com/repo",
    )
    .expect("解析失败");
    let files = super::log::legacy_files(files);
    let names: Vec<(String, Change)> = files
        .iter()
        .map(|file| (file.path.to_string_lossy().replace('\\', "/"), file.change))
        .collect();
    assert_eq!(
        names,
        vec![
            ("C:/wc/src/main.rs".to_owned(), Change::Modified),
            ("C:/wc/新文件.txt".to_owned(), Change::Added),
            ("C:/wc/old.rs".to_owned(), Change::Deleted),
        ]
    );
}

/// 仓库根地址剥不出工作副本地址时（`svn info` 失败、地址缺失），文件按仓库内的完整路径列出，
/// 不再全部丢弃；主机名的大小写不同不影响换算。
#[test]
fn log_files_without_a_usable_prefix_keeps_the_full_paths() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<log>
<logentry revision="120">
<author>me</author>
<date>2026-11-26T08:00:00.000000Z</date>
<msg>说明</msg>
<paths>
<path action="M" kind="file" text-mods="true">/trunk/src/main.rs</path>
</paths>
</logentry>
</log>
"#;
    let root = PathBuf::from("C:/wc");
    let names = |files: &[CommitFile]| -> Vec<String> {
        files
            .iter()
            .map(|file| file.path.to_string_lossy().replace('\\', "/"))
            .collect()
    };
    // 仓库根地址缺失（`svn info` 失败时传空串）：保留仓库内的完整路径。
    let files = super::log::legacy_files(
        super::log::parse_revision_files(xml.as_bytes(), &root, "", "").unwrap(),
    );
    assert!(names(&files).is_empty());
    // 主机名的大小写写法不同：仍能剥出工作副本内的部分。
    let files = super::log::parse_revision_files(
        xml.as_bytes(),
        &root,
        "https://SVN.Example.COM/repo/trunk",
        "https://svn.example.com/repo",
    )
    .expect("解析失败");
    let files = super::log::legacy_files(files);
    assert_eq!(names(&files), ["C:/wc/src/main.rs".to_owned()]);
}

/// `svn diff -c --internal-diff` 的解析：文本文件数 `@@` 块里的 `+`/`-` 行，二进制为 `None`，
/// 属性一节与 `---`/`+++` 文件头、被删的块外内容不计。
#[test]
fn diffstat_decodes_legacy_encoded_path_headers_without_decoding_diff_content() {
    let path = "百分% 空 格.txt";
    let (encoded, _, errors) = encoding_rs::GBK.encode(path);
    assert!(!errors);
    let mut diff = b"Index: ".to_vec();
    diff.extend_from_slice(&encoded);
    diff.extend_from_slice(b"\r\n===================================================================\r\n@@ -0,0 +1 @@\r\n+payload\xff\r\n");
    let root = PathBuf::from("C:/wc");
    let stats = parse::diffstat_with(&diff, &root, |bytes| {
        let (decoded, _, errors) = encoding_rs::GBK.decode(bytes);
        assert!(!errors);
        decoded.into_owned()
    });
    assert_eq!(stats, [(root.join(path), Some((1, 0)))]);
}

#[test]
fn diffstat_counts_added_and_removed_lines() {
    let diff = "\
Index: src/main.rs
===================================================================
--- src/main.rs\t(revision 119)
+++ src/main.rs\t(revision 120)
@@ -1,4 +1,5 @@
 line 1
+added line
 context
-old line
+new line
@@ -20,2 +21,1 @@
-gone
 kept
Index: data.bin
===================================================================
Cannot display: file marked as a binary type.
svn:mime-type = application/octet-stream
Index: empty.txt
===================================================================
--- empty.txt\t(revision 0)
+++ empty.txt\t(revision 120)
Index: props.rs
===================================================================
Property changes on: props.rs
___________________________________________________________________
Deleted: svn:mergeinfo
## -1,1 +0,0 ##
-/branches/other:1-100
Index: deleted.rs
===================================================================
--- deleted.rs\t(revision 119)
+++ deleted.rs\t(nonexistent)
@@ -1,2 +0,0 @@
-line one
-line two
";
    let root = PathBuf::from("C:/wc");
    let stats = parse::diffstat(diff.as_bytes(), &root);
    let shown: Vec<(String, Option<(usize, usize)>)> = stats
        .iter()
        .map(|(path, lines)| (path.to_string_lossy().replace('\\', "/"), *lines))
        .collect();
    assert_eq!(
        shown,
        vec![
            ("C:/wc/src/main.rs".to_owned(), Some((2, 2))),
            ("C:/wc/data.bin".to_owned(), None),
            // 加进来的空文件、只改属性的文件：没有块，按 0 增 0 删算。
            ("C:/wc/empty.txt".to_owned(), Some((0, 0))),
            ("C:/wc/props.rs".to_owned(), Some((0, 0))),
            ("C:/wc/deleted.rs".to_owned(), Some((0, 2))),
        ]
    );
}

/// 追溯的解析：各行的修订版本、未提交的行（修订版本 0）排最前。
#[test]
fn blame_lines_and_commits() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<blame>
<target path="src/main.rs">
<entry line-number="1" revision="100">
<commit revision="100">
<author>me</author>
<date>2026-11-01T10:00:00.000000Z</date>
</commit>
</entry>
<entry line-number="2" revision="0">
<commit revision="0"/>
</entry>
<entry line-number="3" revision="100">
<commit revision="100">
<author>me</author>
<date>2026-11-01T10:00:00.000000Z</date>
</commit>
</entry>
</target>
</blame>
"#;
    let blame = parse::blame(xml.as_bytes());
    // 第 1、3 行来自 r100（commits[0]），第 2 行未提交（commits[1]，排在提交列表的末尾）。
    assert_eq!(blame.lines, vec![0, 1, 0]);
    assert_eq!(blame.commits[0].oid, "100");
    assert_eq!(blame.commits[0].author, "me");
    assert!(blame.commits[1].uncommitted);
    // 时间按 UTC 解析；显示用的本地时间由界面层按 `time` 和 `offset` 换算。
    assert!(blame.commits[0].time > 0);
}

/// 追溯的行号映射：编辑器里插入的行记未提交，其余行保留来源。
#[test]
fn blame_map_survives_insertion() {
    let disk = "a\nb\nc\nd\n";
    let mut blame = Blame {
        commits: vec![
            BlameCommit {
                oid: "100".to_owned(),
                ..BlameCommit::default()
            },
            BlameCommit {
                oid: "101".to_owned(),
                ..BlameCommit::default()
            },
        ],
        lines: vec![0, 1, 0, 1],
        origins: Vec::new(),
        files: Vec::new(),
    };
    // 在 b 前插入一行 X：a、c、d 保留来源，X 未提交（编号接在已有提交的后面）。
    let contents = "a\nX\nb\nc\nd\n";
    map_blame_lines(&mut blame, disk, contents);
    assert_eq!(blame.lines, vec![0, 2, 1, 0, 1]);
    assert!(blame.commits[2].uncommitted);
    assert_eq!(blame.commits[0].oid, "100");
}

/// 追溯的行号映射：被替换的行记未提交；磁盘行数与标注数不一致时不动。
#[test]
fn blame_map_replaced_lines_and_mismatch() {
    let disk = "a\nb\nc\n";
    let mut blame = Blame {
        commits: vec![BlameCommit {
            oid: "100".to_owned(),
            ..BlameCommit::default()
        }],
        lines: vec![0, 0, 0],
        origins: Vec::new(),
        files: Vec::new(),
    };
    // b 改成 Y：Y 未提交（编号 1），a、c 保留来源。
    let contents = "a\nY\nc\n";
    map_blame_lines(&mut blame, disk, contents);
    assert_eq!(blame.lines, vec![0, 1, 0]);

    // 行数对不上（`svn annotate` 与磁盘不一致）时保持原样，宁可比错行少标。
    let mut blame = Blame {
        commits: vec![BlameCommit {
            oid: "100".to_owned(),
            ..BlameCommit::default()
        }],
        lines: vec![0, 0],
        origins: Vec::new(),
        files: Vec::new(),
    };
    map_blame_lines(&mut blame, disk, contents);
    assert_eq!(blame.lines, vec![0, 0]);
    assert_eq!(blame.commits.len(), 1);
}

/// 时间：ISO 日期解析、公历互逆、本地时间的写法。
#[test]
fn time_parsing_and_formatting() {
    assert_eq!(time::parse_svn_date("1970-01-01T00:00:00.000000Z"), Some(0));
    assert_eq!(time::parse_svn_date("1970-01-02T00:00:00Z"), Some(86_400));
    // 与公历算法互逆：2026-11-27 的天数从互逆推出，再核对时刻。
    let days = super::time::days_from_civil(2026, 11, 27);
    assert_eq!(
        time::parse_svn_date("2026-11-27T12:34:56.789012Z"),
        Some(days * 86_400 + 45_296)
    );
    let (y, m, d) = time::civil_from_days(days);
    assert_eq!((y, m, d), (2026, 11, 27));
    assert_eq!(time::local_text(0, 28_800), "1970-01-01 08:00");
    // 秒缺省（`12:34`）时按 0 处理。
    assert!(time::parse_svn_date("2026-11-27T12:34Z").is_some());
}

/// 更新与提交输出里的修订版本号。
#[test]
fn revision_from_output() {
    let update = b"A    added.rs\nUpdated to revision 123.\n";
    assert_eq!(parse::updated_revision(update).as_deref(), Some("123"));
    let up_to_date = b"At revision 45.\n";
    assert_eq!(parse::updated_revision(up_to_date).as_deref(), Some("45"));
    let committed = b"Sending        src/main.rs\nTransmitting file data .done\nCommitting transaction...\nCommitted revision 124.\n";
    assert_eq!(parse::committed_revision(committed).as_deref(), Some("124"));
    assert_eq!(parse::updated_revision(b"no revision here"), None);
}

/// 版本号的解析。
#[test]
fn version_numbers() {
    assert_eq!(parse::version("1.14.2"), Some((1, 14)));
    assert_eq!(parse::version("1.8.0 (r1731204)"), Some((1, 8)));
    assert_eq!(parse::version("not a version"), None);
}

/// 装饰映射：文件本身加上中间各级目录，目录取最显眼的变化；删除的文件不上溯。
#[test]
fn decorations_cover_directories() {
    let root = PathBuf::from("C:/wc");
    let status = SvnStatus {
        entries: vec![
            Entry {
                path: root.join("src").join("main.rs"),
                from: None,
                staged: None,
                unstaged: Some(Change::Modified),
                is_dir: false,
            },
            Entry {
                path: root.join("gone.rs"),
                from: None,
                staged: None,
                unstaged: Some(Change::Deleted),
                is_dir: false,
            },
        ],
        ..SvnStatus::default()
    };
    let map = status.decorations(&root);
    assert_eq!(map[&root.join("src").join("main.rs")], Change::Modified);
    assert_eq!(map[&root.join("src")], Change::Modified);
    assert_eq!(map[&root.join("gone.rs")], Change::Deleted);
    assert!(!map.contains_key(&root));
}

/// 工作副本的发现：目录所在的副本、第一层子目录里的副本、深层的副本。
#[test]
fn discovery_finds_working_copies() {
    let scratch = scratch("discover");
    let copy = scratch.join("copy");
    std::fs::create_dir_all(copy.join(".svn")).unwrap();
    let nested = copy.join("third").join("lib");
    std::fs::create_dir_all(nested.join(".svn")).unwrap();
    let plain = scratch.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(scratch.join("no_svn_here")).unwrap();

    assert_eq!(discover::find_root(&copy), Some(copy.clone()));
    assert_eq!(discover::find_root(&nested), Some(nested.clone()));
    assert_eq!(discover::find_root(&plain), None);

    // 打开 `scratch`：第一层里只有 `copy` 是工作副本。
    let found = discover::find_repositories(&scratch);
    assert_eq!(found, vec![copy.clone()]);

    // 深层扫描（3 层）找到嵌套的 `third/lib`（`vendor` 在依赖目录的跳过列表中）；
    // `plain`、`no_svn_here` 不是工作副本。
    let cancel = crate::tools::shell::process::Cancel::default();
    let found = discover::scan_repositories(&scratch, 3, &cancel);
    assert_eq!(found, vec![copy.clone(), nested.clone()]);
}
