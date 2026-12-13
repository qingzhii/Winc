use std::path::{Path, PathBuf};

use super::{IncomingEntry, Svn, parse_incoming};
use crate::git::Change;
use crate::tools::shell::process::Cancel;

fn svn() -> Svn {
    Svn {
        program: PathBuf::from("svn"),
    }
}

#[test]
fn incoming_parser_collects_local_remote_and_against_revision() {
    let xml = br#"<?xml version="1.0"?><status><target path=".">
<entry path="."><wc-status item="normal" props="none"/><repos-status item="none" props="modified"/></entry>
<entry path="local.txt"><wc-status item="modified" props="none"/></entry>
<entry path="remote.txt"><wc-status item="normal" props="none"/><repos-status item="added" props="none"><commit revision="12"/></repos-status></entry>
<entry path="props-only.txt"><wc-status item="normal" props="none"/><repos-status item="none" props="modified"/></entry>
<entry path="both.txt"><wc-status item="modified" props="none"/><repo-status item="deleted" props="none"/></entry>
<entry path="quiet.txt"><wc-status item="normal" props="none"/></entry>
<against revision="15"/></target></status>"#;
    let root = Path::new("/wc");
    let result = parse_incoming(xml, root).unwrap();
    assert_eq!(result.revision.as_deref(), Some("15"));
    assert_eq!(result.entries.len(), 5);
    let entry = |path: &str| {
        let path = if path == "." {
            root.to_path_buf()
        } else {
            root.join(path)
        };
        result
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap()
    };
    assert_eq!(
        entry("both.txt"),
        &IncomingEntry {
            path: root.join("both.txt"),
            local: Some(Change::Modified),
            remote: Some(Change::Deleted),
            potential_conflict: true,
        }
    );
    assert_eq!(entry("local.txt").local, Some(Change::Modified));
    assert_eq!(entry("local.txt").remote, None);
    assert_eq!(entry("remote.txt").local, None);
    assert_eq!(entry("remote.txt").remote, Some(Change::Added));
    assert!(!entry("remote.txt").potential_conflict);
    assert_eq!(entry("props-only.txt").remote, Some(Change::Modified));
    assert_eq!(entry(".").path, root);
    assert_eq!(entry(".").remote, Some(Change::Modified));
}

#[test]
fn incoming_parser_rejects_bad_xml_root_and_unsafe_paths_without_exposing_diagnostics() {
    assert!(parse_incoming(b"<other/>", Path::new("/wc")).is_err());
    assert!(parse_incoming(b"<status><target><entry path=\"../outside\"><repos-status item=\"added\"/></entry><entry path=\"/absolute\"><repos-status item=\"added\"/></entry></target></status>", Path::new("/wc")).unwrap().entries.is_empty());
    let error = parse_incoming(b"<status><entry url=\"secret\"><", Path::new("/wc")).unwrap_err();
    assert!(!error.contains("secret"));
}

#[test]
fn incoming_and_scoped_update_arguments_include_explicit_safety_flags() {
    let svn = svn();
    let incoming: Vec<_> = svn
        .incoming_command(Path::new("/wc"))
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert!(contains_window(
        &incoming,
        &["status", "-u", "--xml", "--ignore-externals", "--", "."]
    ));

    let command = svn
        .update_paths_command(
            Path::new("/wc"),
            &[PathBuf::from("/wc/a.txt"), PathBuf::from("/wc/space @.txt")],
            Some("123"),
            false,
        )
        .unwrap();
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert!(contains_window(
        &args,
        &[
            "update",
            "--ignore-externals",
            "--depth",
            "empty",
            "-r",
            "123",
            "--"
        ]
    ));
    assert_eq!(&args[args.len() - 2..], ["a.txt@", "space @.txt@"]);

    let unpinned = svn
        .update_paths_command(Path::new("/wc"), &[PathBuf::from("/wc/a.txt")], None, false)
        .unwrap();
    let args: Vec<_> = unpinned
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert!(contains_window(
        &args,
        &[
            "update",
            "--ignore-externals",
            "--depth",
            "empty",
            "--",
            "a.txt@"
        ]
    ));
    let recursive = svn
        .update_paths_command(
            Path::new("/wc"),
            &[PathBuf::from("/wc/new-dir")],
            Some("123"),
            true,
        )
        .unwrap();
    let args: Vec<_> = recursive
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert!(contains_window(
        &args,
        &[
            "update",
            "--ignore-externals",
            "--set-depth",
            "infinity",
            "-r",
            "123",
            "--"
        ]
    ));

    let root_update = svn
        .update_paths_command(
            Path::new("/wc"),
            &[PathBuf::from("/wc")],
            Some("123"),
            false,
        )
        .unwrap();
    let args: Vec<_> = root_update
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert!(contains_window(
        &args,
        &["--depth", "empty", "-r", "123", "--", "."]
    ));

    assert!(
        svn.update_paths_command(Path::new("/wc"), &[], None, false)
            .is_err()
    );
    for revision in ["", "HEAD", "r12", "12@x", "../12"] {
        assert!(
            svn.update_paths_command(
                Path::new("/wc"),
                &[PathBuf::from("/wc/a")],
                Some(revision),
                false
            )
            .is_err()
        );
    }
    assert!(
        svn.update_paths_command(
            Path::new("/wc"),
            &[PathBuf::from("/outside/a")],
            None,
            false
        )
        .is_err()
    );
}

fn contains_window(args: &[String], expected: &[&str]) -> bool {
    args.windows(expected.len()).any(|window| {
        window
            .iter()
            .map(String::as_str)
            .eq(expected.iter().copied())
    })
}

/// Requires svnadmin; creates a repository and two private working copies.
#[test]
#[ignore = "runs svnadmin and svn in a private temporary repository"]
fn incoming_preview_and_scoped_update_in_two_working_copies() {
    let svnadmin = std::process::Command::new("svnadmin")
        .arg("--version")
        .output()
        .unwrap();
    assert!(svnadmin.status.success());
    let client = Svn::find(&crate::tools::shell::Shell::default(), None).unwrap();
    let temp = crate::test_util::scratch("incoming-two-working-copies");
    let repo = temp.join("repo");
    assert!(
        std::process::Command::new("svnadmin")
            .args(["create"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    let url = url::Url::from_file_path(&repo).unwrap().to_string();
    let first = temp.join("first");
    let second = temp.join("second");
    for working_copy in [&first, &second] {
        assert!(
            std::process::Command::new(client.program())
                .args(["checkout", &url])
                .arg(working_copy)
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::write(first.join("remote.txt"), "base\n").unwrap();
    assert!(
        std::process::Command::new(client.program())
            .current_dir(&first)
            .args(["add", "remote.txt"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new(client.program())
            .current_dir(&first)
            .args(["commit", "-m", "base"])
            .status()
            .unwrap()
            .success()
    );
    assert!(client.update(&second, &Cancel::default(), None).is_ok());
    std::fs::write(first.join("remote.txt"), "incoming\n").unwrap();
    std::fs::create_dir(first.join("new-dir")).unwrap();
    std::fs::write(first.join("new-dir").join("child.txt"), "nested\n").unwrap();
    assert!(
        std::process::Command::new(client.program())
            .current_dir(&first)
            .args(["add", "new-dir"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new(client.program())
            .current_dir(&first)
            .args(["commit", "-m", "incoming", "remote.txt", "new-dir"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(second.join("local.txt"), "local\n").unwrap();
    let incoming = client.incoming(&second, &Cancel::default()).unwrap();
    assert_eq!(incoming.revision.as_deref(), Some("2"));
    assert!(
        incoming
            .entries
            .iter()
            .any(|entry| entry.path == second.join("remote.txt")
                && entry.remote == Some(Change::Modified))
    );
    assert!(
        incoming.entries.iter().any(
            |entry| entry.path == second.join("new-dir") && entry.remote == Some(Change::Added)
        )
    );
    assert!(
        incoming
            .entries
            .iter()
            .any(|entry| entry.path == second.join("local.txt")
                && entry.local == Some(Change::Untracked))
    );
    assert_eq!(
        client
            .update_paths(
                &second,
                &[second.join("remote.txt"), second.join("new-dir")],
                Some("2"),
                &Cancel::default()
            )
            .unwrap()
            .as_deref(),
        Some("2")
    );
    assert_eq!(
        std::fs::read_to_string(second.join("remote.txt")).unwrap(),
        "incoming\n"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("new-dir").join("child.txt")).unwrap(),
        "nested\n"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("local.txt")).unwrap(),
        "local\n"
    );
}
