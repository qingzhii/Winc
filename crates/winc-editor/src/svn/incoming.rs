//! Incoming Subversion changes from `svn status -u --xml` and scoped update operations.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use winc_i18n::t;

use super::{NETWORK_TIMEOUT, Svn, failure, is_not_a_working_copy, slash, stderr_message};
use crate::git::Change;
use crate::tools::shell::process::{self, Cancel};

#[cfg(test)]
#[path = "incoming_tests.rs"]
mod tests;

/// Incoming remote changes and the local working-copy state for each affected path.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IncomingChanges {
    /// Revision reported by the server as the update preview target, when available.
    pub revision: Option<String>,
    /// Changed local and/or remote paths, using absolute working-copy paths.
    pub entries: Vec<IncomingEntry>,
}

/// One local and/or incoming change in a working copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingEntry {
    /// Absolute path to the working-copy node.
    pub path: PathBuf,
    /// Local change relative to BASE, when present.
    pub local: Option<Change>,
    /// Server change relative to BASE, when present.
    pub remote: Option<Change>,
    /// Both sides changed this path, so an update could require conflict resolution.
    /// This is only a warning heuristic; it does not guarantee or rule out a conflict.
    pub potential_conflict: bool,
}

impl Svn {
    /// Preview local and repository changes using `svn status -u --xml`.
    ///
    /// Reports both locally modified nodes and changes available from the repository. External
    /// working copies are excluded so the preview does not imply that their changes will update.
    ///
    /// # Errors
    /// Returns an error if SVN cannot run, the working copy is invalid, or the XML is malformed.
    pub fn incoming(&self, root: &Path, cancel: &Cancel) -> Result<IncomingChanges, String> {
        let mut command = self.incoming_command(root);
        let output = process::run(&mut command, Vec::new(), super::STATUS_TIMEOUT, cancel)
            .map_err(|error| failure(error, t!("svn-run-failed")))?;
        if !output.status.success() || is_not_a_working_copy(&output.stderr) {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        parse_incoming(&output.stdout, root)
    }

    /// Update only the selected preview paths, optionally pinning the update to its preview revision.
    ///
    /// The path arguments must be absolute paths inside `root`; externals are always excluded. `None`
    /// updates to the current repository head, while `Some(revision)` pins the preview to a decimal
    /// revision number. This method does not change the existing whole-working-copy [`Svn::update`].
    ///
    /// # Errors
    /// Returns an error if a path is invalid, SVN fails, or the operation times out or is cancelled.
    pub fn update_paths(
        &self,
        root: &Path,
        paths: &[PathBuf],
        revision: Option<&str>,
        cancel: &Cancel,
    ) -> Result<Option<String>, String> {
        let missing: Vec<_> = paths
            .iter()
            .filter(|path| {
                winc_backend::fs::metadata(path)
                    .is_err_and(|error| winc_backend::fs::is_absent(&error))
            })
            .cloned()
            .collect();
        let mut command = self.update_paths_command(root, paths, revision, false)?;
        let output = self.run_recorded(
            &["update"],
            &mut command,
            NETWORK_TIMEOUT,
            cancel,
            None,
            t!("svn-run-failed"),
        )?;
        if !output.status.success() || is_not_a_working_copy(&output.stderr) {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        let revision = super::parse::updated_revision(&output.stdout);
        if missing.is_empty() {
            return Ok(revision);
        }

        // A newly added directory has no selectable descendant rows yet. Deepen only selected paths
        // that were absent before this update; missing files are harmless recursive targets too.
        let mut command = self.update_paths_command(root, &missing, revision.as_deref(), true)?;
        let output = self.run_recorded(
            &["update"],
            &mut command,
            NETWORK_TIMEOUT,
            cancel,
            None,
            t!("svn-run-failed"),
        )?;
        if !output.status.success() || is_not_a_working_copy(&output.stderr) {
            return Err(stderr_message(&output.stderr, t!("svn-run-failed")));
        }
        Ok(super::parse::updated_revision(&output.stdout).or(revision))
    }

    fn incoming_command(&self, root: &Path) -> Command {
        let mut command = self.command(root);
        command.args(["status", "-u", "--xml", "--ignore-externals", "--", "."]);
        command
    }

    fn update_paths_command(
        &self,
        root: &Path,
        paths: &[PathBuf],
        revision: Option<&str>,
        recursive: bool,
    ) -> Result<Command, String> {
        if paths.is_empty() {
            return Err(t!("svn-run-failed").to_owned());
        }
        if revision.is_some_and(|value| {
            value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            return Err(t!("svn-run-failed").to_owned());
        }
        let mut command = self.command(root);
        command.args(["update", "--ignore-externals"]);
        if recursive {
            command.args(["--set-depth", "infinity"]);
        } else {
            command.args(["--depth", "empty"]);
        }
        if let Some(revision) = revision {
            command.args(["-r", revision]);
        }
        command.arg("--");
        for path in paths {
            if path == root {
                command.arg(".");
                continue;
            }
            // `slash` enforces containment (including backend-hosted paths); explicitly reject
            // traversal components as defense in depth.
            let arg = slash(root, path)?;
            let relative = Path::new(&arg);
            if relative.as_os_str().is_empty()
                || relative.components().any(|part| {
                    matches!(
                        part,
                        Component::ParentDir | Component::RootDir | Component::Prefix(_)
                    )
                })
            {
                return Err(t!("svn-run-failed").to_owned());
            }
            // A trailing peg delimiter ensures a literal `@` in a filename is not parsed as a peg.
            let mut target = arg;
            target.push("@");
            command.arg(target);
        }
        Ok(command)
    }
}

fn parse_incoming(xml: &[u8], root: &Path) -> Result<IncomingChanges, String> {
    let text = std::str::from_utf8(xml).map_err(|_| t!("svn-run-failed").to_owned())?;
    let document = roxmltree::Document::parse(text).map_err(|_| t!("svn-run-failed").to_owned())?;
    let status = document.root_element();
    if !status.has_tag_name("status") {
        return Err(t!("svn-run-failed").to_owned());
    }

    let revision = status
        .descendants()
        .find(|node| node.has_tag_name("against"))
        .and_then(|node| node.attribute("revision"))
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .map(str::to_owned);
    let mut entries: BTreeMap<PathBuf, IncomingEntry> = BTreeMap::new();
    for target in status.children().filter(|node| node.has_tag_name("target")) {
        for node in target.children().filter(|node| node.has_tag_name("entry")) {
            let Some(raw_path) = node.attribute("path") else {
                continue;
            };
            let Some(relative) = safe_relative(raw_path) else {
                continue;
            };
            let path = root.join(relative);
            let wc = node
                .children()
                .find(|child| child.has_tag_name("wc-status"));
            let remote = node.children().find(|child| {
                child.has_tag_name("repos-status") || child.has_tag_name("repo-status")
            });
            let local_change = wc.and_then(status_change);
            let remote_change = remote.and_then(status_change);
            if local_change.is_none() && remote_change.is_none() {
                continue;
            }
            let entry = entries
                .entry(path.clone())
                .or_insert_with(|| IncomingEntry {
                    path,
                    local: None,
                    remote: None,
                    potential_conflict: false,
                });
            entry.local = local_change.or(entry.local);
            entry.remote = remote_change.or(entry.remote);
            entry.potential_conflict = entry.local.is_some() && entry.remote.is_some();
        }
    }
    Ok(IncomingChanges {
        revision,
        entries: entries.into_values().collect(),
    })
}

fn safe_relative(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return None;
    }
    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(relative)
}

fn status_change(node: roxmltree::Node<'_, '_>) -> Option<Change> {
    let item = node.attribute("item")?;
    let props = node.attribute("props").unwrap_or("none");
    let tree_conflict = node.attribute("tree-conflicted") == Some("true");
    if tree_conflict || props == "conflicted" {
        return Some(Change::Conflicted);
    }
    match item {
        "modified" | "obstructed" => Some(Change::Modified),
        "added" => Some(Change::Added),
        "deleted" => Some(Change::Deleted),
        "replaced" => Some(Change::Replaced),
        "conflicted" => Some(Change::Conflicted),
        "missing" => Some(Change::Missing),
        "unversioned" => Some(Change::Untracked),
        "none" | "normal" if props == "modified" => Some(Change::Modified),
        _ => None,
    }
}
