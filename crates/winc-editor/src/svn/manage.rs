//! SVN locks, changelists and versioned properties.
//!
//! This module is included by `svn.rs` as `mod manage;`; it deliberately keeps
//! its command and XML details private to this backend.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use roxmltree::{Document, Node};
use winc_i18n::t;

use super::{Svn, failure, is_not_a_working_copy, slash, stderr_message};
use crate::tools::shell::process::{self, Cancel};

const MANAGE_TIMEOUT: Duration = Duration::from_secs(600);

/// A repository lock shown to the UI. The Subversion lock token is intentionally not exposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvnLock {
    /// Absolute working-copy path with the repository lock.
    pub path: PathBuf,
    /// Lock owner reported by the repository.
    pub owner: String,
    /// Lock comment reported by the repository.
    pub comment: String,
    /// `true` when this working copy has the lock token needed to release the repository lock.
    pub is_local: bool,
}

/// A text-valued versioned Subversion property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvnProperty {
    /// Property name.
    pub name: String,
    /// Property value decoded as UTF-8 text.
    pub value: String,
}

impl Svn {
    /// Read repository lock information for the requested working-copy paths.
    ///
    /// # Errors
    ///
    /// Returns an error if a path is outside the working copy or is the root, if Subversion fails, or if its XML is invalid.
    pub fn locks(
        &self,
        root: &Path,
        paths: &[PathBuf],
        cancel: &Cancel,
    ) -> Result<Vec<SvnLock>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut local_command = self.command(root);
        local_command.args(["info", "--xml", "--"]);
        for path in paths {
            local_command.arg(target_arg(root, path, false)?);
        }
        let local_output = process::run(&mut local_command, Vec::new(), MANAGE_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        check(&local_output.status, &local_output.stderr)?;
        let local = parse_local_lock_info(&local_output.stdout, root)?;
        if local.is_empty() {
            return Ok(Vec::new());
        }

        // `svn info` on a working-copy path only reports a lock whose token is held locally;
        // query its URLs as well to include repository locks held by another working copy.
        let mut remote_command = self.command(root);
        remote_command.args(["info", "--xml", "--"]);
        for (_, url, _) in &local {
            remote_command.arg(url_target_arg(url));
        }
        let remote_output = process::run(&mut remote_command, Vec::new(), MANAGE_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        check(&remote_output.status, &remote_output.stderr)?;
        let remote = parse_remote_locks(&remote_output.stdout)?;
        Ok(local
            .into_iter()
            .filter_map(|(path, url, is_local)| {
                remote.get(&url).map(|(owner, comment)| SvnLock {
                    path,
                    owner: owner.clone(),
                    comment: comment.clone(),
                    is_local,
                })
            })
            .collect())
    }

    /// Lock paths in the repository. An empty selection is a no-op, never the working-copy root.
    ///
    /// # Errors
    ///
    /// Returns an error if a selected path is outside the working copy, is the root, or Subversion fails.
    pub fn lock(
        &self,
        root: &Path,
        paths: &[PathBuf],
        comment: &str,
        cancel: &Cancel,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut command = self.command(root);
        command.args(["lock", "-m", comment, "--"]);
        for path in paths {
            command.arg(target_arg(root, path, false)?);
        }
        self.run_manage(&mut command, cancel)
    }

    /// Release repository locks. `force` permits breaking a lock owned by another user.
    ///
    /// # Errors
    ///
    /// Returns an error if a selected path is outside the working copy, is the root, or Subversion fails.
    pub fn unlock(
        &self,
        root: &Path,
        paths: &[PathBuf],
        force: bool,
        cancel: &Cancel,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut command = self.command(root);
        command.arg("unlock");
        if force {
            command.arg("--force");
        }
        command.arg("--");
        for path in paths {
            command.arg(target_arg(root, path, false)?);
        }
        self.run_manage(&mut command, cancel)
    }

    /// Return each versioned path's changelist membership, including otherwise-normal files.
    ///
    /// # Errors
    ///
    /// Returns an error if Subversion fails or returns invalid XML.
    pub fn changelists(
        &self,
        root: &Path,
        cancel: &Cancel,
    ) -> Result<HashMap<PathBuf, String>, String> {
        let mut command = self.command(root);
        command.args(["status", "--xml", "--verbose"]);
        let output = process::run(&mut command, Vec::new(), MANAGE_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        check(&output.status, &output.stderr)?;
        parse_changelists(&output.stdout, root)
    }

    /// Add paths to a changelist, or remove them from any changelist when `name` is `None`.
    ///
    /// # Errors
    ///
    /// Returns an error if a selected path is outside the working copy, is the root, or Subversion fails.
    pub fn set_changelist(
        &self,
        root: &Path,
        paths: &[PathBuf],
        name: Option<&str>,
        cancel: &Cancel,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut command = self.command(root);
        if let Some(name) = name {
            command.args(["changelist", name, "--"]);
        } else {
            command.args(["changelist", "--remove", "--"]);
        }
        for path in paths {
            command.arg(target_arg(root, path, false)?);
        }
        self.run_manage(&mut command, cancel)
    }

    /// Read one path's versioned properties, refusing binary/base64 properties instead of corrupting them.
    ///
    /// The working-copy root is a valid target for directory properties.
    ///
    /// # Errors
    ///
    /// Returns an error if the path is outside the working copy, Subversion fails, the XML is invalid, or a property is binary.
    pub fn properties(
        &self,
        root: &Path,
        path: &Path,
        cancel: &Cancel,
    ) -> Result<Vec<SvnProperty>, String> {
        let mut command = self.command(root);
        command.args(["proplist", "--xml", "--verbose", "--"]);
        command.arg(target_arg(root, path, true)?);
        let output = process::run(&mut command, Vec::new(), MANAGE_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        check(&output.status, &output.stderr)?;
        parse_properties(&output.stdout)
    }

    /// Set a text property from stdin, or delete it when `value` is `None`.
    ///
    /// The working-copy root is a valid target for directory properties.
    ///
    /// # Errors
    ///
    /// Returns an error if the path is outside the working copy or Subversion fails.
    pub fn set_property(
        &self,
        root: &Path,
        path: &Path,
        name: &str,
        value: Option<&str>,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let target = target_arg(root, path, true)?;
        let mut command = self.command(root);
        let input = if let Some(value) = value {
            command
                .args(["propset", name, "--file", "-", "--"])
                .arg(target);
            value.as_bytes().to_vec()
        } else {
            command.args(["propdel", name, "--"]).arg(target);
            Vec::new()
        };
        self.run_manage_input(&mut command, input, cancel)
    }

    fn run_manage(
        &self,
        command: &mut std::process::Command,
        cancel: &Cancel,
    ) -> Result<(), String> {
        self.run_manage_input(command, Vec::new(), cancel)
    }

    fn run_manage_input(
        &self,
        command: &mut std::process::Command,
        input: Vec<u8>,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let output = process::run(command, input, MANAGE_TIMEOUT, cancel)
            .map_err(|e| failure(e, t!("svn-run-failed")))?;
        check(&output.status, &output.stderr)
    }
}

fn target_arg(root: &Path, path: &Path, allow_root: bool) -> Result<std::ffi::OsString, String> {
    let target = slash(root, path)?;
    let components: Vec<_> = Path::new(&target).components().collect();
    let is_safe = components
        .iter()
        .all(|component| matches!(component, std::path::Component::Normal(_)));
    if !is_safe || (components.is_empty() && !allow_root) {
        return Err(
            "Selected path must be inside the working copy and cannot target its root".to_owned(),
        );
    }
    let mut target = if components.is_empty() {
        std::ffi::OsString::from(".")
    } else {
        target
    };
    // SVN treats a trailing `@` as the escape for a literal path, preventing peg-revision parsing.
    target.push("@");
    Ok(target)
}

fn url_target_arg(url: &str) -> String {
    // SVN's peg syntax also applies to URL targets; a trailing `@` escapes literal at-signs.
    format!("{url}@")
}

fn check(status: &std::process::ExitStatus, stderr: &[u8]) -> Result<(), String> {
    if !status.success() || is_not_a_working_copy(stderr) {
        Err(stderr_message(stderr, t!("svn-run-failed")))
    } else {
        Ok(())
    }
}

fn parse_local_lock_info(xml: &[u8], root: &Path) -> Result<Vec<(PathBuf, String, bool)>, String> {
    let doc = document(xml)?;
    if !doc.root_element().has_tag_name("info") {
        return Err(xml_error());
    }
    let entries: Vec<_> = doc
        .descendants()
        .filter(|entry| entry.has_tag_name("entry"))
        .filter_map(|entry| {
            let path = entry.attribute("path")?;
            let url = child_text(&entry, "url")?;
            let is_local = entry.children().any(|node| node.has_tag_name("lock"));
            Some((root.join(relative(path)), url, is_local))
        })
        .collect();
    if entries.is_empty() {
        Err(xml_error())
    } else {
        Ok(entries)
    }
}

fn parse_remote_locks(xml: &[u8]) -> Result<HashMap<String, (String, String)>, String> {
    let doc = document(xml)?;
    if !doc.root_element().has_tag_name("info")
        || !doc.descendants().any(|entry| entry.has_tag_name("entry"))
    {
        return Err(xml_error());
    }
    let mut locks = HashMap::new();
    for entry in doc
        .descendants()
        .filter(|entry| entry.has_tag_name("entry"))
    {
        let Some(url) = child_text(&entry, "url") else {
            return Err(xml_error());
        };
        let Some(lock) = entry.children().find(|node| node.has_tag_name("lock")) else {
            continue;
        };
        locks.insert(
            url,
            (
                child_text(&lock, "owner").unwrap_or_default(),
                child_text(&lock, "comment").unwrap_or_default(),
            ),
        );
    }
    Ok(locks)
}

fn parse_changelists(xml: &[u8], root: &Path) -> Result<HashMap<PathBuf, String>, String> {
    let doc = document(xml)?;
    if !doc.root_element().has_tag_name("status") {
        return Err(xml_error());
    }
    let mut result = HashMap::new();
    for entry in doc.descendants().filter(|node| node.has_tag_name("entry")) {
        let Some(path) = entry.attribute("path") else {
            continue;
        };
        let name = entry
            .ancestors()
            .find(|node| node.has_tag_name("changelist"))
            .and_then(|node| node.attribute("name"))
            .or_else(|| {
                entry
                    .children()
                    .find(|node| node.has_tag_name("wc-status"))
                    .and_then(|node| node.attribute("changelist"))
            });
        let Some(name) = name else { continue };
        result.insert(root.join(relative(path)), name.to_owned());
    }
    Ok(result)
}

fn parse_properties(xml: &[u8]) -> Result<Vec<SvnProperty>, String> {
    let doc = document(xml)?;
    if !doc.root_element().has_tag_name("properties") {
        return Err(xml_error());
    }
    let mut properties = Vec::new();
    for property in doc
        .descendants()
        .filter(|node| node.has_tag_name("property"))
    {
        if property
            .attribute("encoding")
            .is_some_and(|encoding| encoding.eq_ignore_ascii_case("base64"))
        {
            return Err(
                "Binary Subversion properties are not supported by the text property editor"
                    .to_owned(),
            );
        }
        let name = property.attribute("name").ok_or_else(xml_error)?.to_owned();
        let value = property.text().unwrap_or_default().to_owned();
        properties.push(SvnProperty { name, value });
    }
    Ok(properties)
}

fn document(xml: &[u8]) -> Result<Document<'_>, String> {
    let text = std::str::from_utf8(xml).map_err(|_| xml_error())?;
    Document::parse(text).map_err(|_| xml_error())
}

fn xml_error() -> String {
    t!("svn-status-unreadable").to_owned()
}

fn child_text(node: &Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|child| child.has_tag_name(tag))
        .and_then(|child| child.text())
        .map(str::to_owned)
}

fn relative(path: &str) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(path)
    }
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
