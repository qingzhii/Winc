//! 状态栏路径的测试：点击路径段列出的目录、项数过多时的截断。

use super::*;

#[test]
fn huge_folders_are_cut_short_with_a_note() {
    let dir = std::env::temp_dir().join(format!("winc-folder-menu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..FOLDER_MENU_MAX + 5 {
        std::fs::write(dir.join(format!("f{i:04}.txt")), "").unwrap();
    }

    let entries = folder_entries(&dir, &dir.join("f0000.txt"));
    let items = entries
        .iter()
        .filter(|e| matches!(e, FolderEntry::Item { .. }))
        .count();
    assert_eq!(items, FOLDER_MENU_MAX);
    assert_eq!(
        entries.last(),
        Some(&FolderEntry::Note("还有 5 项未列出".to_owned()))
    );

    std::fs::remove_dir_all(&dir).unwrap();
}
