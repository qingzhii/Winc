//! SVN 日志详情与只读历史差异。仓库路径仅用于显示，读取内容始终使用 URL 与数字 peg。

use super::*;
use winc_editor::git::Change;
use winc_editor::svn::{Svn, SvnCommitFile};

impl App {
    pub(super) fn fetch_svn_log_details(&mut self, id: DocumentId, root: PathBuf, oid: String) {
        self.git.log.svn_roots.insert(root.clone());
        // SVN 的提交号是修订版本号的十进制写法，来自单仓库日志：仓库记 `None`，界面沿用视图
        // 的根目录（见 [`winc_editor::git::Commit::key`]）。
        let key = CommitKey {
            repository: None,
            oid: oid.clone(),
        };
        let generation = self
            .log_document(id)
            .and_then(|d| d.log.as_ref())
            .map_or(0, |v| v.generation());
        // 当前状态只属于当前工作副本，不能借给保留着的另一个工作副本的文件历史。
        let status = self
            .svn
            .status
            .clone()
            .filter(|_| self.svn.root.as_ref() == Some(&root));
        let sender = self.git.log.results.0.clone();
        self.spawn_svn(UserEvent::GitLog, move |tool| {
            let cancel = Cancel::default();
            let (message, files, svn_files) = match tool {
                Ok(svn) => {
                    let status = status.or_else(|| svn.status(&root, &cancel).ok());
                    let url = status
                        .as_ref()
                        .and_then(|s| s.url.as_deref())
                        .unwrap_or_default();
                    let repository = status
                        .as_ref()
                        .and_then(|s| s.repository.as_deref())
                        .unwrap_or_default();
                    let metadata = svn.revision_files(&root, url, repository, &oid, &cancel);
                    let (files, metadata) = match metadata {
                        Ok(metadata) => {
                            let mut files = ui_files(&metadata);
                            if let Ok(stats) = svn.diffstat(&root, &oid, &cancel) {
                                let counts: HashMap<&Path, Option<(usize, usize)>> = stats
                                    .iter()
                                    .map(|(path, lines)| (path.as_path(), *lines))
                                    .collect();
                                for (file, metadata) in files.iter_mut().zip(&metadata) {
                                    file.lines = metadata
                                        .local_path
                                        .as_deref()
                                        .and_then(|path| counts.get(path).copied().flatten());
                                }
                            }
                            (Ok(files), Some(metadata))
                        }
                        Err(error) => (Err(error), Some(Vec::new())),
                    };
                    (svn.commit_message(&root, &oid, &cancel), files, metadata)
                }
                Err(error) => (None, Err(error), Some(Vec::new())),
            };
            let base = previous(&oid);
            let _ = sender.send(Loaded::Details {
                doc: id,
                generation,
                key,
                message: message.ok_or_else(|| t!("svn-run-failed").to_owned()),
                files,
                svn_files,
                base,
            });
        });
    }

    pub(super) fn load_svn_log_diff(
        &mut self,
        source: Arc<LogDiffSource>,
        i: usize,
        request: u64,
        title: String,
    ) {
        let sender = self.git.log.results.0.clone();
        self.spawn_svn(UserEvent::GitLog, move |tool| {
            let view = tool.and_then(|svn| prepare_file(&svn, &source, i));
            let _ = sender.send(Loaded::Diff {
                request,
                source,
                file: i,
                title,
                view,
            });
        });
    }

    pub(super) fn pin_svn_details_file(
        files: &mut Vec<CommitFile>,
        svn_files: &mut Option<Vec<SvnCommitFile>>,
        path: &Path,
    ) {
        let at = files
            .iter()
            .position(|file| file.path == *path)
            .or_else(|| {
                files
                    .iter()
                    .position(|file| file.path.file_name() == path.file_name())
            });
        if let Some(at) = at {
            let file = files.remove(at);
            files.insert(0, file);
            if let Some(metadata) = svn_files.as_mut()
                && metadata.len() == files.len()
            {
                let file = metadata.remove(at);
                metadata.insert(0, file);
            }
        }
    }

    /// SVN 详情中的对应元数据；不接受比较结果或其他提交的旧详情。
    pub(super) fn svn_log_file(&self, i: usize) -> Option<&SvnCommitFile> {
        let view = self.log_view()?;
        if view.compare.is_some() {
            return None;
        }
        let details = view
            .details
            .as_ref()
            .filter(|details| Some(details.oid.as_str()) == view.selected_oid())?;
        details.svn_files.as_ref()?.get(i)
    }
}

/// 未映射的仓库路径是相对的显示路径，绝不拼成工作副本中的绝对路径。
fn ui_files(metadata: &[SvnCommitFile]) -> Vec<CommitFile> {
    metadata
        .iter()
        .map(|file| CommitFile {
            path: file
                .local_path
                .clone()
                .unwrap_or_else(|| PathBuf::from(file.repository_path.trim_start_matches('/'))),
            from: None,
            change: file.change,
            lines: None,
        })
        .collect()
}

fn previous(revision: &str) -> Option<String> {
    revision
        .parse::<u64>()
        .ok()?
        .checked_sub(1)
        .map(|n| n.to_string())
}

fn prepare_file(svn: &Svn, source: &LogDiffSource, i: usize) -> Result<Prepared, String> {
    let file = source
        .svn_files
        .as_ref()
        .and_then(|files| files.get(i))
        .ok_or_else(|| t!("svn-run-failed").to_owned())?;
    read_diff(file, &source.new, |url, revision, peg| {
        svn.repository_content(&source.root, url, revision, peg, &Cancel::default())
    })
    .map(|view| Prepared::Diff(Box::new(view)))
}

/// 只有明确的新增、删除使某一侧为空；读取错误必须原样传播。
fn read_diff(
    file: &SvnCommitFile,
    revision: &str,
    mut read: impl FnMut(&str, &str, &str) -> Result<Vec<u8>, String>,
) -> Result<DiffView, String> {
    if file.is_dir {
        return Err(t!(
            "svn-log-directory",
            path = file.repository_path.as_str()
        ));
    }
    let old = previous(revision)
        .ok_or_else(|| t!("svn-log-invalid-revision-number", revision = revision))?;
    let url = file.repository_url.as_deref().ok_or_else(|| {
        t!(
            "svn-log-url-unavailable",
            path = file.repository_path.as_str()
        )
    })?;
    let peg = if file.change == Change::Deleted {
        old.as_str()
    } else {
        revision
    };
    let name = file.repository_path.rsplit('/').next().unwrap_or_default();
    let mut text = |revision: &str| {
        let bytes = read(url, revision, peg)?;
        file_diff::checked_text(&bytes, name)
    };
    let before = if file.change == Change::Added {
        None
    } else {
        Some(text(&old)?)
    };
    let after = if file.change == Change::Deleted {
        None
    } else {
        Some(text(revision)?)
    };
    let language = winc_syntax::detect(name);
    let side = |revision: &str, text: &Option<String>| {
        let title = if text.is_some() {
            format!("r{revision}")
        } else {
            t!(
                "git-diff-side-commit-missing",
                commit = format!("r{revision}")
            )
        };
        DiffSide::new(title, text.as_deref().unwrap_or_default(), None, language)
            .with_missing(text.is_none())
    };
    let mut view = DiffView::new(side(&old, &before), side(revision, &after));
    view.snapshot_path = file.local_path.clone();
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(change: Change, local_path: Option<PathBuf>, is_dir: bool) -> SvnCommitFile {
        SvnCommitFile {
            repository_path: "/branches/other/a.txt".to_owned(),
            local_path,
            repository_url: Some("https://example.test/repo/branches/other/a.txt".to_owned()),
            change,
            is_dir,
        }
    }

    #[test]
    fn svn_revision_diff_uses_read_only_contents_and_change_specific_missing_sides() {
        let mapped_path = PathBuf::from("/wc/a.txt");
        let modified = record(Change::Modified, Some(mapped_path.clone()), false);
        let mut calls = Vec::new();
        let view = read_diff(&modified, "42", |url, revision, peg| {
            calls.push((url.to_owned(), revision.to_owned(), peg.to_owned()));
            Ok(if revision == "41" {
                b"old\n".to_vec()
            } else {
                b"new\n".to_vec()
            })
        })
        .unwrap();
        assert_eq!(view.side(0).text.to_string(), "old\n");
        assert_eq!(view.side(1).text.to_string(), "new\n");
        assert!(view.side(0).blame.is_none() && view.side(1).blame.is_none());
        assert_eq!(view.snapshot_path, Some(mapped_path));
        assert_eq!(
            calls
                .iter()
                .map(|c| (c.1.as_str(), c.2.as_str()))
                .collect::<Vec<_>>(),
            [("41", "42"), ("42", "42")]
        );

        let added = record(Change::Added, None, false);
        let mut added_calls = Vec::new();
        let view = read_diff(&added, "42", |_, revision, peg| {
            added_calls.push((revision.to_owned(), peg.to_owned()));
            Ok(b"new\n".to_vec())
        })
        .unwrap();
        assert!(view.side(0).missing);
        assert_eq!(view.side(1).text.to_string(), "new\n");
        assert_eq!(view.snapshot_path, None);
        assert_eq!(added_calls, [("42".to_owned(), "42".to_owned())]);

        let deleted = record(Change::Deleted, None, false);
        let mut deleted_calls = Vec::new();
        let view = read_diff(&deleted, "42", |_, revision, peg| {
            deleted_calls.push((revision.to_owned(), peg.to_owned()));
            assert_eq!(revision, "41");
            assert_eq!(peg, "41");
            Ok(b"old\n".to_vec())
        })
        .unwrap();
        assert_eq!(view.side(0).text.to_string(), "old\n");
        assert!(view.side(1).missing);
        assert_eq!(deleted_calls, [("41".to_owned(), "41".to_owned())]);
    }

    #[test]
    fn svn_unmapped_paths_are_display_only_and_failures_and_directories_are_not_absent() {
        let unmapped = record(Change::Modified, None, false);
        let mut calls = 0;
        let error = read_diff(&unmapped, "42", |_, _, _| {
            calls += 1;
            Err("repository offline".to_owned())
        })
        .unwrap_err();
        assert_eq!(error, "repository offline");
        assert_eq!(calls, 1);

        let directory = record(Change::Modified, None, true);
        let mut calls = 0;
        let error = read_diff(&directory, "42", |_, _, _| {
            calls += 1;
            Ok(Vec::new())
        })
        .unwrap_err();
        assert_eq!(
            error,
            t!(
                "svn-log-directory",
                path = directory.repository_path.as_str()
            )
        );
        assert_eq!(calls, 0);

        let files = ui_files(&[unmapped]);
        assert_eq!(files[0].path, PathBuf::from("branches/other/a.txt"));
        assert!(!files[0].path.is_absolute());
    }

    #[test]
    fn svn_history_validation_errors_are_localized_before_reading_contents() {
        let mut file = record(Change::Modified, None, false);
        let error = read_diff(&file, "0", |_, _, _| {
            panic!("must not read invalid revision")
        })
        .unwrap_err();
        assert_eq!(error, t!("svn-log-invalid-revision-number", revision = "0"));

        file.repository_url = None;
        let error =
            read_diff(&file, "42", |_, _, _| panic!("must not read without a URL")).unwrap_err();
        assert_eq!(
            error,
            t!(
                "svn-log-url-unavailable",
                path = file.repository_path.as_str()
            )
        );
    }

    #[test]
    fn pinning_a_file_history_row_keeps_svn_metadata_aligned() {
        let mut files = vec![
            CommitFile {
                path: "first.txt".into(),
                from: None,
                change: Change::Added,
                lines: None,
            },
            CommitFile {
                path: "target.txt".into(),
                from: None,
                change: Change::Modified,
                lines: None,
            },
        ];
        let target = record(Change::Modified, None, false);
        let other = SvnCommitFile {
            repository_path: "/branches/other/first.txt".into(),
            change: Change::Added,
            ..target.clone()
        };
        let mut metadata = Some(vec![other, target]);
        App::pin_svn_details_file(&mut files, &mut metadata, Path::new("/wc/target.txt"));
        assert_eq!(files[0].path, PathBuf::from("target.txt"));
        assert_eq!(
            metadata.unwrap()[0].repository_path,
            "/branches/other/a.txt"
        );
    }
}
