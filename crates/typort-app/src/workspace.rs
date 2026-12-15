//! The Typort workspace shell: minimal titlebar + editor canvas + status bar.
//!
//! Owns the pure [`WorkspaceState`], the [`EditorView`] entity, live
//! [`StatsSummary`] counters, autosave debounce scheduling and the file action
//! handlers (New / Open / Save / Save As). File dialogs and atomic disk I/O
//! live in [`crate::file_ops`]; titlebar and statusbar rendering live in their
//! own modules so every visual token comes from [`ThemeTokens`].

use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, FocusHandle, FontFallbacks, FontWeight, Hsla, IntoElement,
    Render, Rgba, Subscription, Window, div, font, px,
};
use typort_core::{FileDocument, LineEnding};
use typort_editor::{EditorEvent, EditorState, EditorView, ToggleSourceMode, ViewMode};
use typort_theme::{Color, ThemeMode, ThemeTokens};

use crate::file_ops::{self, AutoSaveTimer, StartupDocument};
use crate::statusbar::{self, StatsSummary, StatusbarFocusHandles, StatusbarModel};
use crate::titlebar::{self, TitlebarModel, TitlebarPlatform};
use crate::{FileNew, FileOpen, FileSave, FileSaveAs, ToggleTheme};

/// Application name used in OS window titles and menus.
pub const APP_NAME: &str = "Typort";

/// Key context for shell-level shortcuts that must keep working while chrome
/// controls (status bar buttons, titlebar chip) temporarily own focus. The
/// editor canvas nests its own `TyportEditor` context inside this one.
pub const WORKSPACE_CONTEXT: &str = "TyportWorkspace";

/// File name shown before the document is bound to a path.
pub const DEFAULT_FILE_NAME: &str = "Untitled.md";

/// Marker appended to the OS window title while the document is dirty.
pub const WINDOW_DIRTY_MARKER: &str = " *";

/// Platform-independent document + chrome state, unit-tested without GPUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceState {
    path: Option<PathBuf>,
    display_name: String,
    line_ending: LineEnding,
    dirty: bool,
    mode: ViewMode,
    theme_mode: ThemeMode,
    stats_open: bool,
    error: Option<String>,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self::new_untitled()
    }
}

impl WorkspaceState {
    /// Fresh unsaved document: `Untitled.md`, LF endings, Live mode, Light theme.
    pub fn new_untitled() -> Self {
        Self {
            path: None,
            display_name: DEFAULT_FILE_NAME.to_owned(),
            line_ending: typort_core::LineEnding::Lf,
            dirty: false,
            mode: ViewMode::Live,
            theme_mode: ThemeMode::Light,
            stats_open: false,
            error: None,
        }
    }

    /// Document loaded from `path`, preserving its line ending.
    pub fn from_loaded(path: PathBuf, line_ending: typort_core::LineEnding) -> Self {
        let mut state = Self::new_untitled();
        state.set_loaded(path, line_ending);
        state
    }

    /// Associated disk path, once the document has been opened or saved.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// File name shown in the titlebar and OS window title.
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// Line ending restored on save (`LF` untouched, `CRLF` preserved).
    pub fn line_ending(&self) -> typort_core::LineEnding {
        self.line_ending
    }

    /// Whether there are unsaved edits.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Whether the canvas is in Source mode (shows the `Source Code ×` chip).
    pub fn is_source_mode(&self) -> bool {
        matches!(self.mode, ViewMode::Source)
    }

    /// Active light/dark theme.
    pub fn theme_mode(&self) -> ThemeMode {
        self.theme_mode
    }

    /// Whether the word-count details popover is open.
    pub fn stats_open(&self) -> bool {
        self.stats_open
    }

    /// Latest non-fatal file error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Records an edit: marks the document dirty.
    pub fn mark_changed(&mut self) {
        self.dirty = true;
    }

    /// Records a successful save: clears dirty and any stale error.
    pub fn mark_saved(&mut self) {
        self.dirty = false;
        self.error = None;
    }

    /// Binds the state to a freshly loaded document.
    pub fn set_loaded(&mut self, path: PathBuf, line_ending: typort_core::LineEnding) {
        self.path = Some(path);
        self.display_name = display_name_or_default(self.path.as_deref());
        self.line_ending = line_ending;
        self.dirty = false;
        self.mode = ViewMode::Live;
        self.stats_open = false;
        self.error = None;
    }

    /// Binds a newly created Save As file without resetting mode or line endings
    /// beyond what the save already wrote.
    pub fn associate_path(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.display_name = display_name_or_default(self.path.as_deref());
        self.dirty = false;
        self.error = None;
    }

    /// Resets to a blank untitled document (File → New) while keeping the
    /// active light/dark theme.
    pub fn reset_untitled(&mut self) {
        let theme_mode = self.theme_mode;
        *self = Self::new_untitled();
        self.theme_mode = theme_mode;
    }

    /// Updates the canvas view mode (driven by `EditorEvent::ModeChanged`).
    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
    }

    /// Returns whether the mode chip should be rendered.
    pub fn chip_visible(&self) -> bool {
        self.is_source_mode()
    }

    /// Flips light/dark theme and returns the new mode.
    pub fn toggle_theme(&mut self) -> ThemeMode {
        self.theme_mode = self.theme_mode.toggled();
        self.theme_mode
    }

    /// Toggles the word-count details popover.
    pub fn toggle_stats_open(&mut self) -> bool {
        self.stats_open = !self.stats_open;
        self.stats_open
    }

    /// Shows a non-fatal file error in the status bar.
    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
    }

    /// Whether autosave should be armed: associated path + dirty document.
    pub fn should_autosave(&self) -> bool {
        AutoSaveTimer::should_autosave(self.path.as_deref(), self.dirty)
    }

    /// OS window title, with a dirty marker while unsaved.
    pub fn window_title(&self) -> String {
        let dirty = if self.dirty { WINDOW_DIRTY_MARKER } else { "" };
        format!("{APP_NAME} — {}{}", self.display_name, dirty)
    }
}

/// File name from `path`, or `Untitled.md` when missing/non-Unicode.
pub fn display_name_or_default(path: Option<&Path>) -> String {
    path.and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_FILE_NAME.to_owned())
}

/// Pure effect of one `EditorEvent::Changed` notification on dirty/autosave
/// state. Kept free of GPUI so IME pre-edit and debounce semantics are unit
/// tested directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditSignal {
    /// Buffer content changed: mark dirty and update the window title.
    pub mark_dirty: bool,
    /// Drop any pending autosave (IME pre-edit must never reach disk).
    pub cancel_autosave: bool,
    /// (Re)arm the 1.5s debounce timer.
    pub schedule_autosave: bool,
}

/// Classifies a `Changed` event from the editor.
///
/// * `version_changed` — the buffer revision moved (edit, undo/redo, IME
///   pre-edit update).
/// * `was_marked` / `is_marked` — IME composition state before/after the
///   event. While marked text is active, no autosave may run; when a
///   composition commits or is unmarked (even if the buffer revision did not
///   change, since unmark only finalizes the pre-edit), autosave is re-armed.
pub fn edit_signal(version_changed: bool, was_marked: bool, is_marked: bool) -> EditSignal {
    let ime_ended = was_marked && !is_marked;
    EditSignal {
        mark_dirty: version_changed,
        cancel_autosave: is_marked,
        schedule_autosave: !is_marked && (version_changed || ime_ended),
    }
}

/// GPUI view hosting the editor canvas, titlebar and status bar.
pub struct WorkspaceView {
    state: WorkspaceState,
    editor: Entity<EditorView>,
    theme: ThemeTokens,
    stats: StatsSummary,
    last_version: u64,
    ime_marked: bool,
    autosave_timer: AutoSaveTimer,
    autosave_generation: u64,
    editor_subscription: Subscription,
    root_focus: FocusHandle,
    mode_chip_focus: FocusHandle,
    statusbar_focus: StatusbarFocusHandles,
    titlebar_platform: TitlebarPlatform,
}

impl WorkspaceView {
    /// Builds the workspace from a startup document (CLI path or blank).
    pub fn new(startup: StartupDocument, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let StartupDocument {
            path,
            document,
            error,
        } = startup;
        let theme = ThemeTokens::for_mode(ThemeMode::Light);
        let mut state = match &path {
            Some(path) => WorkspaceState::from_loaded(path.clone(), document.line_ending),
            None => WorkspaceState::new_untitled(),
        };
        if let Some(error) = error {
            state.set_error(error);
        }

        let editor = Self::make_editor(&document.text, &theme, window, cx);
        let editor_subscription =
            cx.subscribe_in(&editor, window, |this, _editor, event, window, cx| {
                this.on_editor_event(event, window, cx);
            });
        let stats = Self::stats_for(&editor, cx);
        let last_version = editor.read(cx).state().buffer().version();
        let ime_marked = editor.read(cx).state().ime().is_marked();

        let root_focus = cx.focus_handle();
        let mode_chip_focus = cx.focus_handle();
        let statusbar_focus = StatusbarFocusHandles {
            source_toggle: cx.focus_handle(),
            theme_toggle: cx.focus_handle(),
            stats_toggle: cx.focus_handle(),
        };

        let view = Self {
            state,
            editor,
            theme,
            stats,
            last_version,
            ime_marked,
            autosave_timer: AutoSaveTimer::new(),
            autosave_generation: 0,
            editor_subscription,
            root_focus,
            mode_chip_focus,
            statusbar_focus,
            titlebar_platform: TitlebarPlatform::current(),
        };
        view.sync_window_title(window);
        view.focus_editor(window, cx);
        view
    }

    fn make_editor(
        text: &str,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        let theme = theme.clone();
        cx.new(|cx| {
            let mut editor = EditorView::new(text, window, cx);
            editor.set_theme(theme, cx);
            editor
        })
    }

    fn stats_for(editor: &Entity<EditorView>, cx: &App) -> StatsSummary {
        let state = editor.read(cx).state();
        StatsSummary::compute(state.text(), selected_text(state))
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    fn sync_window_title(&self, window: &mut Window) {
        window.set_window_title(&self.state.window_title());
    }

    fn cancel_autosave(&mut self) {
        self.autosave_timer.cancel();
        self.autosave_generation = self.autosave_generation.wrapping_add(1);
    }

    fn install_editor(
        &mut self,
        editor: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(&editor, window, |this, _editor, event, window, cx| {
            this.on_editor_event(event, window, cx);
        });
        self.editor = editor;
        self.editor_subscription = subscription;
    }

    fn on_editor_event(
        &mut self,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            EditorEvent::Changed => {
                let stats = Self::stats_for(&self.editor, cx);
                let (version, ime_marked) = {
                    let state = self.editor.read(cx).state();
                    (state.buffer().version(), state.ime().is_marked())
                };
                let version_changed = version != self.last_version;
                let signal = edit_signal(version_changed, self.ime_marked, ime_marked);
                self.stats = stats;
                self.ime_marked = ime_marked;
                if signal.mark_dirty {
                    self.last_version = version;
                    self.state.mark_changed();
                    self.sync_window_title(window);
                }
                if signal.cancel_autosave {
                    // IME pre-edit text is transient: never let a pending
                    // autosave write uncommitted composition to disk.
                    self.cancel_autosave();
                } else if signal.schedule_autosave {
                    self.schedule_autosave(window, cx);
                }
                cx.notify();
            }
            EditorEvent::ModeChanged(mode) => {
                self.state.set_mode(mode);
                cx.notify();
            }
            // Reserved for M2-3 outline linkage; no shell behaviour yet.
            EditorEvent::ViewportByteChanged(_) => {}
        }
    }

    fn schedule_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.should_autosave() {
            self.autosave_timer.cancel();
            return;
        }
        self.autosave_timer.schedule(Instant::now());
        self.autosave_generation = self.autosave_generation.wrapping_add(1);
        let generation = self.autosave_generation;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                // Recompute the remaining delay on every wake-up: a timer that
                // wakes a few microseconds early must sleep the remainder
                // rather than consume the generation and drop the save.
                let remaining = this
                    .update(cx, |this, _| {
                        if this.autosave_generation != generation {
                            return None;
                        }
                        this.autosave_timer.remaining(Instant::now())
                    })
                    .ok()
                    .flatten();
                let Some(remaining) = remaining else {
                    return;
                };
                if !remaining.is_zero() {
                    cx.background_executor().timer(remaining).await;
                    continue;
                }
                let finished = this
                    .update_in(cx, |this, window, cx| {
                        if this.autosave_generation != generation {
                            return true;
                        }
                        if !this.autosave_timer.take_if_due(Instant::now()) {
                            return false;
                        }
                        this.autosave_now(window, cx);
                        true
                    })
                    .unwrap_or(true);
                if finished {
                    return;
                }
            }
        })
        .detach();
    }

    fn autosave_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.should_autosave() {
            return;
        }
        if self.editor.read(cx).state().ime().is_marked() {
            // Guard against any stray timer firing mid-composition; unmark /
            // commit emits `Changed` which re-arms autosave.
            self.autosave_timer.cancel();
            return;
        }
        let Some(path) = self.state.path().map(Path::to_path_buf) else {
            return;
        };
        let text = self.editor.read(cx).state().text().to_owned();
        let line_ending = self.state.line_ending();
        match file_ops::save_document(&path, &text, line_ending) {
            Ok(()) => {
                self.state.mark_saved();
                self.autosave_timer.cancel();
                self.sync_window_title(window);
            }
            Err(err) => self.state.set_error(format!("自动保存失败：{err}")),
        }
        cx.notify();
    }

    fn replace_with_document(
        &mut self,
        path: PathBuf,
        document: FileDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme.clone();
        let editor = Self::make_editor(&document.text, &theme, window, cx);
        self.install_editor(editor, window, cx);
        self.stats = Self::stats_for(&self.editor, cx);
        self.last_version = self.editor.read(cx).state().buffer().version();
        self.ime_marked = self.editor.read(cx).state().ime().is_marked();
        self.state.set_loaded(path, document.line_ending);
        self.cancel_autosave();
        self.focus_editor(window, cx);
        self.sync_window_title(window);
        cx.notify();
    }

    fn new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme.clone();
        let editor = Self::make_editor("", &theme, window, cx);
        self.install_editor(editor, window, cx);
        self.stats = StatsSummary::default();
        self.last_version = self.editor.read(cx).state().buffer().version();
        self.ime_marked = self.editor.read(cx).state().ime().is_marked();
        self.state.reset_untitled();
        self.cancel_autosave();
        self.focus_editor(window, cx);
        self.sync_window_title(window);
        cx.notify();
    }

    fn open_from_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = file_ops::pick_open_file() {
            self.open_path(path, window, cx);
        }
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match file_ops::read_document(&path) {
            Ok(document) => self.replace_with_document(path, document, window, cx),
            Err(err) => {
                self.state.set_error(format!("打开失败：{err}"));
                cx.notify();
            }
        }
    }

    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_name = self.state.display_name().to_owned();
        if let Some(path) = file_ops::pick_save_file(&default_name) {
            self.save_to_path(path, window, cx);
        }
    }

    fn save_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.state.path().map(Path::to_path_buf) else {
            self.save_as(window, cx);
            return;
        };
        self.save_to_path(path, window, cx);
    }

    fn save_to_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).state().text().to_owned();
        let line_ending = self.state.line_ending();
        match file_ops::save_document(&path, &text, line_ending) {
            Ok(()) => {
                if self.state.path() == Some(path.as_path()) {
                    self.state.mark_saved();
                } else {
                    self.state.associate_path(path);
                }
                self.cancel_autosave();
                self.sync_window_title(window);
            }
            Err(err) => self.state.set_error(format!("保存失败：{err}")),
        }
        cx.notify();
    }

    fn toggle_source_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        focus.dispatch_action(&ToggleSourceMode, window, cx);
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let mode = self.state.toggle_theme();
        let theme = ThemeTokens::for_mode(mode);
        self.theme = theme.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_theme(theme, cx));
        cx.notify();
    }

    fn on_file_new(&mut self, _: &FileNew, window: &mut Window, cx: &mut Context<Self>) {
        self.new_untitled(window, cx);
    }

    fn on_file_open(&mut self, _: &FileOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.open_from_dialog(window, cx);
    }

    fn on_file_save(&mut self, _: &FileSave, window: &mut Window, cx: &mut Context<Self>) {
        self.save_current(window, cx);
    }

    fn on_file_save_as(&mut self, _: &FileSaveAs, window: &mut Window, cx: &mut Context<Self>) {
        self.save_as(window, cx);
    }

    fn on_toggle_theme_action(
        &mut self,
        _: &ToggleTheme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_theme(cx);
    }

    fn on_toggle_source_mode_action(
        &mut self,
        _: &ToggleSourceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_source_mode(window, cx);
    }

    fn on_mode_chip_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.is_source_mode() {
            self.toggle_source_mode(window, cx);
        }
    }

    fn on_toggle_source_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_source_mode(window, cx);
    }

    fn on_toggle_theme_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_theme(cx);
        self.focus_editor(window, cx);
    }

    fn on_toggle_stats_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.toggle_stats_open();
        self.focus_editor(window, cx);
        cx.notify();
    }
}

fn selected_text(state: &EditorState) -> Option<&str> {
    let selection = state.selection();
    if selection.is_collapsed() {
        return None;
    }
    state.text().get(selection.range())
}

fn hsla(color: Color) -> Hsla {
    let [r, g, b, a] = color.to_rgba_f32();
    Rgba { r, g, b, a }.into()
}

fn ui_font(theme: &ThemeTokens, weight: u16) -> gpui::Font {
    let typo = &theme.typography;
    let mut font = font(typo.ui_font);
    font.weight = FontWeight(f32::from(weight));
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![
        typo.ui_fallback_font.to_owned(),
    ]));
    font
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.clone();
        let titlebar = titlebar::render_titlebar(
            &theme,
            TitlebarModel {
                file_name: self.state.display_name(),
                dirty: self.state.is_dirty(),
                source_mode: self.state.chip_visible(),
            },
            self.titlebar_platform,
            cx.listener(Self::on_mode_chip_clicked),
            &self.mode_chip_focus,
        );
        let statusbar = statusbar::render_statusbar(
            &theme,
            StatusbarModel {
                source_mode: self.state.is_source_mode(),
                theme_mode: self.state.theme_mode(),
                stats: &self.stats,
                stats_open: self.state.stats_open(),
                error: self.state.error(),
            },
            &self.statusbar_focus,
            cx.listener(Self::on_toggle_source_clicked),
            cx.listener(Self::on_toggle_theme_clicked),
            cx.listener(Self::on_toggle_stats_clicked),
        );
        let popover = self
            .state
            .stats_open()
            .then(|| statusbar::render_stats_popover(&theme, &self.stats));
        let editor = self.editor.clone();
        let root_focus = self.root_focus.clone();

        let mut root = div()
            .id("typort-workspace")
            .track_focus(&root_focus)
            .key_context(WORKSPACE_CONTEXT)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(hsla(theme.bg))
            .text_color(hsla(theme.text_primary))
            .font(ui_font(&theme, theme.typography.font_weight_regular))
            .on_action(cx.listener(Self::on_file_new))
            .on_action(cx.listener(Self::on_file_open))
            .on_action(cx.listener(Self::on_file_save))
            .on_action(cx.listener(Self::on_file_save_as))
            .on_action(cx.listener(Self::on_toggle_theme_action))
            .on_action(cx.listener(Self::on_toggle_source_mode_action))
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(editor),
            )
            .child(statusbar);

        if let Some(popover) = popover {
            root = root.child(popover);
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untitled_defaults_are_clean_lf_live_light() {
        let state = WorkspaceState::new_untitled();
        assert_eq!(state.display_name(), "Untitled.md");
        assert_eq!(state.path(), None);
        assert_eq!(state.line_ending(), LineEnding::Lf);
        assert!(!state.is_dirty());
        assert!(!state.is_source_mode());
        assert!(!state.chip_visible());
        assert_eq!(state.theme_mode(), ThemeMode::Light);
        assert!(!state.stats_open());
        assert_eq!(state.error(), None);
        assert!(!state.should_autosave());
        assert_eq!(state.window_title(), "Typort — Untitled.md");
    }

    #[test]
    fn loaded_document_keeps_line_ending_and_is_clean() {
        let state = WorkspaceState::from_loaded(PathBuf::from("notes/todo.md"), LineEnding::CrLf);
        assert_eq!(state.path(), Some(Path::new("notes/todo.md")));
        assert_eq!(state.display_name(), "todo.md");
        assert_eq!(state.line_ending(), LineEnding::CrLf);
        assert!(!state.is_dirty());
        assert!(!state.should_autosave());
        assert_eq!(state.window_title(), "Typort — todo.md");
    }

    #[test]
    fn edits_mark_dirty_arm_autosave_and_mark_window_title() {
        let mut state = WorkspaceState::from_loaded(PathBuf::from("notes/todo.md"), LineEnding::Lf);
        state.mark_changed();
        assert!(state.is_dirty());
        assert!(state.should_autosave());
        assert_eq!(state.window_title(), "Typort — todo.md *");
        state.mark_saved();
        assert!(!state.is_dirty());
        assert!(!state.should_autosave());
        assert_eq!(state.window_title(), "Typort — todo.md");
    }

    #[test]
    fn untitled_edits_never_autosave_until_bound_to_path() {
        let mut state = WorkspaceState::new_untitled();
        state.mark_changed();
        assert!(state.is_dirty());
        assert!(!state.should_autosave());
        state.associate_path(PathBuf::from("out/draft.md"));
        assert_eq!(state.path(), Some(Path::new("out/draft.md")));
        assert_eq!(state.display_name(), "draft.md");
        assert!(!state.is_dirty());
        assert_eq!(state.line_ending(), LineEnding::Lf);
        assert_eq!(state.window_title(), "Typort — draft.md");
    }

    #[test]
    fn save_as_association_preserves_line_ending_and_clears_error() {
        let mut state = WorkspaceState::from_loaded(PathBuf::from("old.md"), LineEnding::CrLf);
        state.set_error("boom");
        state.mark_changed();
        state.associate_path(PathBuf::from("new.md"));
        assert_eq!(state.path(), Some(Path::new("new.md")));
        assert_eq!(state.display_name(), "new.md");
        assert_eq!(state.line_ending(), LineEnding::CrLf);
        assert!(!state.is_dirty());
        assert_eq!(state.error(), None);
    }

    #[test]
    fn source_mode_roundtrips_through_mode_event() {
        let mut state = WorkspaceState::new_untitled();
        state.set_mode(ViewMode::Source);
        assert!(state.is_source_mode());
        assert!(state.chip_visible());
        state.set_mode(ViewMode::Live);
        assert!(!state.is_source_mode());
        assert!(!state.chip_visible());
    }

    #[test]
    fn theme_toggle_flips_light_and_dark() {
        let mut state = WorkspaceState::new_untitled();
        assert_eq!(state.toggle_theme(), ThemeMode::Dark);
        assert_eq!(state.theme_mode(), ThemeMode::Dark);
        assert_eq!(state.toggle_theme(), ThemeMode::Light);
    }

    #[test]
    fn stats_popover_toggles_and_closes_on_document_change() {
        let mut state = WorkspaceState::new_untitled();
        assert!(state.toggle_stats_open());
        assert!(state.stats_open());
        assert!(!state.toggle_stats_open());
        assert!(!state.stats_open());
        state.toggle_stats_open();
        state.set_loaded(PathBuf::from("x.md"), LineEnding::Lf);
        assert!(!state.stats_open());
    }

    #[test]
    fn reset_untitled_discards_path_mode_error_and_dirt_but_keeps_theme() {
        let mut state = WorkspaceState::from_loaded(PathBuf::from("a.md"), LineEnding::CrLf);
        state.mark_changed();
        state.set_mode(ViewMode::Source);
        state.toggle_theme();
        assert_eq!(state.theme_mode(), ThemeMode::Dark);
        state.toggle_stats_open();
        state.set_error("fail");
        state.reset_untitled();
        let mut expected = WorkspaceState::new_untitled();
        expected.toggle_theme();
        assert_eq!(state, expected);
        assert_eq!(state.theme_mode(), ThemeMode::Dark);
        assert_eq!(state.display_name(), "Untitled.md");
        assert_eq!(state.path(), None);
        assert_eq!(state.line_ending(), LineEnding::Lf);
        assert!(!state.is_dirty());
        assert!(!state.is_source_mode());
        assert!(!state.stats_open());
        assert_eq!(state.error(), None);
        assert_eq!(state.window_title(), "Typort — Untitled.md");
    }

    #[test]
    fn reset_untitled_keeps_light_theme_when_light_is_active() {
        let mut state = WorkspaceState::from_loaded(PathBuf::from("a.md"), LineEnding::CrLf);
        state.mark_changed();
        state.reset_untitled();
        assert_eq!(state.theme_mode(), ThemeMode::Light);
        assert_eq!(state, WorkspaceState::new_untitled());
    }

    #[test]
    fn ime_preedit_marks_dirty_but_cancels_autosave() {
        // During composition the buffer revision moves on each pre-edit
        // update; dirty must be tracked, disk autosave must not run.
        let start = edit_signal(true, false, true);
        assert_eq!(
            start,
            EditSignal {
                mark_dirty: true,
                cancel_autosave: true,
                schedule_autosave: false,
            }
        );
        let update = edit_signal(true, true, true);
        assert_eq!(
            update,
            EditSignal {
                mark_dirty: true,
                cancel_autosave: true,
                schedule_autosave: false,
            }
        );
    }

    #[test]
    fn ime_commit_and_unmark_rearm_autosave() {
        // Commit: revision moved and composition ended.
        let commit = edit_signal(true, true, false);
        assert_eq!(
            commit,
            EditSignal {
                mark_dirty: true,
                cancel_autosave: false,
                schedule_autosave: true,
            }
        );
        // Unmark: buffer revision unchanged, but composition ended and the
        // retained pre-edit text still needs to be persisted.
        let unmark = edit_signal(false, true, false);
        assert_eq!(
            unmark,
            EditSignal {
                mark_dirty: false,
                cancel_autosave: false,
                schedule_autosave: true,
            }
        );
    }

    #[test]
    fn selection_change_does_not_touch_dirty_or_autosave() {
        let selection = edit_signal(false, false, false);
        assert_eq!(
            selection,
            EditSignal {
                mark_dirty: false,
                cancel_autosave: false,
                schedule_autosave: false,
            }
        );
        let edit = edit_signal(true, false, false);
        assert_eq!(
            edit,
            EditSignal {
                mark_dirty: true,
                cancel_autosave: false,
                schedule_autosave: true,
            }
        );
    }

    #[test]
    fn errors_clear_on_successful_save() {
        let mut state = WorkspaceState::from_loaded(PathBuf::from("a.md"), LineEnding::Lf);
        state.set_error("disk full");
        assert_eq!(state.error(), Some("disk full"));
        state.mark_saved();
        assert_eq!(state.error(), None);
    }

    #[test]
    fn display_name_falls_back_to_untitled() {
        assert_eq!(display_name_or_default(None), "Untitled.md");
        assert_eq!(display_name_or_default(Some(Path::new(""))), "Untitled.md");
        assert_eq!(
            display_name_or_default(Some(Path::new("/tmp/notes.md"))),
            "notes.md"
        );
    }
}
