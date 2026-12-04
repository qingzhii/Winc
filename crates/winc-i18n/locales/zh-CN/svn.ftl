## SVN 命令行：查找、运行和读取结果

svn-unavailable-not-installed = 未找到 SVN（Subversion），请安装 svn 命令行工具或在设置中指定 SVN 程序
svn-unavailable-not-found = 找不到设置的 SVN 程序「{ $program }」，请检查设置中的 SVN 程序
svn-version-too-old = svn { $version } 版本过低，部分操作需要 { $minimum } 或更高版本
svn-status-unreadable = 无法读取 svn status 的输出
svn-run-failed = SVN 运行失败
svn-run-spawn-failed = 无法运行 SVN（{ $error }）

## 状态与提交

svn-update-failed = 更新失败
svn-update-done = 已更新到 r{ $revision }
svn-diff-side-base = BASE · r{$revision}
svn-diff-base-unreadable = 无法读取「{$name}」在 BASE 中的内容：{$error}
svn-go-to-invalid = 请输入修订版本号，如 r123 或 123
svn-selection-history-unsupported = SVN 工作副本暂不支持按选中的行查看历史
## 提交视图与文件操作

svn-group-conflicted = 冲突
svn-group-changed = 更改
svn-group-unversioned = 未纳入版本控制
svn-no-changes = 工作副本没有未提交的修改
svn-more-rows = 还有 { $count } 个文件未显示（列表的滚动随后续版本提供）
svn-commit-button = 提交
svn-committed = 提交成功
svn-committing = 正在提交…
svn-updating = 正在更新…
svn-last-committed = 已提交 r{ $revision }
svn-view = 查看
svn-undo = 撤销
svn-undo-confirm-title = 撤销 r{ $revision }？
svn-undo-confirm-detail = 该提交（「{ $subject }」）的改动将反向合并到工作副本，检查后再提交。
svn-undone = 已撤销 r{ $revision }，改动留在工作副本，请检查后提交
svn-update = 更新
svn-cleanup = 清理
svn-add = 加入版本控制
svn-delete = 标记删除
svn-revert = 还原修改
svn-revert-confirm-title = 还原「{ $name }」？
svn-revert-confirm-detail = 自上次提交以来的修改将全部丢弃，无法恢复
svn-delete-confirm-title = 删除「{ $name }」？
svn-delete-confirm-detail = 文件将从磁盘删除并标记为待提交的删除
svn-commit-empty-message = 请填写提交说明
svn-commit-no-paths = 请先勾选要提交的文件
svn-reverted = 已还原修改
svn-added = 已加入版本控制
svn-deleted = 已标记删除
svn-heading-revision = r{ $revision }
svn-resolve-mine = 留我
svn-resolve-theirs = 留TA
svn-resolve-working = 已解决
svn-tip-resolve-mine = 采用当前一侧：文件保留你修改后的内容，对方带来的修改被丢弃
svn-tip-resolve-theirs = 采用对方一侧：文件换成对方修改后的内容，你的修改被丢弃
svn-tip-resolve-working = 标记为已解决：文件内容保持现状，冲突标记要自己动手删除
svn-resolved = 冲突已解决
svn-commit-placeholder = 填写提交说明…（{ $key } 提交）

## 输出记录

svn-output-title = SVN 输出
svn-output-empty = 尚未运行任何 SVN 操作
svn-cleaning = 正在清理…
svn-annotate = 查看 Annotate
svn-annotate-unreadable = 无法读取文件:{ $error }
svn-file-outside-working-copy = 文件不在 SVN 工作副本中
