//! Menu-bar event forwarding and menu action handlers for [`WorkspaceView`].
//!
//! Kept as a child module of `workspace` so it can reach the view's private
//! state without turning fields public while `workspace.rs` stays minimal.

use std::path::Path;
use std::time::Duration;

use gpui::{Context, Window};

use super::WorkspaceView;
use crate::menu_bar::MenuBarEvent;
use crate::menu_route;
use crate::menu_spec::{MenuCommand, OpenRecentFile};
use crate::sidebar::SidebarTab;
use crate::{OpenLogDir, OpenMarkdownGuide, OpenShortcutsGuide, ShowAbout, ShowOutline};

impl WorkspaceView {
    /// Runs one chosen dropdown command: closes the dropdown, moves focus back
    /// to the editor for editor-owned commands (GPUI dispatches an action to
    /// the focused node and its ancestors only, so a command picked while the
    /// sidebar, find bar or status bar owns focus would otherwise be dropped),
    /// then dispatches the shared GPUI action through the window — the same
    /// action the native macOS menu invokes.
    pub(crate) fn on_menu_command(
        &mut self,
        command: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_menu_bar_event(MenuBarEvent::Dismiss, cx);
        if menu_route::requires_editor_focus(&command) {
            self.focus_editor(window, cx);
        }
        window.dispatch_action(command.to_gpui_action(), cx);
    }

    /// Shows a status-bar hint that fades after a short delay unless a newer
    /// notice/hint replaced it in the meantime.
    pub(super) fn show_transient_notice(
        &mut self,
        message: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.set_notice(message);
        self.notice_generation = self.notice_generation.wrapping_add(1);
        let generation = self.notice_generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2_600))
                .await;
            let _ = this.update_in(cx, |this, _window, cx| {
                if this.notice_generation == generation {
                    this.state.clear_notice();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Single event forwarder for the titlebar menu bar: open/switch/hover/
    /// submenu/dismiss state lives in `menu_bar::MenuBarState`.
    pub(crate) fn on_menu_bar_event(&mut self, event: MenuBarEvent, cx: &mut Context<Self>) {
        if self.menu_bar.apply(event) {
            cx.notify();
        }
    }

    pub(super) fn on_show_outline(
        &mut self,
        _: &ShowOutline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.is_zen_mode() {
            return;
        }
        self.sidebar.set_visible(true);
        self.sidebar.select_tab(SidebarTab::Outline);
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(super) fn on_open_markdown_guide(
        &mut self,
        _: &OpenMarkdownGuide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_transient_notice("Markdown 语法指南：内置手册即将上线", window, cx);
    }

    pub(super) fn on_open_shortcuts_guide(
        &mut self,
        _: &OpenShortcutsGuide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_transient_notice("快捷键速查：内置手册即将上线", window, cx);
    }

    pub(super) fn on_open_log_dir(
        &mut self,
        _: &OpenLogDir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = crate::crash_log::log_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let _ = std::fs::create_dir_all(&dir);
        let launcher = if cfg!(target_os = "windows") {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let opened = std::process::Command::new(launcher)
            .arg(&dir)
            .spawn()
            .is_ok();
        let label = if opened {
            "已打开日志目录"
        } else {
            "日志目录"
        };
        self.show_transient_notice(format!("{label}：{}", dir.display()), window, cx);
    }

    pub(super) fn on_show_about(
        &mut self,
        _: &ShowAbout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let version = env!("CARGO_PKG_VERSION");
        self.show_transient_notice(
            format!("Typort {version} — 极简 Markdown 编辑器"),
            window,
            cx,
        );
    }

    pub(super) fn on_open_recent_file(
        &mut self,
        action: &OpenRecentFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_menu_bar_event(MenuBarEvent::Dismiss, cx);
        let _ = self.open_path(action.path.clone(), window, cx);
    }
}
