use super::*;

#[test]
fn changelists_include_only_membership_without_losing_normal_entries() {
    let xml = br#"<status><target path=".">
      <entry path="normal.txt"><wc-status item="normal" props="none"/></entry>
      <changelist name="review"><entry path="changed.txt"><wc-status item="modified" props="none"/></entry></changelist>
    </target></status>"#;
    let root = PathBuf::from("/wc");
    assert_eq!(
        parse_changelists(xml, &root).unwrap(),
        HashMap::from([(root.join("changed.txt"), "review".to_owned())])
    );
}

#[test]
fn lock_parsers_separate_local_token_from_remote_lock_data() {
    let xml = br#"<info><entry path="locked.txt" kind="file" revision="1">
      <url>file:///repo/locked.txt</url><repository><root>file:///repo</root><uuid>u</uuid></repository>
      <wc-info><wcroot-abspath>/wc</wcroot-abspath></wc-info>
      <lock><token>secret-token</token><owner>alice</owner><comment>review</comment></lock>
    </entry><entry path="free.txt" kind="file" revision="1"><url>file:///repo/free.txt</url></entry></info>"#;
    let root = PathBuf::from("/wc");
    let local = parse_local_lock_info(xml, &root).unwrap();
    let remote = parse_remote_locks(xml).unwrap();
    assert_eq!(
        local,
        [
            (
                root.join("locked.txt"),
                "file:///repo/locked.txt".to_owned(),
                true
            ),
            (
                root.join("free.txt"),
                "file:///repo/free.txt".to_owned(),
                false
            )
        ]
    );
    assert_eq!(
        remote["file:///repo/locked.txt"],
        ("alice".to_owned(), "review".to_owned())
    );
}

#[test]
fn property_parser_keeps_unicode_and_rejects_base64() {
    let xml = "<properties><target path=\"file\"><property name=\"custom:note\">你好\nsecond</property></target></properties>";
    assert_eq!(
        parse_properties(xml.as_bytes()).unwrap(),
        [SvnProperty {
            name: "custom:note".to_owned(),
            value: "你好\nsecond".to_owned()
        }]
    );
    let binary = br#"<properties><target path="file"><property name="custom:data" encoding="base64">AAE=</property></target></properties>"#;
    assert!(parse_properties(binary).unwrap_err().contains("Binary"));
}

#[test]
fn malformed_and_wrong_root_xml_are_reported() {
    assert!(parse_changelists(b"<status", Path::new("/wc")).is_err());
    assert!(parse_local_lock_info(b"<unexpected/>", Path::new("/wc")).is_err());
    assert!(parse_remote_locks(b"<unexpected/>").is_err());
}

#[test]
fn target_arguments_reject_root_and_traversal_and_escape_literal_at() {
    let root = PathBuf::from("wc-root");
    assert_eq!(
        target_arg(&root, &root.join("file@"), false).unwrap(),
        "file@@"
    );
    assert_eq!(
        url_target_arg("file:///repo/value@"),
        "file:///repo/value@@"
    );
    assert_eq!(target_arg(&root, &root, true).unwrap(), ".@");
    assert!(target_arg(&root, &root, false).is_err());
    assert!(target_arg(&root, &root.join("../outside"), false).is_err());
    assert!(target_arg(&root, &PathBuf::from("outside"), false).is_err());
}

/// Requires svn and svnadmin. Creates an isolated file:// repository; does not touch user data.
#[test]
#[ignore = "runs svnadmin and svn in a private temporary repository"]
fn lock_changelist_and_property_integration() {
    let temp = scratch();
    let repo = temp.join("repo");
    assert!(
        std::process::Command::new("svnadmin")
            .arg("create")
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    let checkout = temp.join("wc");
    let url = url::Url::from_file_path(&repo).unwrap().to_string();
    assert!(
        std::process::Command::new("svn")
            .args(["checkout", &url])
            .arg(&checkout)
            .status()
            .unwrap()
            .success()
    );
    let file = checkout.join("value@");
    std::fs::write(&file, "original\n").unwrap();
    assert!(
        std::process::Command::new("svn")
            .current_dir(&checkout)
            .args(["add", "value@@"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("svn")
            .current_dir(&checkout)
            .args(["commit", "-m", "seed"])
            .status()
            .unwrap()
            .success()
    );
    let other_checkout = temp.join("other-wc");
    assert!(
        std::process::Command::new("svn")
            .args(["checkout", &url])
            .arg(&other_checkout)
            .status()
            .unwrap()
            .success()
    );
    let svn = Svn::find(&crate::tools::shell::Shell::default(), None).unwrap();
    let cancel = &Cancel::default();

    svn.set_property(
        &checkout,
        &file,
        "custom:note",
        Some("こんにちは\nsecond"),
        cancel,
    )
    .unwrap();
    assert_eq!(
        svn.properties(&checkout, &file, cancel).unwrap(),
        [SvnProperty {
            name: "custom:note".to_owned(),
            value: "こんにちは\nsecond".to_owned()
        }]
    );
    svn.set_changelist(
        &checkout,
        std::slice::from_ref(&file),
        Some("review"),
        cancel,
    )
    .unwrap();
    assert_eq!(
        svn.changelists(&checkout, cancel)
            .unwrap()
            .get(&file)
            .map(String::as_str),
        Some("review")
    );
    svn.set_changelist(&checkout, std::slice::from_ref(&file), None, cancel)
        .unwrap();
    assert!(
        !svn.changelists(&checkout, cancel)
            .unwrap()
            .contains_key(&file)
    );
    svn.lock(
        &checkout,
        std::slice::from_ref(&file),
        "integration lock",
        cancel,
    )
    .unwrap();
    let locks = svn
        .locks(&checkout, std::slice::from_ref(&file), cancel)
        .unwrap();
    assert_eq!(locks.len(), 1);
    assert_eq!(locks[0].comment, "integration lock");
    assert!(locks[0].is_local);
    let other_file = other_checkout.join("value@");
    let remote_locks = svn
        .locks(&other_checkout, std::slice::from_ref(&other_file), cancel)
        .unwrap();
    assert_eq!(remote_locks.len(), 1);
    assert_eq!(remote_locks[0].owner, locks[0].owner);
    assert!(!remote_locks[0].is_local);
    svn.unlock(&checkout, std::slice::from_ref(&file), false, cancel)
        .unwrap();
    assert!(
        svn.locks(&checkout, std::slice::from_ref(&file), cancel)
            .unwrap()
            .is_empty()
    );
    svn.set_property(&checkout, &file, "custom:note", None, cancel)
        .unwrap();
    assert!(svn.properties(&checkout, &file, cancel).unwrap().is_empty());
    std::fs::remove_dir_all(temp).unwrap();
}

fn scratch() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "winc-svn-manage-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}
