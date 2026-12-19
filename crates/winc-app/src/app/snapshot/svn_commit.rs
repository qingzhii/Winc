//! SVN 提交视图的快照测试：构造一个假的 SVN 工作副本（只建 `.svn` 目录，不运行 svn 二进制），
//! 注入手工构造的 `SvnStatus`，按用户点击的路径检查提交视图的打开、勾选、提交按钮和点击分发。
//!
//! 这几样都真实回归过：`svn_commit_shown` 不检查侧栏视图时，SVN 模块开着会把文件视图的全部
//! 点击吞掉；提交按钮排在信息框（整张卡片）之后，命中查找取第一个匹配的区域，按钮永远按不到。
//! 快照从点击进视口、点勾选框、点提交按钮逐条按住，防止再犯。

use super::*;
use crate::app::svn::commit::{SvnCommitRow, SvnCommitTarget};
use std::path::Path;
use winc_core::Lines as _;
use winc_editor::git::{Change, Entry};
use winc_editor::svn::SvnStatus;
use winc_i18n::t;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// 打开一个假的 SVN 工作副本并开启 SVN 模块，注入一次状态：冲突的文件、修改过的文件和
/// 未纳入版本控制的文件各一个，提交视图按三组各列一行。
///
/// 只建 `.svn` 目录：模块查找工作副本（`svn::find_repositories`）只看文件系统，不运行 svn；
/// 状态刷新找不到可用的 `svn` 时只记下原因，不影响这里注入的界面状态。
fn svn_commit_app(name: &str) -> (App, PathBuf) {
    svn_commit_app_with(name, |root| {
        vec![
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
        ]
    })
}

/// 打开一个假的 SVN 工作副本并注入手工构造的状态；条目按工作副本根目录 `root` 构造。
fn svn_commit_app_with(name: &str, entries: impl FnOnce(&Path) -> Vec<Entry>) -> (App, PathBuf) {
    let dir = sample_folder(name);
    std::fs::create_dir_all(dir.join(".svn")).unwrap();
    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::SvnModule);
    // 把 `svn` 程序指到一个不存在的地方并清掉已找到的工具：有的机器（CI 的 runner）装着
    // 可用的 `svn`，刷新状态会真的运行它并把注入的状态覆盖掉；查找必定失败时注入的状态
    // 在整个测试期间原样保留，与机器无关。
    app.config.svn_path = Some("winc-snapshot-no-svn".into());
    app.svn.tool.forget();
    let root = app
        .svn
        .root
        .clone()
        .expect("含 `.svn` 的目录应被认出为工作副本");
    let status = SvnStatus {
        revision: Some("120".into()),
        entries: entries(&root),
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
    let parts = app.svn_commit_parts();
    assert!(
        parts.card.bottom() - parts.button_row.bottom() >= crate::app::svn::commit::CARD_INSET,
        "提交按钮与卡片底部应保留内边距"
    );
    let (conflicted, changed, unversioned) = app.svn_commit_rows();
    assert_eq!(
        (conflicted.len(), changed.len(), unversioned.len()),
        (1, 1, 1)
    );
    for target in [
        SvnCommitTarget::Pick(0),
        SvnCommitTarget::ToggleAll,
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
fn clicking_the_checkbox_toggles_the_row_and_selection_summary_actions() {
    let (mut app, dir) = svn_commit_app("svn-commit-check");
    open_commit_view(&mut app);
    paint(&mut app);
    // 所有三项变更默认勾选；摘要中的按钮一次取消全部，再次全选。
    let first = app.svn_commit_row_at(0).unwrap();
    assert!(app.svn.commit.picked(&first));
    click_svn_target(&mut app, SvnCommitTarget::ToggleAll);
    assert!(
        app.svn
            .status
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .all(|entry| {
                !entry
                    .unstaged
                    .is_some_and(|_| app.svn.commit.picked(&entry.path))
            })
    );
    click_svn_target(&mut app, SvnCommitTarget::ToggleAll);
    assert!(app.svn.commit.picked(&first));
    click_svn_target(&mut app, SvnCommitTarget::Pick(0));
    assert!(!app.svn.commit.picked(&first));
    click_svn_target(&mut app, SvnCommitTarget::Pick(0));
    assert!(app.svn.commit.picked(&first));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 冲突文件的标记跳转：当前文件里有冲突标记时，冲突组标题行右端出现「上一处」「下一处」；
/// 「下一处」把光标移到下一段标记行，跳过最后一处时提示，「上一处」跳回去。
#[test]
fn conflicted_files_jump_between_conflict_markers() {
    let (mut app, dir) = svn_commit_app_with("svn-conflict-jump", |root| {
        // 两段冲突的文件：标记行分别在第 2、8 行（0 起）。
        std::fs::write(
            root.join("notes.md"),
            "first\n\
             <<<<<<< mine\n\
             my line\n\
             =======\n\
             their line\n\
             >>>>>>> theirs\n\
             middle\n\
             <<<<<<< mine\n\
             my 2\n\
             =======\n\
             their 2\n\
             >>>>>>> theirs\n\
             last\n",
        )
        .unwrap();
        vec![Entry {
            path: root.join("notes.md"),
            from: None,
            staged: None,
            unstaged: Some(Change::Conflicted),
            is_dir: false,
        }]
    });
    // 打开冲突文件：文档里识别出两段冲突。
    app.open_path(&dir.join("notes.md"));
    let index = app.editor.active.unwrap();
    assert_eq!(app.svn_conflicts(index).len(), 2);
    let caret_line = |app: &App| {
        let doc = app.editor.active().unwrap();
        doc.text().pos_to_line_col(doc.selection.head).0
    };
    assert_eq!(caret_line(&app), 0);

    // 冲突组标题行右端有上一处、下一处按钮。
    open_commit_view(&mut app);
    paint(&mut app);
    assert!(
        app.hits
            .svn_commit
            .iter()
            .any(|(_, t)| *t == SvnCommitTarget::NextConflict)
    );
    assert!(
        app.hits
            .svn_commit
            .iter()
            .any(|(_, t)| *t == SvnCommitTarget::PrevConflict)
    );

    // 「下一处」：光标依次落到两段冲突的 `<<<<<<<` 行；跳过最后一处时提示。
    click_svn_target(&mut app, SvnCommitTarget::NextConflict);
    assert_eq!(caret_line(&app), 1);
    click_svn_target(&mut app, SvnCommitTarget::NextConflict);
    assert_eq!(caret_line(&app), 7);
    click_svn_target(&mut app, SvnCommitTarget::NextConflict);
    assert_eq!(
        app.status.message.as_deref(),
        Some(t!("git-merge-no-next").as_ref())
    );

    // 「上一处」：跳回第一处，再往上一处提示已是第一处。
    click_svn_target(&mut app, SvnCommitTarget::PrevConflict);
    assert_eq!(caret_line(&app), 1);
    click_svn_target(&mut app, SvnCommitTarget::PrevConflict);
    assert_eq!(
        app.status.message.as_deref(),
        Some(t!("git-merge-no-previous").as_ref())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// SVN 属性或树冲突不应出现只能处理文本冲突的「留我／留TA／已解决」。
#[test]
fn non_text_conflicts_offer_external_resolution_only() {
    let (mut app, dir) = svn_commit_app_with("svn-property-conflict", |root| {
        vec![Entry {
            path: root.join("props.txt"),
            from: None,
            staged: None,
            unstaged: Some(Change::Conflicted),
            is_dir: false,
        }]
    });
    let path = app.svn.root.as_ref().unwrap().join("props.txt");
    app.svn
        .status
        .as_mut()
        .unwrap()
        .property_conflicts
        .push(path);
    open_commit_view(&mut app);
    paint(&mut app);
    let row = app
        .hits
        .svn_commit
        .iter()
        .find(|(_, target)| matches!(target, SvnCommitTarget::OpenFile(0)))
        .unwrap()
        .0;
    right_click(&mut app, (row.x + 20.0, row.y + row.h / 2.0));
    let commands = menu_commands(&app);
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].0, MenuCommand::SvnShowDiff);
    assert_eq!(commands[1].0, MenuCommand::SvnConflictHelp);
    app.run_menu_command(MenuCommand::SvnConflictHelp);
    assert_eq!(
        app.status.message.as_deref(),
        Some(t!("svn-conflict-external-help").as_ref())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 变更列表的键盘流与右键菜单：点文件行选中该行、焦点给列表，上下键在文件行之间移动，
/// 空格切换勾选；右键的菜单项按该文件的变化过滤（文本冲突三项解决，属性/树冲突提示外部处理，
/// 未跟踪的加入版本控制，其余的还原、标记删除）。
#[test]
fn the_change_list_takes_keys_and_a_context_menu() {
    let (mut app, dir) = svn_commit_app("svn-commit-keys");
    let root = app.svn.root.clone().unwrap();
    app.svn
        .status
        .as_mut()
        .unwrap()
        .text_conflicts
        .push(root.join("Cargo.toml"));
    open_commit_view(&mut app);
    paint(&mut app);

    // 点勾选框：选中该行（Cargo.toml，冲突组的第一个文件），焦点给列表。
    click_svn_target(&mut app, SvnCommitTarget::Pick(0));
    assert_eq!(app.focus, Focus::CommitList);
    let first = app.svn_commit_row_at(0).unwrap();
    assert_eq!(app.svn.commit.selected.as_deref(), Some(first.as_path()));

    // `↓` 依次选中更改组与未纳入版本控制组的文件；空格切换勾选。
    let key = |app: &mut App, key: NamedKey| app.svn_commit_list_key(&Key::Named(key));
    key(&mut app, NamedKey::ArrowDown);
    let second = app.svn_commit_row_at(1).unwrap();
    assert_eq!(app.svn.commit.selected.as_deref(), Some(second.as_path()));
    key(&mut app, NamedKey::ArrowDown);
    let third = app.svn_commit_row_at(2).unwrap();
    assert_eq!(app.svn.commit.selected.as_deref(), Some(third.as_path()));
    assert!(app.svn.commit.picked(&third));
    key(&mut app, NamedKey::Space);
    assert!(!app.svn.commit.picked(&third));
    key(&mut app, NamedKey::Space);
    assert!(app.svn.commit.picked(&third));

    // `⌘↓` 打开选中文件的差异：与点文件行同一处理。测试机上 `svn` 可能不可用、选中的
    // `data.bin` 也可能没有 `BASE` 可比——差异打开不了时至少提示原因（`poll_git_content`
    // 收到就地跑完的后台任务的结果后提示）。
    app.pointer.modifiers = ModifiersState::SUPER;
    app.svn_open_selected_diff();
    app.poll_git_content();
    assert!(
        app.editor
            .active()
            .is_some_and(|doc| doc.diff.as_deref().is_some())
            || app.status.message.is_some(),
        "⌘↓ 应打开选中文件的差异，或提示打不开的原因"
    );
    app.pointer.modifiers = ModifiersState::empty();

    // 右键文本冲突时提供三项解决；点未跟踪的文件行则加入版本控制。
    paint(&mut app);
    let conflicted = app
        .hits
        .svn_commit
        .iter()
        .find(|(_, t)| matches!(t, SvnCommitTarget::OpenFile(0)))
        .unwrap()
        .0;
    right_click(
        &mut app,
        (conflicted.x + 20.0, conflicted.y + conflicted.h / 2.0),
    );
    let commands = menu_commands(&app);
    assert_eq!(commands.len(), 4, "冲突行应有一项差异和三项解决");
    assert_eq!(commands[0].0, MenuCommand::SvnShowDiff);
    assert_eq!(commands[1].0, MenuCommand::SvnResolve("mine-conflict"));
    assert_eq!(commands[2].0, MenuCommand::SvnResolve("theirs-conflict"));
    assert_eq!(commands[3].0, MenuCommand::SvnResolve("working"));
    // 「留我」复用文件行的处理：就地发起解决（测试中后台任务就地执行，不 panic 即通过）。
    app.run_menu_command(MenuCommand::SvnResolve("mine-conflict"));

    paint(&mut app);
    let untracked = app
        .hits
        .svn_commit
        .iter()
        .find(|(_, t)| matches!(t, SvnCommitTarget::OpenFile(2)))
        .unwrap_or_else(|| {
            // 探测真实 svn 在这个假副本上到底返回什么（runner 装有 svn 时状态被覆盖的线索）。
            let probe = winc_editor::svn::Svn::find(app.format.formatter.shell(), None)
                .map(|svn| {
                    let mut version = std::process::Command::new(svn.program());
                    version.arg("--version").arg("--quiet");
                    let mut command = std::process::Command::new(svn.program());
                    command
                        .args(["status", "--xml", "--no-ignore"])
                        .current_dir(&dir);
                    let out = command.output();
                    format!(
                        "program={:?} version={:?} status={:?}",
                        svn.program(),
                        String::from_utf8_lossy(
                            &version.output().map(|o| o.stdout).unwrap_or_default()
                        )
                        .trim(),
                        out.map(|o| {
                            (
                                o.status.code(),
                                String::from_utf8_lossy(&o.stdout).to_string(),
                                String::from_utf8_lossy(&o.stderr).to_string(),
                            )
                        })
                    )
                })
                .unwrap_or_else(|e| format!("svn 未找到：{e}"));
            panic!(
                "命中表里没有未跟踪的行：状态条目 {:?}，最近的问题 {:?}，\
                 没有可用的 svn {}，命中 {:?} 个，视图显示 {}，探测：{}",
                app.svn.status.as_ref().map(|s| s.entries.len()),
                app.svn.problem,
                app.svn.missing,
                app.hits.svn_commit.len(),
                app.svn_commit_shown(),
                probe,
            )
        })
        .0;
    right_click(
        &mut app,
        (untracked.x + 20.0, untracked.y + untracked.h / 2.0),
    );
    let commands = menu_commands(&app);
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, MenuCommand::SvnAddFile);

    paint(&mut app);
    let changed = app
        .hits
        .svn_commit
        .iter()
        .find(|(_, t)| matches!(t, SvnCommitTarget::OpenFile(1)))
        .unwrap()
        .0;
    right_click(&mut app, (changed.x + 20.0, changed.y + changed.h / 2.0));
    let commands = menu_commands(&app);
    assert_eq!(commands.len(), 3, "已跟踪的文件应有差异、还原、标记删除");
    assert_eq!(commands[0].0, MenuCommand::SvnShowDiff);
    assert_eq!(commands[1].0, MenuCommand::SvnRevertFile);
    assert_eq!(commands[2].0, MenuCommand::SvnDeleteFile);
    // 「还原修改」复用文件行的处理：弹出确认框，确认后发起。
    app.run_menu_command(MenuCommand::SvnRevertFile);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 「上次提交」一行：提交成功后记下修订版本号与说明首行，卡片上方显示「已提交 r… · 说明」
/// 和「撤销」「查看」；点撤销先确认，确认后发起反向合并（测试机上没有可用的 svn，就地失败
/// 并提示）；点查看为该提交的各个文件准备两侧修订版本的差异。
#[test]
fn the_last_commit_row_offers_undo_and_view() {
    let (mut app, dir) = svn_commit_app("svn-commit-last");
    open_commit_view(&mut app);
    paint(&mut app);
    // 没有记录时没有这一行。
    assert!(app.svn_commit_parts().last.is_none());

    // 提交成功收尾（与 `poll_svn_operation` 收到 `Committed` 相同）：记下修订版本与说明首行。
    app.svn.commit.message.insert("修复崩溃");
    app.svn_commit_finished(Ok(Some("123".into())));
    let last = app
        .svn
        .commit
        .last
        .as_ref()
        .expect("提交成功应记下上次提交");
    assert_eq!(
        (last.revision.as_str(), last.subject.as_str()),
        ("123", "修复崩溃")
    );
    paint(&mut app);
    assert!(app.svn_commit_parts().last.is_some());
    assert!(
        app.hits
            .svn_commit
            .iter()
            .any(|(_, t)| *t == SvnCommitTarget::UndoLast)
    );
    assert!(
        app.hits
            .svn_commit
            .iter()
            .any(|(_, t)| *t == SvnCommitTarget::ViewLast)
    );

    // 「撤销」先确认：确认框开着。
    click_svn_target(&mut app, SvnCommitTarget::UndoLast);
    assert!(app.overlays.alert.is_some(), "撤销前应有确认框");
    // 确认：反向合并就地执行（没有可用的 svn，失败并提示），确认框关上，这一行留着。
    paint(&mut app);
    let rect = app.overlays.alert.as_ref().unwrap().parts.buttons[0];
    app.on_mouse_move(rect.x + 4.0, rect.y + 4.0);
    app.alert_mouse_down();
    // 上游把按钮改成「松开时仍在按钮上才选中」：按下后还要抬起才触发。
    app.alert_mouse_up();
    assert!(app.overlays.alert.is_none(), "确认后确认框应关上");
    assert!(app.svn.commit.last.is_some(), "撤销失败时这一行不应消失");

    // 「查看」：就地准备该提交各文件的差异；没有可用的 svn 时提示一次原因。
    paint(&mut app);
    let status = app.svn.status.as_mut().unwrap();
    status.url = Some("https://svn.example.com/repo/trunk".into());
    status.repository = Some("https://svn.example.com/repo".into());
    click_svn_target(&mut app, SvnCommitTarget::ViewLast);
    app.poll_git_content();
    assert!(app.status.message.is_some(), "查看应提示准备失败的原因");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 提交、更新运行中的进度：按钮行左端显示「正在提交…」「正在更新…」，结束时清除；运行中
/// 界面被认作有动画在进行（`animating`，「更新」按钮的加载圆弧在转），帧调度不会停。
#[test]
fn running_operations_show_progress() {
    let (mut app, dir) = svn_commit_app("svn-commit-progress");
    open_commit_view(&mut app);
    paint(&mut app);
    // 没有操作运行：没有状态文案，也不需要连续的帧。
    assert_eq!(app.svn_progress_text(), None);
    assert!(!app.animating());

    // 提交运行中：显示「正在提交…」，界面保持连续的帧。
    app.svn.commit.running = true;
    assert_eq!(
        app.svn_progress_text().as_deref(),
        Some(t!("svn-committing").as_ref())
    );
    assert!(app.animating());

    // 更新运行中（提交已结束）：显示「正在更新…」。
    app.svn.commit.running = false;
    app.svn.operating = true;
    app.svn.operating_update = Some(true);
    assert_eq!(
        app.svn_progress_text().as_deref(),
        Some(t!("svn-updating").as_ref())
    );
    assert!(app.animating());

    // 清理运行中：显示「正在清理…」——三种操作各说各的，不把更新和清理混成一个文案。
    app.svn.operating_update = Some(false);
    assert_eq!(
        app.svn_progress_text().as_deref(),
        Some(t!("svn-cleaning").as_ref())
    );
    assert!(app.animating());

    // 结束：文案清除，帧调度停止。
    app.svn.operating = false;
    app.svn.operating_update = None;
    assert_eq!(app.svn_progress_text(), None);
    assert!(!app.animating());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 变更列表按目录排成树：组内先是目录、再是文件，只有一个子目录、没有文件的几级合成一行；
/// 目录行带其中最显眼的变化。点目录行折叠，下面的文件不再列出，再点展开；文件行按状态
/// 条目的下标命中，折叠后勾选的仍是同一个文件。
#[test]
fn change_lists_are_trees_that_fold_by_directory() {
    let (mut app, dir) = svn_commit_app_with("svn-commit-fold", |root| {
        vec![
            Entry {
                path: root.join("Cargo.toml"),
                from: None,
                staged: None,
                unstaged: Some(Change::Conflicted),
                is_dir: false,
            },
            Entry {
                path: root.join("src/main.rs"),
                from: None,
                staged: None,
                unstaged: Some(Change::Modified),
                is_dir: false,
            },
            Entry {
                path: root.join("src/core/app.rs"),
                from: None,
                staged: None,
                unstaged: Some(Change::Modified),
                is_dir: false,
            },
            Entry {
                path: root.join("assets/icons/logo.svg"),
                from: None,
                staged: None,
                unstaged: Some(Change::Untracked),
                is_dir: false,
            },
            Entry {
                path: root.join("assets/icons/save.svg"),
                from: None,
                staged: None,
                unstaged: Some(Change::Untracked),
                is_dir: false,
            },
        ]
    });
    open_commit_view(&mut app);
    paint(&mut app);

    // 「更改」一组：src 下既有直属的文件又有子目录，不合成一行；core 的文件比它再深一层。
    let (_, changed, unversioned) = app.svn_commit_rows();
    assert!(matches!(
        &changed[..],
        [
            SvnCommitRow::Dir { label, depth: 0, change: Change::Modified, .. },
            SvnCommitRow::Dir { depth: 1, .. },
            SvnCommitRow::File { depth: 2, .. },
            SvnCommitRow::File { depth: 1, .. },
        ] if label == "src"
    ));
    // 「未纳入版本控制」一组：assets 下面只有 icons 一个子目录，没有直属的文件，两级别成
    // 一行（合并后的名字按平台的路径分隔符比较）。
    assert!(matches!(
        &unversioned[..],
        [
            SvnCommitRow::Dir { dir, depth: 0, .. },
            SvnCommitRow::File { depth: 1, .. },
            SvnCommitRow::File { depth: 1, .. },
        ] if dir.as_path() == Path::new("assets").join("icons").as_path()
    ));
    // 文件行按状态条目的下标命中：`src/core/app.rs` 是状态里的第 3 条，画在第 4 行。
    assert!(
        app.hits
            .svn_commit
            .iter()
            .any(|(_, t)| *t == SvnCommitTarget::Pick(2)),
        "勾选框应该按状态条目的下标记命中"
    );

    // 点「更改」组的目录行（列表第 2 行）折叠：目录下的行不再列出；再点展开。
    click_svn_target(&mut app, SvnCommitTarget::Fold(1));
    let (_, changed, _) = app.svn_commit_rows();
    assert!(matches!(&changed[..], [SvnCommitRow::Dir { .. }]));
    paint(&mut app);
    click_svn_target(&mut app, SvnCommitTarget::Fold(1));
    let (_, changed, _) = app.svn_commit_rows();
    assert_eq!(changed.len(), 4);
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

/// 编辑器里右键 SVN 文件：菜单有「逐行追溯」开关和「查看 Annotate」，没有 git 专属的
/// 「所选代码的历史」。防止 SVN 文件的版本控制菜单项整体缺失的回归（入口曾只挂在 git 上）。
#[test]
fn the_editor_menu_offers_blame_and_annotate_for_svn_files() {
    let (mut app, dir) = svn_commit_app_with("svn-editor-menu", |root| {
        vec![Entry {
            path: root.join("src/util.py"),
            from: None,
            staged: None,
            unstaged: Some(Change::Modified),
            is_dir: false,
        }]
    });
    let file = dir.join("src").join("util.py");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "def f():
    return 1
",
    )
    .unwrap();
    app.open_path(&file);
    paint(&mut app);

    let text = app.layout.text;
    let line = app.fonts.line_height;
    right_click(&mut app, (text.x + 120.0, text.y + 2.0 * line));
    let commands = menu_commands(&app);
    assert!(
        commands
            .iter()
            .any(|(c, _)| matches!(c, MenuCommand::ToggleBlame)),
        "SVN 文件的编辑器菜单应有「逐行追溯」（行号栏 Annotate）开关"
    );
    assert!(
        !commands
            .iter()
            .any(|(c, _)| matches!(c, MenuCommand::GitAction(_))),
        "SVN 文件不应出现 git 专属的「所选代码的历史」"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
