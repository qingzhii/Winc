//! 版本控制共用的文件状态：一个文件相对于某个版本的变化类型，以及状态里的一个条目。
//!
//! git 与 svn 的状态解析都产出这里 [`Change`] 和 [`Entry`]：文件树徽章、变更列表分组和着色按
//! 同一套类型绘制，不区分来源的版本控制系统。git 的条目分「已暂存」「未暂存」两列；svn 没有
//! 暂存区，条目只填 [`Entry::unstaged`]。

use std::path::PathBuf;

/// 一个文件相对于某个版本的变化。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Change {
    /// 被删除。
    Deleted,
    /// 磁盘上已删除，但版本控制仍记录着它（svn 的 `!`）。
    Missing,
    /// 未跟踪的新文件。
    Untracked,
    /// 新加入版本管理。
    Added,
    /// 被改名（可能同时被修改）。
    Renamed,
    /// 被替换：删除后重新加入（svn 的 `R`）。
    Replaced,
    /// 内容或类型被修改。
    Modified,
    /// 合并时有冲突。
    Conflicted,
}

impl Change {
    /// 状态的单字母写法，用在文件树和变更列表里。
    ///
    /// git 的冲突文件记作 `!`；svn 缺失的文件按删除显示 `D`——文件在文件树里同样不见了，
    /// 原因（「磁盘上已删除」）在提交视图的分组里说明。
    pub fn letter(self) -> char {
        match self {
            Change::Deleted | Change::Missing => 'D',
            Change::Untracked => 'U',
            Change::Added => 'A',
            Change::Renamed | Change::Replaced => 'R',
            Change::Modified => 'M',
            Change::Conflicted => '!',
        }
    }

    /// 把 `git status --porcelain=v2` 中 `XY` 的一位字母转换成变化类型，`.` 表示没有变化。
    pub(crate) fn from_code(code: u8) -> Option<Change> {
        match code {
            b'M' | b'T' => Some(Change::Modified),
            b'A' | b'C' => Some(Change::Added),
            b'D' => Some(Change::Deleted),
            b'R' => Some(Change::Renamed),
            b'U' => Some(Change::Conflicted),
            _ => None,
        }
    }
}

/// 状态里的一个文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 文件的绝对路径。
    pub path: PathBuf,
    /// 改名前的绝对路径（只有改名时才有）。
    pub from: Option<PathBuf>,
    /// 已暂存的变化：暂存区相对于 `HEAD`。
    ///
    /// svn 没有暂存区，条目中不使用。
    pub staged: Option<Change>,
    /// 未暂存的变化：工作区相对于暂存区（svn 是工作副本相对于 `BASE` 修订版本）。
    ///
    /// 未跟踪、冲突、缺失的文件只有这一项。
    pub unstaged: Option<Change>,
    /// 该条目是整个未被跟踪的目录（`git` 只报一项，路径以 `/` 结尾）；读状态时记下，绘制时
    /// 不再查询文件系统。
    pub is_dir: bool,
}

impl Entry {
    /// 是否是未跟踪的文件（或目录）。
    pub fn untracked(&self) -> bool {
        self.unstaged == Some(Change::Untracked)
    }

    /// 是否为合并时有冲突的文件。
    pub fn conflicted(&self) -> bool {
        self.staged == Some(Change::Conflicted) || self.unstaged == Some(Change::Conflicted)
    }

    /// 暂存这个文件时需要一并暂存的改名前路径：改名还没有暂存、原来的路径仍在暂存区中时是
    /// [`Entry::from`]，没有改名或改名已经暂存时为 `None`。
    ///
    /// 改名已经暂存时，原来的路径在暂存区和工作区中都不存在：`git add` 遇到不匹配任何文件的
    /// 路径时整个命令失败。
    pub fn unstaged_from(&self) -> Option<&PathBuf> {
        self.from
            .as_ref()
            .filter(|_| self.staged != Some(Change::Renamed))
    }

    /// 是否是已暂存的删除：暂存区里记了删除、工作区没有别的变化。
    ///
    /// 这样的文件不必再暂存（暂存的就是这条删除），提交时一并写入仓库。
    pub fn staged_deletion(&self) -> bool {
        self.staged == Some(Change::Deleted) && self.unstaged.is_none()
    }

    /// 在文件树里显示的状态：两项中优先级更高的一项。
    pub fn shown(&self) -> Change {
        match (self.staged, self.unstaged) {
            (Some(a), Some(b)) => a.max(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => Change::Modified,
        }
    }
}
