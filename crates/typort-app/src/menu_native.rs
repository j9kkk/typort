//! Native GPUI system menus generated from [`crate::menu_spec`].
//!
//! Kept in its own module so the platform-neutral contract and the native
//! menu adapter stay separately readable (and both under the source-size cap).

use gpui::{Menu, MenuItem};

use crate::menu_spec::{MenuEntry, OpenRecentFile, RECENT_FILES_LABEL, RecentFile, menus};

/// Native GPUI system menus with a populated "最近文件" submenu.
pub fn to_gpui_menus(recent: &[RecentFile]) -> Vec<Menu> {
    menus()
        .iter()
        .map(|spec| {
            let items = spec.entries.iter().map(|entry| match entry {
                MenuEntry::Item(action) => MenuItem::Action {
                    name: action.label().into(),
                    action: action.to_gpui_action(),
                    os_action: None,
                    checked: false,
                    disabled: false,
                },
                MenuEntry::Separator => MenuItem::separator(),
                MenuEntry::RecentFiles => MenuItem::submenu(recent_submenu(recent)),
            });
            Menu::new(spec.top.title()).items(items)
        })
        .collect()
}

fn recent_submenu(recent: &[RecentFile]) -> Menu {
    if recent.is_empty() {
        Menu::new(RECENT_FILES_LABEL).disabled(true)
    } else {
        let items = recent.iter().map(|file| MenuItem::Action {
            name: file.label.clone().into(),
            action: Box::new(OpenRecentFile {
                path: file.path.clone(),
            }),
            os_action: None,
            checked: false,
            disabled: false,
        });
        Menu::new(RECENT_FILES_LABEL).items(items)
    }
}
