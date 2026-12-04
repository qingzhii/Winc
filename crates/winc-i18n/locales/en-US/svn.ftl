## SVN command line: locating, running and reading results

svn-unavailable-not-installed = SVN (Subversion) not found. Install the svn command-line tools or set the SVN program in settings
svn-unavailable-not-found = The configured SVN program “{ $program }” was not found. Check the SVN program in settings
svn-version-too-old = svn { $version } is too old; some operations require { $minimum } or later
svn-status-unreadable = Could not read the output of svn status
svn-run-failed = SVN failed to run
svn-run-spawn-failed = Could not run SVN ({ $error })

## Status and commit

svn-update-failed = Update failed
svn-update-done = Updated to r{ $revision }
svn-diff-side-base = BASE · r{$revision}
svn-diff-base-unreadable = Could not read “{$name}” as of BASE: {$error}
svn-go-to-invalid = Enter a revision number, such as r123 or 123
svn-selection-history-unsupported = History of selected lines is not supported in SVN working copies yet
## Commit view and file operations

svn-group-conflicted = Conflicted
svn-group-changed = Changed
svn-group-unversioned = Not under version control
svn-no-changes = The working copy has no uncommitted changes
svn-more-rows = { $count } more files not shown (list scrolling comes in a later version)
svn-commit-button = Commit
svn-committed = Committed
svn-committing = Committing…
svn-updating = Updating…
svn-last-committed = Committed r{ $revision }
svn-view = View
svn-undo = Undo
svn-undo-confirm-title = Undo r{ $revision }?
svn-undo-confirm-detail = The changes of that commit (“{ $subject }”) will be reverse-merged into the working copy; review them and commit locally.
svn-undone = r{ $revision } undone; the changes are left in the working copy for review
svn-update = Update
svn-cleanup = Clean up
svn-add = Add to version control
svn-delete = Mark for deletion
svn-revert = Revert changes
svn-revert-confirm-title = Revert “{ $name }”?
svn-revert-confirm-detail = Changes since the last commit will be discarded and cannot be recovered
svn-delete-confirm-title = Delete “{ $name }”?
svn-delete-confirm-detail = The file will be deleted from disk and marked as a pending deletion
svn-commit-empty-message = Enter a commit message first
svn-commit-no-paths = Select files to commit first
svn-reverted = Changes reverted
svn-added = Added to version control
svn-deleted = Marked for deletion
svn-heading-revision = r{ $revision }
svn-resolve-mine = Mine
svn-resolve-theirs = Theirs
svn-resolve-working = Resolved
svn-tip-resolve-mine = Take mine: the file keeps your changes, changes brought by the other side are discarded
svn-tip-resolve-theirs = Take theirs: the file takes the other side’s content, your changes are discarded
svn-tip-resolve-working = Mark resolved: the file keeps its current content, remove the conflict markers by hand
svn-resolved = Conflict resolved
svn-commit-placeholder = Enter a commit message… ({ $key } to commit)

## Output record

svn-output-title = SVN Output
svn-output-empty = No SVN operations have run yet
svn-cleaning = Cleaning up…
svn-annotate = Show Annotate
svn-annotate-unreadable = Could not read the file: { $error }
svn-file-outside-working-copy = File is not in an SVN working copy
