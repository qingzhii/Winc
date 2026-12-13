//! SVN management dialog regressions: selectable incoming previews and property prompt flow.

use super::*;
use crate::app::PromptKind;
use crate::app::git::form::FormKind;
use crate::layout::{DialogPart, Setting};
use winc_editor::git::{Change, Entry};
use winc_editor::svn::{IncomingChanges, IncomingEntry, SvnStatus};

fn svn_manage_app(name: &str) -> (App, PathBuf) {
    let dir = sample_folder(name);
    std::fs::create_dir_all(dir.join(".svn")).unwrap();
    let mut app = app_with(&dir, false);
    app.config.svn_path = Some("winc-snapshot-no-svn".into());
    app.settings_toggle(Setting::SvnModule);
    app.svn.tool.forget();
    let root = app.svn.root.clone().unwrap();
    app.svn.status = Some(SvnStatus {
        revision: Some("120".into()),
        ..SvnStatus::default()
    });
    (app, root)
}

#[test]
fn changelist_filter_shows_and_commits_only_the_selected_group() {
    let (mut app, root) = svn_manage_app("svn-manage-changelist-filter");
    let alpha = root.join("alpha.txt");
    let beta = root.join("beta.txt");
    let entries = vec![
        Entry {
            path: alpha.clone(),
            from: None,
            staged: None,
            unstaged: Some(Change::Modified),
            is_dir: false,
        },
        Entry {
            path: beta.clone(),
            from: None,
            staged: None,
            unstaged: Some(Change::Added),
            is_dir: false,
        },
    ];
    let status = SvnStatus {
        entries,
        ..SvnStatus::default()
    };
    app.svn.status = Some(status.clone());
    app.svn.commit.changelist_filter = Some(("alpha".into(), [alpha.clone()].into()));
    let (conflicts, changed, unversioned) = app.svn_commit_rows();
    assert!(conflicts.is_empty() && unversioned.is_empty());
    let visible: Vec<_> = changed
        .iter()
        .filter_map(|row| match row {
            crate::app::svn::commit::SvnCommitRow::File { index, .. } => {
                Some(status.entries[*index].path.clone())
            }
            crate::app::svn::commit::SvnCommitRow::Dir { .. } => None,
        })
        .collect();
    assert_eq!(visible.as_slice(), std::slice::from_ref(&alpha));
    assert_eq!(app.svn.commit.picked_files(&status), [alpha]);
    app.svn_clear_changelist_filter();
    assert_eq!(app.svn.commit.picked_files(&status).len(), 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn incoming_preview_rows_toggle_stable_paths_before_update() {
    let (mut app, root) = svn_manage_app("svn-manage-incoming");
    let paths = [root.join("a.txt"), root.join("b.txt")];
    let changes = IncomingChanges {
        revision: Some("125".into()),
        entries: paths
            .iter()
            .enumerate()
            .map(|(i, path)| IncomingEntry {
                path: path.clone(),
                local: (i == 0).then_some(Change::Modified),
                remote: Some(Change::Modified),
                potential_conflict: i == 0,
            })
            .collect(),
    };
    app.show_form_dialog(
        FormKind::SvnIncoming {
            changes,
            selected: paths.to_vec(),
            request: 7,
            offset: 0,
        },
        TextField::default(),
        DialogPart::Confirm,
    );
    paint(&mut app);
    let row = app.dialog_layout().values[0];
    app.click_form_dialog(row.x + 2.0, row.y + row.h / 2.0);
    let Some(FormKind::SvnIncoming {
        selected, request, ..
    }) = app.overlays.form_dialog.as_ref().map(|dialog| &dialog.kind)
    else {
        panic!("incoming preview form should remain open after toggling a row");
    };
    assert_eq!(*request, 7);
    assert_eq!(selected, &vec![paths[1].clone()]);
    assert!(
        app.form_plan(app.overlays.form_dialog.as_ref().unwrap())
            .enabled
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn property_add_edit_prompts_capture_the_selected_working_copy_path() {
    let (mut app, root) = svn_manage_app("svn-manage-properties");
    let path = root.join("a.txt");
    app.svn.commit.selected = Some(path.clone());
    app.svn_property_prompt(false);
    assert!(
        matches!(app.bars.prompt_kind, PromptKind::SvnPropertyName { path: ref captured, delete: false } if captured == &path)
    );
    app.bars
        .goto_input
        .as_mut()
        .unwrap()
        .set_text("svn:needs-lock");
    app.submit_prompt();
    assert!(matches!(app.bars.prompt_kind, PromptKind::GoTo));

    let mut value = TextField::multiline();
    value.set_text("existing\nvalue");
    app.show_form_dialog(
        FormKind::SvnPropertyValue {
            root: root.clone(),
            path: path.clone(),
            name: "svn:needs-lock".into(),
        },
        value,
        DialogPart::Branch,
    );
    let dialog = app.overlays.form_dialog.as_ref().unwrap();
    assert_eq!(dialog.name.text(), "existing\nvalue");
    assert!(dialog.kind.view().unwrap().title.contains("svn:needs-lock"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn incoming_preview_pages_through_paths_and_cancel_closes_without_updating() {
    let (mut app, root) = svn_manage_app("svn-manage-incoming-pages");
    let entries: Vec<_> = (0..9)
        .map(|index| IncomingEntry {
            path: root.join(format!("file-{index}.txt")),
            local: None,
            remote: Some(Change::Modified),
            potential_conflict: false,
        })
        .collect();
    let paths = entries.iter().map(|entry| entry.path.clone()).collect();
    app.show_form_dialog(
        FormKind::SvnIncoming {
            changes: IncomingChanges {
                revision: Some("125".into()),
                entries,
            },
            selected: paths,
            request: 11,
            offset: 0,
        },
        TextField::default(),
        DialogPart::Confirm,
    );
    paint(&mut app);
    assert_eq!(app.dialog_layout().values.len(), 8);
    let page = app.dialog_layout().message;
    app.click_form_dialog(page.x + 2.0, page.y + page.h / 2.0);
    let dialog = app.overlays.form_dialog.as_ref().unwrap();
    assert!(matches!(
        &dialog.kind,
        FormKind::SvnIncoming { offset: 8, .. }
    ));
    assert_eq!(app.dialog_layout().values.len(), 1);
    let cancel = app.dialog_layout().cancel;
    app.click_form_dialog(cancel.x + cancel.w / 2.0, cancel.y + cancel.h / 2.0);
    assert!(app.overlays.form_dialog.is_none());
    assert!(
        !app.svn.operating,
        "closing a preview must never run update"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn incoming_update_rejects_a_preview_from_a_stale_root_or_request() {
    let (mut app, root) = svn_manage_app("svn-manage-stale-preview");
    app.svn_run_incoming_update(
        root.clone(),
        1,
        vec![root.join("file.txt")],
        Some("125".into()),
    );
    assert!(!app.svn.operating);
    let other_root = root.join("other");
    app.svn.root = Some(other_root);
    app.svn_run_incoming_update(
        root.clone(),
        2,
        vec![root.join("file.txt")],
        Some("125".into()),
    );
    assert!(!app.svn.operating);
    let _ = std::fs::remove_dir_all(root);
}
