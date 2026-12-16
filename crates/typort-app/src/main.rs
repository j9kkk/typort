#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Typort desktop entry point.
//!
//! Boots the native GPUI application, registers the global file shortcuts and
//! system menus (macOS `Cmd` / Windows & Linux `Ctrl`), then opens the
//! [`WorkspaceView`] window with an optional Markdown path from the command
//! line. The editor-local shortcuts (`Mod+/` source toggle, undo/redo,
//! `Mod+B/I/K/1..6/0`) come from [`typort_editor::key_bindings`].

mod about_dialog;
mod app_icon;
mod crash_log;
mod file_ops;
mod find_bar;
mod help_docs;
mod menu_bar;
mod menu_native;
mod menu_route;
mod menu_spec;
mod palette;
mod recent_files;
mod sidebar;
mod statusbar;
mod text_field;
mod titlebar;
mod updater;
mod workspace;

use gpui::{
    App, Bounds, KeyBinding, Pixels, WindowBounds, WindowOptions, actions, point, prelude::*, px,
    size,
};
use workspace::{OVERLAY_CONTEXT, WORKSPACE_CONTEXT, WorkspaceView};

actions!(
    typort_app,
    [
        FileNew,
        FileOpen,
        FileSave,
        FileSaveAs,
        ToggleSidebar,
        OpenFolder,
        WorkspaceSearch,
        ToggleTheme,
        Quit,
        OpenFind,
        OpenReplace,
        QuickOpen,
        CommandPalette,
        ToggleZenMode,
        DismissOverlay,
        CheckForUpdates,
        InstallUpdate,
        OpenMarkdownGuide,
        OpenShortcutsGuide,
        OpenLogDir,
        ShowAbout,
        ShowOutline,
        ClearRecentFiles
    ]
);

fn main() {
    crash_log::install_panic_hook();
    // Drop the `<exe>.old` backup left by a previous in-place update.
    updater::cleanup_stale_backup();
    let startup = file_ops::startup_document(std::env::args().skip(1));

    gpui_platform::application().run(move |cx: &mut App| {
        cx.activate(true);
        cx.bind_keys(app_key_bindings());
        cx.set_menus(menu_spec::to_gpui_menus());
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

        let bounds = Bounds::centered(None, size(px(980.0), px(720.0)), cx);
        cx.open_window(window_options(bounds), move |window, cx| {
            let startup = startup.clone();
            cx.new(|cx| WorkspaceView::new(startup, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

/// Window configuration: transparent custom titlebar on macOS/Windows,
/// native server-side decorations on Linux, with a labeled custom titlebar.
fn window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    let custom_titlebar = cfg!(any(target_os = "macos", target_os = "windows"));
    let traffic_light_position = if cfg!(target_os = "macos") {
        Some(point(px(12.0), px(12.0)))
    } else {
        None
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("Typort".into()),
            appears_transparent: custom_titlebar,
            traffic_light_position,
        }),
        ..Default::default()
    }
}

/// macOS `Quit Typort` shortcut, matching the `Typort → Quit Typort` menu item.
/// Non-macOS builds expose Quit under `File → Quit` without a dedicated binding.
pub const fn quit_shortcut(macos: bool) -> Option<&'static str> {
    if macos { Some("cmd-q") } else { None }
}

/// Workspace-level `Mod+/` binding so the source-mode toggle keeps working
/// when a chrome control (rather than the editor canvas) owns focus.
pub const fn workspace_source_toggle_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-/" } else { "ctrl-/" }
}

/// `Mod+Shift+L`: collapse/expand the Typora-style left sidebar.
pub const fn toggle_sidebar_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-shift-l" } else { "ctrl-shift-l" }
}

/// `Mod+Shift+O`: pick a folder as the active workspace root.
pub const fn open_folder_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-shift-o" } else { "ctrl-shift-o" }
}

/// `Mod+Shift+F`: expand the sidebar on the Search tab and focus its field.
pub const fn workspace_search_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-shift-f" } else { "ctrl-shift-f" }
}

/// `Mod+F`: open the floating find bar (and focus its query field).
pub const fn open_find_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-f" } else { "ctrl-f" }
}

/// `Mod+H`: open the floating find/replace bar (replace row visible). On
/// macOS `Cmd+H` is the system "Hide" shortcut, so the binding still lives in
/// the workspace keymap as the card contract requires.
pub const fn open_replace_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-h" } else { "ctrl-h" }
}

/// `Mod+P`: Quick Open (workspace Markdown files, fuzzy subsequence).
pub const fn quick_open_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-p" } else { "ctrl-p" }
}

/// `Mod+Shift+P`: Command Palette (same overlay, command mode).
pub const fn command_palette_keystroke(macos: bool) -> &'static str {
    if macos { "cmd-shift-p" } else { "ctrl-shift-p" }
}

/// `Mod+Shift+Enter`: toggle Zen mode (hide titlebar/sidebar/statusbar).
pub const fn toggle_zen_keystroke(macos: bool) -> &'static str {
    if macos {
        "cmd-shift-enter"
    } else {
        "ctrl-shift-enter"
    }
}

/// `Esc` only fires `DismissOverlay` inside the overlay containers; the
/// workspace root key listener routes the same priority as a bubble fallback
/// when focus is elsewhere (Zen-only, or focus on a shell control).
pub const fn dismiss_overlay_keystroke() -> &'static str {
    "escape"
}

/// Global shortcuts owned by the shell: File actions, sidebar actions and the
/// M2 overlay/Zen actions (find, replace, quick open, command palette, Zen)
/// use the platform primary modifier; workspace-level source toggle backs up
/// the editor binding; `DismissOverlay` (`Esc`) is scoped to
/// [`OVERLAY_CONTEXT`]; macOS binds Cmd+Q to Quit. Editor-local bindings are
/// appended untouched.
fn app_key_bindings() -> Vec<KeyBinding> {
    app_key_bindings_for(cfg!(target_os = "macos"))
}

fn app_key_bindings_for(macos: bool) -> Vec<KeyBinding> {
    macro_rules! file_bindings {
        ($prefix:literal) => {
            vec![
                KeyBinding::new(concat!($prefix, "n"), FileNew, None),
                KeyBinding::new(concat!($prefix, "o"), FileOpen, None),
                KeyBinding::new(concat!($prefix, "s"), FileSave, None),
                KeyBinding::new(concat!($prefix, "shift-s"), FileSaveAs, None),
            ]
        };
    }

    let mut bindings = if macos {
        file_bindings!("cmd-")
    } else {
        file_bindings!("ctrl-")
    };
    bindings.extend(typort_editor::key_bindings());
    bindings.push(KeyBinding::new(
        workspace_source_toggle_keystroke(macos),
        typort_editor::ToggleSourceMode,
        Some(WORKSPACE_CONTEXT),
    ));
    bindings.push(KeyBinding::new(
        toggle_sidebar_keystroke(macos),
        ToggleSidebar,
        None,
    ));
    bindings.push(KeyBinding::new(
        open_folder_keystroke(macos),
        OpenFolder,
        None,
    ));
    bindings.push(KeyBinding::new(
        workspace_search_keystroke(macos),
        WorkspaceSearch,
        None,
    ));
    bindings.push(KeyBinding::new(open_find_keystroke(macos), OpenFind, None));
    bindings.push(KeyBinding::new(
        open_replace_keystroke(macos),
        OpenReplace,
        None,
    ));
    bindings.push(KeyBinding::new(
        quick_open_keystroke(macos),
        QuickOpen,
        None,
    ));
    bindings.push(KeyBinding::new(
        command_palette_keystroke(macos),
        CommandPalette,
        None,
    ));
    bindings.push(KeyBinding::new(
        toggle_zen_keystroke(macos),
        ToggleZenMode,
        None,
    ));
    bindings.push(KeyBinding::new(
        dismiss_overlay_keystroke(),
        DismissOverlay,
        Some(OVERLAY_CONTEXT),
    ));
    if let Some(keystroke) = quit_shortcut(macos) {
        bindings.push(KeyBinding::new(keystroke, Quit, None));
    }
    bindings
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Menu, MenuItem};

    fn menu_named<'a>(menus: &'a [Menu], name: &str) -> Option<&'a Menu> {
        menus.iter().find(|menu| menu.name.as_ref() == name)
    }

    #[test]
    fn shell_bindings_add_file_sidebar_workspace_and_quit_shortcuts() {
        let editor = typort_editor::key_bindings();
        // File New/Open/Save/SaveAs (4) + ToggleSidebar/OpenFolder/
        // WorkspaceSearch (3) + workspace-level Mod+/ (1) + OpenFind/
        // OpenReplace/QuickOpen/CommandPalette/ToggleZenMode/DismissOverlay
        // (6) (+ Cmd+Q on macOS).
        assert_eq!(
            app_key_bindings_for(false).len(),
            editor.len() + 4 + 3 + 1 + 6,
            "non-macOS shell bindings"
        );
        assert_eq!(
            app_key_bindings_for(true).len(),
            editor.len() + 4 + 3 + 1 + 6 + 1,
            "macOS shell bindings include Cmd+Q"
        );
        assert_eq!(
            app_key_bindings().len(),
            editor.len() + 4 + 3 + 1 + 6 + usize::from(cfg!(target_os = "macos"))
        );
    }

    #[test]
    fn overlay_and_zen_shortcuts_match_card_contract() {
        assert_eq!(open_find_keystroke(false), "ctrl-f");
        assert_eq!(open_find_keystroke(true), "cmd-f");
        assert_eq!(open_replace_keystroke(false), "ctrl-h");
        assert_eq!(open_replace_keystroke(true), "cmd-h");
        assert_eq!(quick_open_keystroke(false), "ctrl-p");
        assert_eq!(quick_open_keystroke(true), "cmd-p");
        assert_eq!(command_palette_keystroke(false), "ctrl-shift-p");
        assert_eq!(command_palette_keystroke(true), "cmd-shift-p");
        assert_eq!(toggle_zen_keystroke(false), "ctrl-shift-enter");
        assert_eq!(toggle_zen_keystroke(true), "cmd-shift-enter");
        assert_eq!(dismiss_overlay_keystroke(), "escape");
        assert_eq!(OVERLAY_CONTEXT, "TyportOverlay");
    }

    #[test]
    fn sidebar_shortcuts_match_card_contract() {
        assert_eq!(toggle_sidebar_keystroke(false), "ctrl-shift-l");
        assert_eq!(toggle_sidebar_keystroke(true), "cmd-shift-l");
        assert_eq!(open_folder_keystroke(false), "ctrl-shift-o");
        assert_eq!(open_folder_keystroke(true), "cmd-shift-o");
        assert_eq!(workspace_search_keystroke(false), "ctrl-shift-f");
        assert_eq!(workspace_search_keystroke(true), "cmd-shift-f");
    }

    #[test]
    fn macos_quit_menu_shortcut_is_cmd_q() {
        assert_eq!(quit_shortcut(true), Some("cmd-q"));
        assert_eq!(quit_shortcut(false), None);
        let menus = menu_spec::to_gpui_menus();
        let file = menu_named(&menus, "文件").expect("文件 menu");
        let labels: Vec<&str> = file
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"退出"), "{labels:?}");
    }

    #[test]
    fn workspace_source_toggle_shortcut_uses_primary_modifier() {
        assert_eq!(workspace_source_toggle_keystroke(true), "cmd-/");
        assert_eq!(workspace_source_toggle_keystroke(false), "ctrl-/");
        assert_eq!(WORKSPACE_CONTEXT, "TyportWorkspace");
    }

    #[test]
    fn crash_log_path_targets_crash_log_file() {
        let path = crash_log::log_path();
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("crash.log")
        );
    }

    #[test]
    fn menus_cover_six_chinese_menus_from_shared_spec() {
        let menus = menu_spec::to_gpui_menus();
        let names: Vec<&str> = menus.iter().map(|menu| menu.name.as_ref()).collect();
        let six = ["文件", "编辑", "段落", "格式", "视图", "帮助"];
        if cfg!(target_os = "macos") {
            let mut expected = vec![menu_native::APP_MENU_NAME];
            expected.extend(six);
            assert_eq!(names, expected, "macOS leads with the Typort app menu");
        } else {
            assert_eq!(names, six);
        }

        let file = menu_named(&menus, "文件").expect("文件 menu");
        let file_actions: Vec<&str> = file
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect();
        assert!(file_actions.contains(&"新建"), "{file_actions:?}");
        assert!(file_actions.contains(&"打开…"), "{file_actions:?}");
        assert!(file_actions.contains(&"保存"), "{file_actions:?}");
        assert!(
            file.items.iter().any(|item| matches!(
                item,
                MenuItem::Submenu(menu) if menu.name.as_ref() == menu_spec::RECENT_FILES_LABEL
            )),
            "最近文件 dynamic slot missing"
        );

        let edit = menu_named(&menus, "编辑").expect("编辑 menu");
        let edit_actions: Vec<&str> = edit
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            edit_actions,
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

        let paragraph = menu_named(&menus, "段落").expect("段落 menu");
        assert_eq!(paragraph.items.len(), 15);
        let format = menu_named(&menus, "格式").expect("格式 menu");
        assert_eq!(format.items.len(), 8);

        let view = menu_named(&menus, "视图").expect("视图 menu");
        let view_actions: Vec<&str> = view
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect();
        for expected in ["切换侧边栏", "大纲", "工作区搜索", "源码模式", "禅模式"]
        {
            assert!(
                view_actions.contains(&expected),
                "{expected} missing: {view_actions:?}"
            );
        }

        let help = menu_named(&menus, "帮助").expect("帮助 menu");
        let help_actions: Vec<&str> = help
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect();
        assert!(help_actions.contains(&"检查更新…"), "{help_actions:?}");
        assert!(help_actions.contains(&"打开日志目录"), "{help_actions:?}");
        assert!(help_actions.contains(&"关于 Typort"), "{help_actions:?}");
    }
}
