//! Menu-bar event forwarding and menu/help/update action handlers for
//! [`WorkspaceView`].
//!
//! Kept as a child module of `workspace` so it can reach the view's private
//! state without turning fields public while `workspace.rs` stays minimal.
//! Online-update and help/about handlers live here to keep `workspace.rs`
//! below its source-size budget.

use std::path::Path;
use std::time::Duration;

use gpui::{ClickEvent, Context, Window};

use super::{UPDATE_FEEDBACK_TTL, WorkspaceView};
use crate::about_dialog::AboutInfo;
use crate::help_docs::HelpDoc;
use crate::menu_bar::MenuBarEvent;
use crate::menu_route;
use crate::menu_spec::{self, MenuCommand, OpenRecentFile};
use crate::sidebar::SidebarTab;
use crate::updater::{self, CheckOutcome, UpdatePhase};
use crate::{
    CheckForUpdates, ClearRecentFiles, InstallUpdate, OpenLogDir, OpenMarkdownGuide,
    OpenShortcutsGuide, ShowAbout, ShowOutline,
};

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

    // ---------------------------------------------------------------------
    // Recent files (文件 → 最近文件)
    // ---------------------------------------------------------------------

    /// Rebuilds the native platform menus with the current recent-files list.
    pub(super) fn sync_native_menus(&self, cx: &mut Context<Self>) {
        cx.set_menus(menu_spec::to_gpui_menus_with(
            &self.recent_files.menu_entries(),
        ));
    }

    /// Records an opened/saved path in `recent_files.toml` and refreshes the
    /// native menu submenu when the store accepted it.
    pub(super) fn remember_recent_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.recent_files.record(path.to_path_buf()) {
            self.sync_native_menus(cx);
        }
    }

    pub(super) fn on_clear_recent_files(
        &mut self,
        _: &ClearRecentFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recent_files.clear();
        self.sync_native_menus(cx);
        self.show_transient_notice("已清空最近文件记录", window, cx);
    }

    // ---------------------------------------------------------------------
    // Sidebar / outline actions
    // ---------------------------------------------------------------------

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

    /// Sidebar Files-header `＋新建` button → fresh untitled document.
    pub(crate) fn on_sidebar_file_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_untitled(window, cx);
    }

    // ---------------------------------------------------------------------
    // Built-in help manuals (#4)
    // ---------------------------------------------------------------------

    /// Opens a built-in manual as a virtual editor document (no disk path, so
    /// `保存` routes through `另存为` and never overwrites bundled resources).
    pub(super) fn open_help_doc(
        &mut self,
        doc: HelpDoc,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Flush a dirty on-disk document first: replacing the editor cancels
        // any pending autosave, so a failed flush must abort the switch and
        // keep the original document + error visible.
        if !self.save_before_switch(window, cx) {
            return;
        }
        let theme = self.theme.clone();
        let writing_modes = {
            let editor = self.editor.read(cx);
            (editor.focus_mode(), editor.typewriter_mode())
        };
        let editor = Self::make_editor(doc.content, &theme, window, cx);
        self.install_editor(editor, window, cx);
        self.stats = Self::stats_for(&self.editor, cx);
        self.last_version = self.editor.read(cx).state().buffer().version();
        self.ime_marked = self.editor.read(cx).state().ime().is_marked();
        self.state.set_builtin(doc.file_name);
        self.restore_zen_writing_modes(writing_modes, cx);
        self.cancel_autosave();
        self.text_marked = None;
        self.sidebar.set_active_file(None);
        self.sidebar.on_viewport_byte(0);
        self.sync_sidebar_outline(cx);
        self.sync_find_for_document(cx);
        self.focus_editor(window, cx);
        self.sync_window_title(window);
        self.show_transient_notice(
            format!(
                "已打开内置手册「{}」（Mod+/ 切换源码对照，Mod+S 另存为）",
                doc.title
            ),
            window,
            cx,
        );
        cx.notify();
    }

    pub(super) fn on_open_markdown_guide(
        &mut self,
        _: &OpenMarkdownGuide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_help_doc(crate::help_docs::MARKDOWN_GUIDE, window, cx);
    }

    pub(super) fn on_open_shortcuts_guide(
        &mut self,
        _: &OpenShortcutsGuide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_help_doc(crate::help_docs::SHORTCUTS_GUIDE, window, cx);
    }

    // ---------------------------------------------------------------------
    // About dialog / log directory
    // ---------------------------------------------------------------------

    pub(super) fn on_open_log_dir(
        &mut self,
        _: &OpenLogDir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_log_directory(window, cx);
    }

    fn open_log_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = crate::crash_log::log_path()
            .parent()
            .map(Path::to_path_buf)
            .filter(|dir| !dir.as_os_str().is_empty())
        else {
            self.show_transient_notice("无法定位日志目录", window, cx);
            return;
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.show_transient_notice(
                format!("无法创建日志目录 {}：{err}", dir.display()),
                window,
                cx,
            );
            return;
        }
        cx.open_with_system(&dir);
        self.show_transient_notice(format!("日志目录：{}", dir.display()), window, cx);
    }

    pub(super) fn on_show_about(
        &mut self,
        _: &ShowAbout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.about_info = AboutInfo::current();
        self.about_open = true;
        // Take over the overlay layer: dismiss the dropdown/palette, then
        // move focus into the dialog so `Esc`/`DismissOverlay` and `Tab` work
        // inside `OVERLAY_CONTEXT`.
        self.palette.close();
        self.text_marked = None;
        self.on_menu_bar_event(MenuBarEvent::Dismiss, cx);
        window.focus(&self.about_focus.close, cx);
        cx.notify();
    }

    pub(crate) fn close_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.about_open {
            return;
        }
        self.about_open = false;
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(crate) fn on_about_backdrop_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_about(window, cx);
    }

    pub(crate) fn on_about_close_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_about(window, cx);
    }

    pub(crate) fn on_about_open_repo_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = self.about_info.repo_url.clone();
        if url.trim().is_empty() {
            self.show_transient_notice("仓库地址为空", window, cx);
            return;
        }
        cx.open_url(&url);
        self.show_transient_notice(format!("正在打开仓库：{url}"), window, cx);
    }

    pub(crate) fn on_about_open_log_dir_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_about(window, cx);
        self.open_log_directory(window, cx);
    }

    pub(crate) fn on_about_check_updates_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_about(window, cx);
        self.start_update_check(true, window, cx);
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

    // ---------------------------------------------------------------------
    // Online updater: silent startup check, manual check / one-click install
    // and the persistent status-bar chip.
    // ---------------------------------------------------------------------

    /// Shows one-shot update feedback (up-to-date / failure) and clears it
    /// after [`UPDATE_FEEDBACK_TTL`] unless a newer action superseded it.
    fn show_update_feedback(
        &mut self,
        phase: UpdatePhase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_phase = phase;
        self.update_feedback_generation = self.update_feedback_generation.wrapping_add(1);
        let generation = self.update_feedback_generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(UPDATE_FEEDBACK_TTL).await;
            let _ = this.update_in(cx, |this, _window, cx| {
                if this.update_feedback_generation == generation && this.update_phase.is_transient()
                {
                    this.update_phase = UpdatePhase::Idle;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Queries GitHub Releases off the UI thread. The startup check is silent
    /// (failures and "up to date" leave the status-bar chip on the version);
    /// a manual check surfaces checking / up-to-date / failure feedback.
    pub(super) fn start_update_check(
        &mut self,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.update_phase.is_busy() {
            return;
        }
        let Some(target) = updater::current_target() else {
            if manual {
                self.show_update_feedback(
                    UpdatePhase::Failed("当前平台不支持在线升级".to_owned()),
                    window,
                    cx,
                );
            }
            return;
        };
        let current = updater::current_version();
        let url = updater::api_url();
        let token = updater::github_token();
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        let generation = self.update_check_generation;
        if manual {
            // Invalidate any pending feedback fade before entering Checking.
            self.update_feedback_generation = self.update_feedback_generation.wrapping_add(1);
            self.update_phase = UpdatePhase::Checking;
            cx.notify();
        }
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    updater::check_for_update(&current, target, &url, token.as_deref())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.update_check_generation != generation {
                    return;
                }
                match result {
                    Ok(CheckOutcome::UpToDate { current }) => {
                        if manual {
                            this.show_update_feedback(UpdatePhase::UpToDate(current), window, cx);
                        }
                    }
                    Ok(CheckOutcome::Available(candidate)) => {
                        this.update_phase = UpdatePhase::Available(candidate);
                        cx.notify();
                    }
                    Err(message) => {
                        if manual {
                            this.show_update_feedback(UpdatePhase::Failed(message), window, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Downloads, verifies and swaps in the available update off the UI thread,
    /// then quits the old process after the replacement was spawned.
    pub(super) fn start_update_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_phase.is_busy() {
            return;
        }
        let Some(candidate) = self.update_phase.available().cloned() else {
            self.show_update_feedback(
                UpdatePhase::Failed("当前没有可安装的更新".to_owned()),
                window,
                cx,
            );
            return;
        };
        let Ok(current_exe) = std::env::current_exe() else {
            self.show_update_feedback(
                UpdatePhase::Failed("无法定位当前可执行文件".to_owned()),
                window,
                cx,
            );
            return;
        };
        let version = candidate.version.clone();
        let token = updater::github_token();
        // Ignore results from any check still in flight while installing.
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        self.update_feedback_generation = self.update_feedback_generation.wrapping_add(1);
        self.update_phase = UpdatePhase::Downloading(version.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    updater::download_and_install(&candidate, &current_exe, token.as_deref())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.update_phase = UpdatePhase::Installing(version);
                    cx.notify();
                    // The replacement binary was spawned; exit the old process.
                    cx.quit();
                }
                Err(message) => {
                    this.show_update_feedback(UpdatePhase::Failed(message), window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn on_check_for_updates(
        &mut self,
        _: &CheckForUpdates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_update_check(true, window, cx);
    }

    pub(super) fn on_install_update(
        &mut self,
        _: &InstallUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_update_install(window, cx);
    }

    /// Persistent status-bar version/update chip: check when idle/up-to-date,
    /// retry on failure, one-click install when a release is available.
    pub(super) fn on_update_badge_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.update_phase.available().is_some() {
            self.start_update_install(window, cx);
        } else {
            self.start_update_check(true, window, cx);
        }
        self.focus_editor(window, cx);
    }
}
