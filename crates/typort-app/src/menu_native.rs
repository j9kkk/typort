//! Native GPUI system menus generated from [`crate::menu_spec`].
//!
//! Kept in its own module so the platform-neutral contract and the native
//! menu adapter stay separately readable (and both under the source-size cap).

use gpui::{Menu, MenuItem};

use crate::menu_spec::{
    MENU_COUNT, MenuAction, MenuEntry, OpenRecentFile, RECENT_FILES_LABEL, RecentFile, menus,
};

/// Leading macOS application menu (AppKit renders slot 0 as the bold app-name
/// menu). Emitted only for macOS so the six Chinese menus keep a working
/// "文件" slot instead of being swallowed by the application menu slot.
pub const APP_MENU_NAME: &str = "Typort";

/// Entries of the macOS application menu. They reference the same shared
/// [`MenuAction`] contract as "帮助 → 关于 Typort" and "文件 → 退出" so the
/// native app menu can never drift from the cross-platform dropdown menus.
pub const APP_MENU_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::ShowAbout),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::Quit),
];

/// Native GPUI system menus for the current target platform, with a populated
/// "最近文件" submenu.
pub fn to_gpui_menus(recent: &[RecentFile]) -> Vec<Menu> {
    to_gpui_menus_for(recent, cfg!(target_os = "macos"))
}

/// Native GPUI system menus for an explicit platform choice (`macos` decides
/// whether the leading "Typort" application menu is emitted). Used by tests to
/// cover both the macOS and the Windows/Linux menu-bar shapes on any host.
pub fn to_gpui_menus_for(recent: &[RecentFile], macos: bool) -> Vec<Menu> {
    let mut out = Vec::with_capacity(MENU_COUNT + usize::from(macos));
    if macos {
        out.push(app_menu());
    }
    out.extend(
        menus()
            .iter()
            .map(|spec| Menu::new(spec.top.title()).items(native_items(spec.entries, recent))),
    );
    out
}

fn app_menu() -> Menu {
    Menu::new(APP_MENU_NAME).items(
        APP_MENU_ENTRIES
            .iter()
            .map(|entry| native_item(entry, &[], true)),
    )
}

fn native_items(entries: &[MenuEntry], recent: &[RecentFile]) -> Vec<MenuItem> {
    entries
        .iter()
        .map(|entry| native_item(entry, recent, false))
        .collect()
}

fn native_item(entry: &MenuEntry, recent: &[RecentFile], app_menu: bool) -> MenuItem {
    match entry {
        MenuEntry::Item(action) => MenuItem::Action {
            name: item_label(*action, app_menu).into(),
            action: action.to_gpui_action(),
            os_action: None,
            checked: false,
            disabled: false,
        },
        MenuEntry::Separator => MenuItem::separator(),
        MenuEntry::RecentFiles => MenuItem::submenu(recent_submenu(recent)),
    }
}

/// Label for a native menu item. The macOS application menu appends the app
/// name to "退出" (`退出 Typort`), matching the platform convention while still
/// deriving the base label from the shared [`MenuAction`] contract.
fn item_label(action: MenuAction, app_menu: bool) -> String {
    let label = action.label();
    if app_menu && action == MenuAction::Quit {
        format!("{label} {APP_MENU_NAME}")
    } else {
        label
    }
}

fn recent_submenu(recent: &[RecentFile]) -> Menu {
    if recent.is_empty() {
        Menu::new(RECENT_FILES_LABEL).disabled(true)
    } else {
        let mut items: Vec<MenuItem> = recent
            .iter()
            .map(|file| MenuItem::Action {
                name: file.label.clone().into(),
                action: Box::new(OpenRecentFile {
                    path: file.path.clone(),
                }),
                os_action: None,
                checked: false,
                disabled: false,
            })
            .collect();
        items.push(MenuItem::separator());
        items.push(MenuItem::Action {
            name: MenuAction::ClearRecentFiles.label().into(),
            action: MenuAction::ClearRecentFiles.to_gpui_action(),
            os_action: None,
            checked: false,
            disabled: false,
        });
        Menu::new(RECENT_FILES_LABEL).items(items)
    }
}

#[cfg(test)]
#[path = "menu_native_tests.rs"]
mod tests;
