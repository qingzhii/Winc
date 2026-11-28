//! SVN 提交视图的快照测试：构造一个假的 SVN 工作副本（只建 `.svn` 目录，不运行 svn 二进制），
//! 注入手工构造的 `SvnStatus`，按用户点击的路径检查提交视图的打开、勾选、提交按钮和点击分发。
//!
//! 这几样都真实回归过：`svn_commit_shown` 不检查侧栏视图时，SVN 模块开着会把文件视图的全部
//! 点击吞掉；提交按钮排在信息框（整张卡片）之后，命中查找取第一个匹配的区域，按钮永远按不到。
//! 快照从点击进视口、点勾选框、点提交按钮逐条按住，防止再犯。

use super::*;
use crate::app::svn::commit::SvnCommitTarget;
use winc_editor::git::{Change, Entry};
use winc_editor::svn::SvnStatus;

/// 打开一个假的 SVN 工作副本并开启 SVN 模块，注入一次状态：冲突的文件、修改过的文件和
/// 未纳入版本控制的文件各一个，提交视图按三组各列一行。
///
/// 只建 `.svn` 目录：模块查找工作副本（`svn::find_repositories`）只看文件系统，不运行 svn；
/// 状态刷新找不到可用的 `svn` 时只记下原因，不影响这里注入的界面状态。
fn svn_commit_app(name: &str) -> (App, PathBuf) {
    let dir = sample_folder(name);
    std::fs::create_dir_all(dir.join(".svn")).unwrap();
    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::SvnModule);
    let root = app.svn.root.clone().expect("含 `.svn` 的目录应被认出为工作副本");
    let status = SvnStatus {
        revision: Some("120".into()),
        entries: vec![
            Entry {
                path: root.join("Cargo.toml"),
                from: None,
                staged: None,
                unstaged: Some(Change::Conflicted),
                is_dir: false,
            },
            Entry {
                path: root.join("a.txt"),
                from: None,
                staged: None,
                unstaged: Some(Change::Modified),
                is_dir: false,
            },
            Entry {
                path: root.join("data.bin"),
                from: None,
                staged: None,
                unstaged: Some(Change::Untracked),
                is_dir: false,
            },
        ],
        ..SvnStatus::default()
    };
    // 与 `poll_svn` 收到状态时相同：文件树的徽章按注入的状态算。
    app.svn.decorations = status.decorations(&root);
    app.svn.status = Some(status);
    (app, dir)
}

/// 点击提交视图中绘制时记录的可点击区域 `target` 的中心。
///
/// 命中查找取第一个匹配的区域，因此这个写法还顺带按住命中表的顺序：提交按钮必须排在
/// 整张卡片（信息框）之前。
fn click_svn_target(app: &mut App, target: SvnCommitTarget) {
    let rect = app
        .hits
        .svn_commit
        .iter()
        .find(|(_, t)| *t == target)
        .expect("先绘制一帧，且目标画在画面上")
        .0;
    click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
}

/// 从文件视图点顶栏的「提交」一段进入提交视图。
fn open_commit_view(app: &mut App) {
    let tab = app
        .sidebar_tabs()
        .into_iter()
        .find(|(_, view)| *view == SidebarView::Commit)
        .expect("SVN 工作副本上顶栏应有「提交」一段")
        .0;
    click(app, (tab.x + 4.0, tab.y + 4.0));
}

/// 顶栏出现「提交」一段，点它进入提交视图：注入的状态按三组列出来，勾选框、提交按钮和
/// 信息框都画了出来。
#[test]
fn the_commit_tab_opens_the_svn_commit_view() {
    let (mut app, dir) = svn_commit_app("svn-commit-tab");
    paint(&mut app);
    assert!(!app.svn_commit_shown());
    open_commit_view(&mut app);
    assert_eq!(app.panels.sidebar.view, SidebarView::Commit);
    assert!(app.svn_commit_shown());
    paint(&mut app);
    let (conflicted, changed, unversioned) = app.svn_commit_rows();
    assert_eq!((conflicted.len(), changed.len(), unversioned.len()), (1, 1, 1));
    for target in [
        SvnCommitTarget::Pick(0),
        SvnCommitTarget::Commit,
        SvnCommitTarget::Message,
    ] {
        assert!(
            app.hits.svn_commit.iter().any(|(_, t)| *t == target),
            "{target:?} 应该画出来"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 点勾选框切换该行的勾选：默认全部勾选，点一下取消、再点一下勾上。
#[test]
fn clicking_the_checkbox_toggles_the_row() {
    let (mut app, dir) = svn_commit_app("svn-commit-check");
    open_commit_view(&mut app);
    paint(&mut app);
    // 列表第一行是冲突组的 Cargo.toml。
    let first = app.svn_commit_row_at(0).unwrap();
    assert!(app.svn.commit.picked(&first));
    click_svn_target(&mut app, SvnCommitTarget::Pick(0));
    assert!(!app.svn.commit.picked(&first));
    click_svn_target(&mut app, SvnCommitTarget::Pick(0));
    assert!(app.svn.commit.picked(&first));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 提交按钮：信息为空时提示先填写，不发起提交；填了信息时发起提交。测试中后台任务就地
/// 执行，假的工作副本上提交必然失败并把原因提示出来，整个流程不 panic，界面回到可以再点
/// 一次的样子。
#[test]
fn the_commit_button_asks_for_a_message_and_submits_without_panicking() {
    let (mut app, dir) = svn_commit_app("svn-commit-button");
    open_commit_view(&mut app);
    paint(&mut app);

    // 信息为空：提示，勾选的文件不动。
    click_svn_target(&mut app, SvnCommitTarget::Commit);
    assert_eq!(app.status.message.as_deref(), Some("请填写提交说明"));
    assert!(!app.svn.commit.running);

    // 填了信息：就地跑完提交任务；失败时信息保留，可以改过再提交。
    app.svn.commit.message.insert("修复崩溃");
    paint(&mut app);
    click_svn_target(&mut app, SvnCommitTarget::Commit);
    assert!(!app.svn.commit.running);
    assert_eq!(app.svn.commit.message.text(), "修复崩溃");
    let _ = std::fs::remove_dir_all(&dir);
}

/// SVN 模块开着、状态已经读到时不吞文件视图的点击：文件视图里点文件树选中一行（曾经的
/// 回归恰恰是提交视图不检查侧栏视图，把这里的点击全部吞掉）；进入提交视图后这一带归提交
/// 视图，点到列表的空白处不 panic 也不动选中；回到文件视图，点击照常。
///
/// 提交视图显示时文件树不再绘制，「文件树点击」只能在文件视图下检查——这里按侧栏视图的
/// 切换往返各查一次。
#[test]
fn file_tree_clicks_survive_the_svn_commit_view() {
    let (mut app, dir) = svn_commit_app("svn-commit-tree");
    paint(&mut app);
    assert!(!app.svn_commit_shown());
    let index = row_of(&app, "a.txt");
    let at = tree_row_center(&app, index);
    click(&mut app, at);
    assert!(app.editor.workspace.as_ref().unwrap().is_selected(index));

    // 提交视图中：点组标题下的空白处，谁都不命中，选中保持不变。
    open_commit_view(&mut app);
    assert!(app.svn_commit_shown());
    let parts = app.svn_commit_parts();
    click(&mut app, (parts.list.x + 20.0, parts.list.y + 10.0));
    assert!(app.editor.workspace.as_ref().unwrap().is_selected(index));

    // 回到文件视图：点击照常选中另一行。
    let files = app.sidebar_tabs()[0].0;
    click(&mut app, (files.x + 4.0, files.y + 4.0));
    assert!(!app.svn_commit_shown());
    let other = row_of(&app, "short.rs");
    let other_at = tree_row_center(&app, other);
    click(&mut app, other_at);
    assert!(app.editor.workspace.as_ref().unwrap().is_selected(other));
    let _ = std::fs::remove_dir_all(&dir);
}
