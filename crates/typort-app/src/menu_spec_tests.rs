use gpui::MenuItem;

use super::*;

fn visible_labels(rows: &[MenuRow]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row {
            MenuRow::Item(item) => Some(item.label.clone()),
            MenuRow::Submenu { label, .. } => Some(label.clone()),
            MenuRow::Separator => None,
        })
        .collect()
}

fn labels_for(top: TopMenu) -> Vec<String> {
    visible_labels(&rows_for(top, &[], ShortcutPlatform::WindowsLinux))
}

#[test]
fn six_top_level_menus_share_one_ordered_spec() {
    assert_eq!(MENU_COUNT, 6);
    assert_eq!(menus().len(), MENU_COUNT);
    let titles: Vec<&str> = menus().iter().map(|menu| menu.top.title()).collect();
    assert_eq!(titles, ["文件", "编辑", "段落", "格式", "视图", "帮助"]);
    for (index, top) in TopMenu::ALL.iter().enumerate() {
        assert_eq!(top.index(), index);
        assert_eq!(menus()[index].top, *top);
        assert_eq!(menu_for(*top).top, *top);
    }
}

#[test]
fn file_menu_matches_contract_with_dynamic_recent_slot() {
    assert_eq!(
        labels_for(TopMenu::File),
        [
            "新建",
            "打开…",
            "打开文件夹…",
            "最近文件",
            "保存",
            "另存为…",
            "退出"
        ]
    );
    let rows = rows_for(TopMenu::File, &[], ShortcutPlatform::WindowsLinux);
    let recent = rows
        .iter()
        .find_map(|row| match row {
            MenuRow::Submenu { label, rows } => {
                assert_eq!(label, RECENT_FILES_LABEL);
                Some(rows)
            }
            _ => None,
        })
        .expect("recent files submenu slot");
    assert_eq!(recent.len(), 1);
    match &recent[0] {
        MenuRow::Item(item) => {
            assert_eq!(item.label, RECENT_FILES_EMPTY_LABEL);
            assert!(!item.enabled);
            assert!(item.command.is_none());
        }
        other => panic!("unexpected recent placeholder row: {other:?}"),
    }
}

#[test]
fn edit_menu_matches_contract() {
    assert_eq!(
        labels_for(TopMenu::Edit),
        [
            "撤销",
            "重做",
            "剪切",
            "复制",
            "粘贴",
            "全选",
            "查找…",
            "替换…",
            "命令面板"
        ]
    );
}

#[test]
fn paragraph_menu_matches_contract() {
    assert_eq!(
        labels_for(TopMenu::Paragraph),
        [
            "正文",
            "标题 1",
            "标题 2",
            "标题 3",
            "标题 4",
            "标题 5",
            "标题 6",
            "有序列表",
            "无序列表",
            "任务列表",
            "引用",
            "代码块",
            "分割线"
        ]
    );
}

#[test]
fn format_menu_matches_contract() {
    assert_eq!(
        labels_for(TopMenu::Format),
        ["加粗", "斜体", "删除线", "行内代码", "超链接", "清除格式"]
    );
}

#[test]
fn view_menu_matches_contract() {
    assert_eq!(
        labels_for(TopMenu::View),
        [
            "切换侧边栏",
            "大纲",
            "工作区搜索",
            "源码模式",
            "专注模式",
            "打字机模式",
            "禅模式",
            "切换亮/暗主题"
        ]
    );
}

#[test]
fn help_menu_matches_contract() {
    assert_eq!(
        labels_for(TopMenu::Help),
        [
            "Markdown 语法指南",
            "快捷键速查",
            "检查更新…",
            "打开日志目录",
            "关于 Typort"
        ]
    );
}

#[test]
fn every_menu_item_resolves_to_a_gpui_action() {
    for spec in menus() {
        for entry in spec.entries {
            if let MenuEntry::Item(action) = entry {
                let boxed = action.to_gpui_action();
                assert!(!boxed.name().is_empty(), "action name for {action:?}");
            }
        }
    }
    let command = MenuCommand::OpenRecent(PathBuf::from("/tmp/notes.md"));
    assert!(!command.to_gpui_action().name().is_empty());
    assert!(MenuAction::is_valid_heading(1));
    assert!(MenuAction::is_valid_heading(6));
    assert!(!MenuAction::is_valid_heading(0));
    assert!(!MenuAction::is_valid_heading(7));
}

#[test]
fn shortcut_hints_follow_platform_primary_modifier() {
    assert_eq!(
        shortcut_label(MenuAction::FileNew, ShortcutPlatform::WindowsLinux).as_deref(),
        Some("Ctrl+N")
    );
    assert_eq!(
        shortcut_label(MenuAction::FileNew, ShortcutPlatform::MacOs).as_deref(),
        Some("⌘N")
    );
    assert_eq!(
        shortcut_label(MenuAction::FileSaveAs, ShortcutPlatform::WindowsLinux).as_deref(),
        Some("Ctrl+Shift+S")
    );
    assert_eq!(
        shortcut_label(MenuAction::Quit, ShortcutPlatform::MacOs).as_deref(),
        Some("⌘Q")
    );
    assert_eq!(
        shortcut_label(MenuAction::Quit, ShortcutPlatform::WindowsLinux),
        None
    );
    assert_eq!(
        shortcut_label(MenuAction::SetHeading(3), ShortcutPlatform::WindowsLinux).as_deref(),
        Some("Ctrl+3")
    );
    assert_eq!(
        shortcut_label(MenuAction::SetHeading(9), ShortcutPlatform::WindowsLinux),
        None
    );
    assert_eq!(
        shortcut_label(MenuAction::ToggleFocusMode, ShortcutPlatform::MacOs).as_deref(),
        Some("F8")
    );
    assert_eq!(
        shortcut_label(
            MenuAction::ToggleTypewriterMode,
            ShortcutPlatform::WindowsLinux
        )
        .as_deref(),
        Some("F9")
    );
    assert_eq!(
        shortcut_label(MenuAction::ToggleZenMode, ShortcutPlatform::WindowsLinux).as_deref(),
        Some("Ctrl+Shift+Enter")
    );
    assert_eq!(
        shortcut_label(MenuAction::ToggleZenMode, ShortcutPlatform::MacOs).as_deref(),
        Some("⌘⇧↩")
    );
    assert_eq!(
        shortcut_label(MenuAction::ToggleSourceMode, ShortcutPlatform::WindowsLinux).as_deref(),
        Some("Ctrl+/")
    );
    assert_eq!(
        shortcut_label(MenuAction::CommandPalette, ShortcutPlatform::WindowsLinux).as_deref(),
        Some("Ctrl+Shift+P")
    );
    for unbound in [
        MenuAction::ShowOutline,
        MenuAction::ToggleTheme,
        MenuAction::OpenMarkdownGuide,
        MenuAction::OpenShortcutsGuide,
        MenuAction::OpenLogDir,
        MenuAction::ShowAbout,
        MenuAction::ClearFormat,
        MenuAction::InsertHr,
    ] {
        assert_eq!(
            shortcut_label(unbound, ShortcutPlatform::WindowsLinux),
            None,
            "{unbound:?}"
        );
    }
}

#[test]
fn recent_files_slot_expands_and_dispatches_paths() {
    let recent = vec![
        RecentFile {
            label: "a.md".to_owned(),
            path: PathBuf::from("/ws/a.md"),
        },
        RecentFile {
            label: "b.md".to_owned(),
            path: PathBuf::from("/ws/b.md"),
        },
    ];
    let rows = rows_for(TopMenu::File, &recent, ShortcutPlatform::WindowsLinux);
    let submenu = rows
        .iter()
        .find_map(|row| match row {
            MenuRow::Submenu { rows, .. } => Some(rows),
            _ => None,
        })
        .expect("recent files submenu");
    assert_eq!(visible_labels(submenu), ["a.md", "b.md"]);
    match &submenu[0] {
        MenuRow::Item(item) => {
            assert!(item.enabled);
            assert_eq!(
                item.command,
                Some(MenuCommand::OpenRecent(PathBuf::from("/ws/a.md")))
            );
        }
        other => panic!("unexpected recent row: {other:?}"),
    }
}

#[test]
fn native_menus_are_generated_from_the_same_spec() {
    let native = crate::menu_native::to_gpui_menus_for(&[], false);
    assert_eq!(native.len(), MENU_COUNT);
    let titles: Vec<&str> = native.iter().map(|menu| menu.name.as_ref()).collect();
    let spec_titles: Vec<&str> = menus().iter().map(|menu| menu.top.title()).collect();
    assert_eq!(titles, spec_titles);

    for (menu, spec) in native.iter().zip(menus()) {
        let expected: Vec<String> = spec
            .entries
            .iter()
            .filter_map(|entry| match entry {
                MenuEntry::Item(action) => Some(action.label()),
                _ => None,
            })
            .collect();
        let actual: Vec<String> = menu
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(actual, expected, "menu {}", menu.name);
    }

    let file = &native[TopMenu::File.index()];
    let recent = file
        .items
        .iter()
        .find_map(|item| match item {
            MenuItem::Submenu(menu) if menu.name.as_ref() == RECENT_FILES_LABEL => Some(menu),
            _ => None,
        })
        .expect("native recent files submenu");
    assert!(recent.disabled, "empty recent submenu is disabled");
}

#[test]
fn editor_owned_actions_are_classified_for_focus_routing() {
    // Every editor handler registered in `typort_editor::EditorView::render`
    // must be routed through the editor focus handle before dispatch.
    for action in [
        MenuAction::Undo,
        MenuAction::Redo,
        MenuAction::Cut,
        MenuAction::Copy,
        MenuAction::Paste,
        MenuAction::SelectAll,
        MenuAction::SetParagraph,
        MenuAction::SetHeading(2),
        MenuAction::InsertOrderedList,
        MenuAction::InsertBulletList,
        MenuAction::InsertTaskList,
        MenuAction::InsertQuote,
        MenuAction::InsertCodeBlock,
        MenuAction::InsertHr,
        MenuAction::ToggleBold,
        MenuAction::ToggleItalic,
        MenuAction::ToggleStrikethrough,
        MenuAction::ToggleInlineCode,
        MenuAction::InsertLink,
        MenuAction::ClearFormat,
        MenuAction::ToggleSourceMode,
        MenuAction::ToggleFocusMode,
        MenuAction::ToggleTypewriterMode,
    ] {
        assert!(action.is_editor_action(), "{action:?} must route to editor");
        assert!(MenuCommand::Action(action).requires_editor_focus());
    }
    // Shell actions are handled by `WorkspaceView` listeners on the root, which
    // stay on the dispatch path from any focused control.
    for action in [
        MenuAction::FileNew,
        MenuAction::FileOpen,
        MenuAction::OpenFolder,
        MenuAction::FileSave,
        MenuAction::FileSaveAs,
        MenuAction::Quit,
        MenuAction::OpenFind,
        MenuAction::OpenReplace,
        MenuAction::CommandPalette,
        MenuAction::ToggleSidebar,
        MenuAction::ShowOutline,
        MenuAction::WorkspaceSearch,
        MenuAction::ToggleZenMode,
        MenuAction::ToggleTheme,
        MenuAction::OpenMarkdownGuide,
        MenuAction::OpenShortcutsGuide,
        MenuAction::CheckForUpdates,
        MenuAction::OpenLogDir,
        MenuAction::ShowAbout,
    ] {
        assert!(!action.is_editor_action(), "{action:?} is shell-owned");
        assert!(!MenuCommand::Action(action).requires_editor_focus());
    }
    assert!(!MenuCommand::OpenRecent(PathBuf::from("/ws/a.md")).requires_editor_focus());
}
