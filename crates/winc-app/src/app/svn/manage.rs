//! On-demand SVN inspection and safe incoming-update preview UI.
//!
//! The command palette exposes these actions; work is performed off the UI thread and all writes
//! are routed through the normal SVN operation gate.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use winc_editor::format::Cancel;
use winc_editor::svn::{IncomingChanges, Svn, SvnLock, SvnProperty};
use winc_i18n::t;

use crate::app::git::form::FormKind;
use crate::app::{App, NoticeKind, TextField, UserEvent};
use crate::layout::DialogPart;

type ManageResult = Arc<Mutex<Option<(PathBuf, u64, Result<String, String>)>>>;
type IncomingResult = Arc<Mutex<Option<(PathBuf, u64, IncomingChanges)>>>;
type ChangelistOutcome = Result<(String, HashSet<PathBuf>), String>;
type ChangelistValue = (PathBuf, u64, ChangelistOutcome);
type ChangelistResult = Arc<Mutex<Option<ChangelistValue>>>;
type PropertyEditResult =
    Arc<Mutex<Option<(PathBuf, u64, PathBuf, String, Result<String, String>)>>>;

fn publish_latest<T>(
    slot: &Mutex<Option<T>>,
    request: u64,
    current_request: impl Fn(&T) -> u64,
    value: T,
) {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if slot
        .as_ref()
        .is_none_or(|current| current_request(current) <= request)
    {
        *slot = Some(value);
    }
}

#[cfg(test)]
mod tests {
    use super::publish_latest;
    use std::sync::Mutex;

    #[test]
    fn older_completion_does_not_replace_a_newer_mailbox_value() {
        let slot = Mutex::new(None);
        publish_latest(&slot, 2, |(request, _): &(u64, &str)| *request, (2, "new"));
        publish_latest(&slot, 1, |(request, _): &(u64, &str)| *request, (1, "old"));
        assert_eq!(*slot.lock().unwrap(), Some((2, "new")));
    }
}

#[derive(Default)]
pub(crate) struct SvnManageState {
    request: u64,
    result: ManageResult,
    incoming: IncomingResult,
    changelist: ChangelistResult,
    property_edit: PropertyEditResult,
}

impl SvnManageState {
    pub(crate) fn clear(&mut self) {
        self.request = self.request.wrapping_add(1);
        *self.result.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *self.incoming.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *self
            .changelist
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        *self
            .property_edit
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl App {
    fn svn_manage_path(&self) -> Option<PathBuf> {
        let root = self.svn.root.as_deref()?;
        let path = self.svn.commit.selected.as_deref()?;
        (path.starts_with(root) && path != root).then(|| path.to_path_buf())
    }

    fn svn_manage_read(
        &mut self,
        work: impl FnOnce(&Svn, &Path, &Cancel) -> Result<String, String> + Send + 'static,
    ) {
        if self.svn.operating || self.svn.commit.running {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        self.svn.manage.request = self.svn.manage.request.wrapping_add(1);
        let request = self.svn.manage.request;
        let result = Arc::clone(&self.svn.manage.result);
        self.spawn_svn(UserEvent::SvnStatus, move |tool| {
            let cancel = Cancel::default();
            let outcome = tool.and_then(|svn| work(&svn, &root, &cancel));
            publish_latest(
                &result,
                request,
                |(_, current, _): &(PathBuf, u64, Result<String, String>)| *current,
                (root, request, outcome),
            );
        });
    }

    pub(crate) fn svn_manage_poll(&mut self) {
        let property_edit = if self.overlays.form_dialog.is_none()
            && !self.svn.operating
            && !self.svn.commit.running
        {
            self.svn
                .manage
                .property_edit
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        } else {
            None
        };
        if let Some((root, request, path, name, result)) = property_edit
            && self.svn.root.as_deref() == Some(root.as_path())
            && self.svn.manage.request == request
            && path.starts_with(&root)
        {
            match result {
                Ok(value) => {
                    let mut field = TextField::multiline();
                    field.set_text(&value);
                    self.show_form_dialog(
                        FormKind::SvnPropertyValue { root, path, name },
                        field,
                        DialogPart::Branch,
                    );
                }
                Err(error) => self.notify(NoticeKind::Error, error),
            }
        }
        let changelist = self
            .svn
            .manage
            .changelist
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some((root, request, result)) = changelist
            && self.svn.root.as_deref() == Some(root.as_path())
            && self.svn.manage.request == request
        {
            match result {
                Ok((name, paths)) => {
                    self.svn.commit.changelist_filter = Some((name.clone(), paths));
                    self.panels.sidebar.view = crate::layout::SidebarView::Commit;
                    self.focus = crate::app::Focus::CommitList;
                    self.notify(
                        NoticeKind::Info,
                        t!("svn-changelist-filter-active", name = name),
                    );
                    self.request_redraw();
                }
                Err(error) => self.notify(NoticeKind::Error, error),
            }
        }
        let result = self
            .svn
            .manage
            .result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some((root, request, result)) = result else {
            return;
        };
        if self.svn.root.as_deref() != Some(root.as_path()) || self.svn.manage.request != request {
            return;
        }
        match result {
            Ok(text) => {
                let incoming = self
                    .svn
                    .manage
                    .incoming
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                if let Some((_, incoming_request, changes)) =
                    incoming.filter(|(incoming_root, incoming_request, _)| {
                        incoming_root == &root && *incoming_request == request
                    })
                {
                    let selected = changes
                        .entries
                        .iter()
                        .map(|entry| entry.path.clone())
                        .collect();
                    self.show_form_dialog(
                        FormKind::SvnIncoming {
                            changes,
                            selected,
                            request: incoming_request,
                            offset: 0,
                        },
                        TextField::default(),
                        DialogPart::Confirm,
                    );
                } else {
                    self.svn_show_manage_output(&text);
                }
            }
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    fn svn_show_manage_output(&mut self, text: &str) {
        self.editor.show_output(t!("svn-manage-output-title"), text);
        self.focus = crate::app::Focus::Editor;
        self.relayout();
        self.ensure_caret_visible();
        self.request_redraw();
    }

    /// Compare local status with repository status. External working copies are excluded by SVN.
    pub(crate) fn svn_check_incoming(&mut self) {
        if self.svn.operating || self.svn.commit.running {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        self.svn.manage.request = self.svn.manage.request.wrapping_add(1);
        let request = self.svn.manage.request;
        *self
            .svn
            .manage
            .incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let incoming = Arc::clone(&self.svn.manage.incoming);
        let result = Arc::clone(&self.svn.manage.result);
        self.spawn_svn(UserEvent::SvnStatus, move |tool| {
            let cancel = Cancel::default();
            match tool.and_then(|svn| svn.incoming(&root, &cancel)) {
                Ok(changes) => {
                    let text = format_incoming(&changes);
                    publish_latest(
                        &incoming,
                        request,
                        |(_, current, _): &(PathBuf, u64, IncomingChanges)| *current,
                        (root.clone(), request, changes),
                    );
                    publish_latest(
                        &result,
                        request,
                        |(_, current, _): &(PathBuf, u64, Result<String, String>)| *current,
                        (root, request, Ok(text)),
                    );
                }
                Err(error) => publish_latest(
                    &result,
                    request,
                    |(_, current, _): &(PathBuf, u64, Result<String, String>)| *current,
                    (root, request, Err(error)),
                ),
            }
        });
    }

    /// Confirm a preview before updating every path shown in it, pinned to the preview revision.
    pub(crate) fn svn_update_incoming(&mut self) {
        let preview = self
            .svn
            .manage
            .incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some((root, request, changes)) = preview else {
            return;
        };
        if self.svn.root.as_deref() != Some(root.as_path()) || self.svn.manage.request != request {
            return;
        }
        let selected = self
            .overlays
            .form_dialog
            .as_ref()
            .and_then(|dialog| match &dialog.kind {
                FormKind::SvnIncoming {
                    selected,
                    request: form_request,
                    ..
                } if *form_request == request => Some(selected.clone()),
                _ => None,
            });
        let paths = selected.unwrap_or_else(|| {
            changes
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect()
        });
        if paths.is_empty() {
            self.flash(t!("svn-commit-no-paths"));
            return;
        }
        let revision = changes.revision.clone();
        self.svn_confirm_incoming_update(root, request, paths, revision);
    }

    pub(crate) fn svn_confirm_incoming_update(
        &mut self,
        root: PathBuf,
        request: u64,
        paths: Vec<PathBuf>,
        revision: Option<String>,
    ) {
        if self.svn.root.as_deref() != Some(root.as_path())
            || self.svn.manage.request != request
            || paths.is_empty()
        {
            return;
        }
        let detail = t!(
            "svn-incoming-update-confirm-detail",
            count = paths.len(),
            revision = revision.as_deref().unwrap_or("HEAD")
        );
        self.show_confirm(
            t!("svn-incoming-update-confirm-title"),
            &detail,
            t!("svn-incoming-update-button"),
            move |confirmed| {
                confirmed.then(|| {
                    UserEvent::SvnIncomingUpdate(
                        root.clone(),
                        request,
                        paths.clone(),
                        revision.clone(),
                    )
                })
            },
        );
    }

    pub(crate) fn svn_run_incoming_update(
        &mut self,
        root: PathBuf,
        request: u64,
        paths: Vec<PathBuf>,
        revision: Option<String>,
    ) {
        if self.svn.root.as_deref() != Some(root.as_path())
            || self.svn.manage.request != request
            || self.svn.operating
            || self.svn.commit.running
        {
            return;
        }
        self.svn.operating = true;
        self.svn.operating_update = Some(true);
        let sender = self.svn.operations.0.clone();
        self.spawn_svn(UserEvent::SvnOperation, move |tool| {
            let cancel = Cancel::default();
            let result =
                tool.and_then(|svn| svn.update_paths(&root, &paths, revision.as_deref(), &cancel));
            let _ = sender.send(super::Operation::Updated(result));
        });
    }

    pub(crate) fn svn_show_diagnostics(&mut self) {
        self.svn_manage_read(|svn, root, cancel| {
            let diagnostic = svn.diagnose(root, cancel);
            Ok(format_diagnostics(&diagnostic))
        });
    }

    pub(crate) fn svn_show_locks(&mut self) {
        let Some(path) = self.svn_manage_path() else {
            return;
        };
        self.svn_manage_read(move |svn, root, cancel| {
            let locks = svn.locks(root, std::slice::from_ref(&path), cancel)?;
            Ok(format_locks(&locks))
        });
    }

    pub(crate) fn svn_show_changelists(&mut self) {
        self.svn_manage_read(|svn, root, cancel| {
            let lists = svn.changelists(root, cancel)?;
            let mut rows: Vec<_> = lists.into_iter().collect();
            rows.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            if rows.is_empty() {
                return Ok(t!("svn-changelists-empty").to_owned());
            }
            Ok(rows
                .into_iter()
                .map(|(path, name)| {
                    format!("{name}\t{}", winc_editor::display_path(&path, Some(root)))
                })
                .collect::<Vec<_>>()
                .join("\n"))
        });
    }

    /// Filter the commit panel to the changelist containing the selected path.
    pub(crate) fn svn_commit_selected_changelist(&mut self) {
        if self.svn.operating || self.svn.commit.running {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        let Some(selected) = self.svn.commit.selected.clone() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        if !selected.starts_with(&root) || selected == root {
            return;
        }
        self.svn.manage.request = self.svn.manage.request.wrapping_add(1);
        let request = self.svn.manage.request;
        let result = Arc::clone(&self.svn.manage.changelist);
        self.spawn_svn(UserEvent::SvnStatus, move |tool| {
            let cancel = Cancel::default();
            let outcome = tool.and_then(|svn| {
                let lists = svn.changelists(&root, &cancel)?;
                let name = lists
                    .get(&selected)
                    .cloned()
                    .ok_or_else(|| t!("svn-path-not-in-changelist").to_owned())?;
                let paths = lists
                    .into_iter()
                    .filter_map(|(path, group)| (group == name).then_some(path))
                    .collect::<HashSet<_>>();
                Ok((name, paths))
            });
            publish_latest(
                &result,
                request,
                |(_, current, _): &ChangelistValue| *current,
                (root, request, outcome),
            );
        });
    }

    pub(crate) fn svn_clear_changelist_filter(&mut self) {
        self.svn.commit.changelist_filter = None;
        self.request_redraw();
    }

    pub(crate) fn svn_show_properties(&mut self) {
        let Some(path) = self.svn_manage_path() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        self.svn_manage_read(move |svn, root, cancel| {
            let properties = svn.properties(root, &path, cancel)?;
            Ok(format_properties(&properties))
        });
    }

    pub(crate) fn svn_property_prompt(&mut self, delete: bool) {
        let Some(path) = self.svn_manage_path() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        self.open_prompt(
            crate::app::PromptKind::SvnPropertyName { path, delete },
            crate::app::TextField::default(),
        );
    }

    pub(crate) fn svn_open_property_value(&mut self, path: PathBuf, name: String) {
        if self.svn.operating || self.svn.commit.running {
            return;
        }
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        if !path.starts_with(&root) || path == root {
            return;
        }
        self.svn.manage.request = self.svn.manage.request.wrapping_add(1);
        let request = self.svn.manage.request;
        let result = Arc::clone(&self.svn.manage.property_edit);
        self.spawn_svn(UserEvent::SvnStatus, move |tool| {
            let cancel = Cancel::default();
            let outcome = tool.and_then(|svn| {
                let properties = svn.properties(&root, &path, &cancel)?;
                Ok(properties
                    .into_iter()
                    .find(|property| property.name == name)
                    .map_or_else(String::new, |property| property.value))
            });
            publish_latest(
                &result,
                request,
                |(_, current, _, _, _): &(
                    PathBuf,
                    u64,
                    PathBuf,
                    String,
                    Result<String, String>,
                )| { *current },
                (root, request, path, name, outcome),
            );
        });
    }

    pub(crate) fn svn_set_property(
        &mut self,
        root: PathBuf,
        path: PathBuf,
        name: String,
        value: String,
    ) {
        if self.svn.operating
            || self.svn.commit.running
            || self.svn.root.as_deref() != Some(root.as_path())
            || !path.starts_with(&root)
            || path == root
            || name.is_empty()
        {
            return;
        }
        if let Some(dialog) = &mut self.overlays.form_dialog {
            if !matches!(dialog.kind, FormKind::SvnPropertyValue { .. }) {
                return;
            }
            dialog.running = Some(0);
        } else {
            return;
        }
        self.svn_run_paths(vec![path], move |svn, root, paths, cancel| {
            super::Operation::Managed(svn.set_property(
                root,
                &paths[0],
                &name,
                Some(&value),
                cancel,
            ))
        });
    }

    pub(crate) fn svn_delete_property_ask(&mut self, path: PathBuf, name: String) {
        let Some(root) = self.svn.root.clone() else {
            return;
        };
        if !path.starts_with(&root) {
            return;
        }
        let detail = t!("svn-property-delete-confirm-detail", name = name.as_str());
        self.show_confirm(
            &t!("svn-property-delete-confirm-title", name = name.as_str()),
            &detail,
            t!("svn-property-delete-button"),
            move |yes| {
                yes.then(|| UserEvent::SvnDeleteProperty(root.clone(), path.clone(), name.clone()))
            },
        );
    }

    pub(crate) fn svn_run_delete_property(&mut self, root: PathBuf, path: PathBuf, name: String) {
        if self.svn.root.as_deref() != Some(root.as_path()) || !path.starts_with(&root) {
            return;
        }
        self.svn_run_paths(vec![path], move |svn, root, paths, cancel| {
            super::Operation::Managed(svn.set_property(root, &paths[0], &name, None, cancel))
        });
    }

    pub(crate) fn svn_show_conflicts(&mut self) {
        let Some(status) = self.svn.status.as_ref() else {
            return;
        };
        let first = status
            .text_conflicts
            .iter()
            .chain(status.property_conflicts.iter())
            .chain(status.tree_conflicts.iter())
            .next()
            .cloned();
        if first.is_none() {
            self.flash(t!("svn-no-conflicts"));
            return;
        }
        self.panels.sidebar.view = crate::layout::SidebarView::Commit;
        self.svn.commit.selected = first;
        self.focus = crate::app::Focus::CommitList;
        self.request_redraw();
    }

    fn svn_selected_manage_paths(&self) -> Option<Vec<PathBuf>> {
        let root = self.svn.root.as_deref()?;
        let path = self.svn.commit.selected.as_deref()?;
        (path.starts_with(root) && path != root).then(|| vec![path.to_path_buf()])
    }

    pub(crate) fn svn_assign_changelist_prompt(&mut self) {
        let Some(paths) = self.svn_selected_manage_paths() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        self.open_prompt(
            crate::app::PromptKind::SvnChangelist(paths),
            crate::app::TextField::default(),
        );
    }

    pub(crate) fn svn_remove_changelist(&mut self) {
        let Some(paths) = self.svn_selected_manage_paths() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        self.svn.commit.changelist_filter = None;
        self.svn_run_paths(paths, |svn, root, paths, cancel| {
            super::Operation::Managed(svn.set_changelist(root, paths, None, cancel))
        });
    }

    pub(crate) fn svn_set_changelist(&mut self, paths: Vec<PathBuf>, name: String) {
        if name.is_empty() || name.starts_with('-') || name.contains(char::is_whitespace) {
            return;
        }
        self.svn.commit.changelist_filter = None;
        self.svn_run_paths(paths, move |svn, root, paths, cancel| {
            super::Operation::Managed(svn.set_changelist(root, paths, Some(&name), cancel))
        });
    }

    pub(crate) fn svn_lock_selected(&mut self) {
        let Some(paths) = self.svn_selected_manage_paths() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        self.open_prompt(
            crate::app::PromptKind::SvnLockComment(paths),
            crate::app::TextField::default(),
        );
    }

    pub(crate) fn svn_lock_paths(&mut self, paths: Vec<PathBuf>, comment: String) {
        self.svn_run_paths(paths, move |svn, root, paths, cancel| {
            super::Operation::Managed(svn.lock(root, paths, &comment, cancel))
        });
    }

    pub(crate) fn svn_unlock_selected(&mut self, force: bool) {
        let Some(paths) = self.svn_selected_manage_paths() else {
            self.flash(t!("svn-select-file-first"));
            return;
        };
        if force {
            let detail = t!("svn-unlock-force-confirm-detail");
            self.show_confirm(
                t!("svn-unlock-force-confirm-title"),
                detail,
                t!("svn-unlock-force-button"),
                move |yes| yes.then(|| UserEvent::SvnUnlock(paths.clone(), true)),
            );
        } else {
            self.svn_run_unlock(paths, false);
        }
    }

    pub(crate) fn svn_run_unlock(&mut self, paths: Vec<PathBuf>, force: bool) {
        self.svn_run_paths(paths, move |svn, root, paths, cancel| {
            super::Operation::Managed(svn.unlock(root, paths, force, cancel))
        });
    }
}

fn format_incoming(changes: &IncomingChanges) -> String {
    if changes.entries.is_empty() {
        return t!("svn-incoming-empty").to_owned();
    }
    let mut output = t!(
        "svn-incoming-preview-heading",
        revision = changes.revision.as_deref().unwrap_or("?")
    );
    output.push('\n');
    for entry in &changes.entries {
        let local = entry
            .local
            .map(|change| format!("{:?}", change))
            .unwrap_or_else(|| "—".into());
        let remote = entry
            .remote
            .map(|change| format!("{:?}", change))
            .unwrap_or_else(|| "—".into());
        let conflict = if entry.potential_conflict {
            t!("svn-incoming-potential-conflict")
        } else {
            ""
        };
        output.push_str(&format!(
            "{local:>10}  {remote:>10}  {conflict}  {}\n",
            entry.path.display()
        ));
    }
    output
}

fn format_diagnostics(d: &winc_editor::svn::SvnDiagnostics) -> String {
    let mut lines = vec![
        format!("{}\t{}", t!("svn-diagnostics-tool"), d.program.display()),
        format!(
            "{}\t{}",
            t!("svn-diagnostics-version"),
            d.version.as_deref().unwrap_or("—")
        ),
        format!(
            "{}\t{}",
            t!("svn-diagnostics-url"),
            d.url.as_deref().unwrap_or("—")
        ),
        format!(
            "{}\t{}",
            t!("svn-diagnostics-repository"),
            d.repository.as_deref().unwrap_or("—")
        ),
        format!(
            "{}\t{}",
            t!("svn-diagnostics-revision"),
            d.revision.as_deref().unwrap_or("—")
        ),
    ];
    if let Some(problem) = &d.problem {
        lines.push(format!(
            "{}: {}\n{}",
            diagnostic_kind(&problem.kind),
            t!("svn-diagnostics-problem"),
            problem.message
        ));
    }
    lines.join("\n")
}

fn diagnostic_kind(kind: &winc_editor::svn::SvnProblemKind) -> &'static str {
    use winc_editor::svn::SvnProblemKind::*;
    match kind {
        Authentication => t!("svn-diagnostics-authentication"),
        Certificate => t!("svn-diagnostics-certificate"),
        Proxy => t!("svn-diagnostics-proxy"),
        Connection => t!("svn-diagnostics-connection"),
        WorkingCopyLocked => t!("svn-diagnostics-locked"),
        NotWorkingCopy => t!("svn-diagnostics-not-working-copy"),
        Other => t!("svn-diagnostics-other"),
    }
}

fn format_locks(locks: &[SvnLock]) -> String {
    if locks.is_empty() {
        return t!("svn-locks-empty").to_owned();
    }
    locks
        .iter()
        .map(|lock| {
            format!(
                "{}\t{}\t{}\t{}",
                if lock.is_local {
                    t!("svn-lock-local")
                } else {
                    t!("svn-lock-remote")
                },
                lock.owner,
                lock.comment,
                lock.path.display()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_properties(properties: &[SvnProperty]) -> String {
    if properties.is_empty() {
        return t!("svn-properties-empty").to_owned();
    }
    properties
        .iter()
        .map(|property| format!("{}\n{}", property.name, property.value))
        .collect::<Vec<_>>()
        .join("\n\n")
}
