use gpui::{Menu, MenuItem};

use super::*;
use crate::menu_spec::TopMenu;

const SIX_TITLES: [&str; MENU_COUNT] = ["文件", "编辑", "段落", "格式", "视图", "帮助"];

fn menu_names(menus: &[Menu]) -> Vec<String> {
    menus
        .iter()
        .map(|menu| menu.name.to_string())
        .collect::<Vec<_>>()
}

fn action_labels(menu: &Menu) -> Vec<String> {
    menu.items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action { name, .. } => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

fn action_names(menu: &Menu) -> Vec<&'static str> {
    menu.items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action { action, .. } => Some(action.name()),
            _ => None,
        })
        .collect()
}

fn recent_submenu(menu: &Menu) -> Option<&Menu> {
    menu.items.iter().find_map(|item| match item {
        MenuItem::Submenu(submenu) if submenu.name.as_ref() == RECENT_FILES_LABEL => Some(submenu),
        _ => None,
    })
}

#[test]
fn macos_native_menus_prepend_app_menu_and_keep_six_chinese_menus() {
    let menus = to_gpui_menus_for(&[], true);
    assert_eq!(menus.len(), MENU_COUNT + 1);
    assert_eq!(
        menu_names(&menus),
        ["Typort", "文件", "编辑", "段落", "格式", "视图", "帮助"]
    );

    let app = &menus[0];
    assert_eq!(app.name.as_ref(), APP_MENU_NAME);
    assert_eq!(action_labels(app), ["关于 Typort", "退出 Typort"]);
    assert!(matches!(app.items[1], MenuItem::Separator));
    assert_eq!(
        action_names(app),
        [
            MenuAction::ShowAbout.to_gpui_action().name(),
            MenuAction::Quit.to_gpui_action().name(),
        ]
    );
    // The app menu is built from the shared contract entries, not a copy.
    let contract: Vec<MenuAction> = APP_MENU_ENTRIES
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item(action) => Some(*action),
            _ => None,
        })
        .collect();
    assert_eq!(contract, [MenuAction::ShowAbout, MenuAction::Quit]);
}

#[test]
fn non_macos_native_menus_start_with_file_and_have_no_app_menu() {
    let menus = to_gpui_menus_for(&[], false);
    assert_eq!(menus.len(), MENU_COUNT);
    assert_eq!(menu_names(&menus), SIX_TITLES);
    assert!(!menus.iter().any(|menu| menu.name.as_ref() == APP_MENU_NAME));
    // 退出 stays reachable from 文件 on Windows/Linux.
    assert!(action_labels(&menus[TopMenu::File.index()]).contains(&"退出".to_owned()));
}

#[test]
fn platform_default_adds_app_menu_only_on_macos() {
    let menus = to_gpui_menus(&[]);
    let expected = MENU_COUNT + usize::from(cfg!(target_os = "macos"));
    assert_eq!(menus.len(), expected);
    if cfg!(target_os = "macos") {
        assert_eq!(menus[0].name.as_ref(), APP_MENU_NAME);
    } else {
        assert_eq!(menus[0].name.as_ref(), "文件");
    }
}

#[test]
fn macos_and_non_macos_share_the_same_six_menu_items() {
    let mac = to_gpui_menus_for(&[], true);
    let other = to_gpui_menus_for(&[], false);
    assert_eq!(mac.len(), other.len() + 1);
    for ((mac_menu, other_menu), title) in mac[1..].iter().zip(&other).zip(SIX_TITLES) {
        assert_eq!(mac_menu.name.as_ref(), title);
        assert_eq!(other_menu.name.as_ref(), title);
        assert_eq!(action_labels(mac_menu), action_labels(other_menu));
        assert_eq!(action_names(mac_menu), action_names(other_menu));
    }
}

#[test]
fn native_recent_files_submenu_expands_shared_recent_entries() {
    let recent = vec![RecentFile {
        label: "notes.md".to_owned(),
        path: std::path::PathBuf::from("/ws/notes.md"),
    }];
    for (macos, file_index) in [
        (false, TopMenu::File.index()),
        (true, TopMenu::File.index() + 1),
    ] {
        let menus = to_gpui_menus_for(&recent, macos);
        let file = &menus[file_index];
        let recent_menu = recent_submenu(file).expect("recent files submenu");
        assert!(!recent_menu.disabled);
        assert_eq!(action_labels(recent_menu), ["notes.md", "清空最近记录"]);
    }
    // Empty list -> disabled placeholder submenu.
    for macos in [false, true] {
        let menus = to_gpui_menus_for(&[], macos);
        let file_index = TopMenu::File.index() + usize::from(macos);
        let recent_menu = recent_submenu(&menus[file_index]).expect("recent files submenu");
        assert!(recent_menu.disabled);
    }
}
