//! The Typort workspace shell (minimal titlebar, left sidebar, editor canvas,
//! status bar) plus the M2 overlays (floating find/replace bar, single
//! quick-open / command palette layer) and Zen mode which hides every chrome
//! layer around the centered editor canvas.
//!
//! Owns the pure [`WorkspaceState`], the [`EditorView`] entity, the left
//! [`SidebarState`] (file tree / outline / workspace search), live
//! [`StatsSummary`] counters, autosave debounce scheduling and the file/action
//! handlers (New / Open / Save / Save As / Toggle Sidebar / Open Folder /
//! Workspace Search / Find & Replace / Quick Open / Command Palette / Zen).
//! File dialogs and atomic disk I/O live in [`crate::file_ops`]; sidebar,
//! titlebar, statusbar, find bar and palette rendering live in their own
//! modules so every visual token comes from [`ThemeTokens`].

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Entity, EntityInputHandler,
    FocusHandle, FontFallbacks, FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Rgba, Subscription,
    UTF16Selection, Window, div, font, px, size,
};
use typort_core::{FileDocument, LineEnding, TextBuffer};
use typort_editor::{EditorEvent, EditorState, EditorView, ToggleSourceMode, ViewMode};
use typort_theme::{Color, ThemeMode, ThemeTokens};

use crate::file_ops::{self, AutoSaveTimer, StartupDocument};
use crate::find_bar::{self, FindBarFocusHandles, FindBarState};
use crate::menu_bar::{self, MenuBarEvent, MenuBarState};
use crate::palette::{self, PaletteCommand, PaletteFile, PaletteItem, PaletteMode, PaletteState};
use crate::sidebar::{self, FileViewMode, SidebarFocusHandles, SidebarState, SidebarTab};
use crate::statusbar::{self, StatsSummary, StatusbarFocusHandles, StatusbarModel};
use crate::titlebar::{self, TitlebarModel, TitlebarPlatform};
use crate::updater::{self, CheckOutcome, UpdatePhase};
use crate::{
    CheckForUpdates, CommandPalette, DismissOverlay, FileNew, FileOpen, FileSave, FileSaveAs,
    InstallUpdate, OpenFind, OpenFolder, OpenReplace, QuickOpen, ToggleSidebar, ToggleTheme,
    ToggleZenMode, WorkspaceSearch,
};

#[path = "workspace_menu.rs"]
mod menu_actions;

/// Application name used in OS window titles and menus.
pub const APP_NAME: &str = "Typort";

/// How long one-shot update feedback (up-to-date / failure) stays visible.
pub const UPDATE_FEEDBACK_TTL: Duration = Duration::from_millis(6_000);

/// Key context for shell-level shortcuts that must keep working while chrome
/// controls (status bar buttons, titlebar chip) temporarily own focus. The
/// editor canvas nests its own `TyportEditor` context inside this one.
pub const WORKSPACE_CONTEXT: &str = "TyportWorkspace";

/// Key context attached to the overlay containers (find bar, palette) so
/// `DismissOverlay` (`Esc`) is only bound there; when focus sits elsewhere
/// (e.g. the editor or Zen mode alone) the workspace root key listener runs
/// the same dismissal priority.
pub const OVERLAY_CONTEXT: &str = "TyportOverlay";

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
    focus_mode: bool,
    typewriter_mode: bool,
    zen_mode: bool,
    error: Option<String>,
    notice: Option<String>,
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
            focus_mode: false,
            typewriter_mode: false,
            zen_mode: false,
            error: None,
            notice: None,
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

    /// Whether focus mode (F8) is active in the editor.
    pub fn focus_mode(&self) -> bool {
        self.focus_mode
    }

    /// Whether typewriter mode (F9) is active in the editor.
    pub fn typewriter_mode(&self) -> bool {
        self.typewriter_mode
    }

    /// Whether Zen mode hid the titlebar, sidebar and status bar.
    pub fn is_zen_mode(&self) -> bool {
        self.zen_mode
    }

    /// Sets Zen mode explicitly (used by the toggle action and `Esc`
    /// dismissal); focus/typewriter flags and the sidebar's own visibility are
    /// left untouched.
    pub fn set_zen_mode(&mut self, enabled: bool) {
        self.zen_mode = enabled;
    }

    /// Mirrors the editor's writing-mode flags (shown as a compact status-bar
    /// badge while active).
    pub fn set_writing_modes(&mut self, focus_mode: bool, typewriter_mode: bool) {
        self.focus_mode = focus_mode;
        self.typewriter_mode = typewriter_mode;
    }

    /// Latest non-fatal file error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Transient status-bar hint (e.g. clipboard confirmation), cleared by a
    /// short workspace timer.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Shows a transient status-bar hint.
    pub fn set_notice(&mut self, message: impl Into<String>) {
        self.notice = Some(message.into());
    }

    /// Drops the transient status-bar hint.
    pub fn clear_notice(&mut self) {
        self.notice = None;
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

    /// Binds the state to a freshly loaded document. Writing modes reset with
    /// the document outside Zen; while Zen is active the focus / typewriter
    /// overlay is kept per the Zen contract (`保持专注/打字机叠加状态`).
    pub fn set_loaded(&mut self, path: PathBuf, line_ending: typort_core::LineEnding) {
        self.path = Some(path);
        self.display_name = display_name_or_default(self.path.as_deref());
        self.line_ending = line_ending;
        self.dirty = false;
        self.mode = ViewMode::Live;
        self.stats_open = false;
        if !self.zen_mode {
            self.focus_mode = false;
            self.typewriter_mode = false;
        }
        self.error = None;
        self.notice = None;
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
    /// active light/dark theme and Zen mode. Writing modes are kept while Zen
    /// is active and reset otherwise.
    pub fn reset_untitled(&mut self) {
        let theme_mode = self.theme_mode;
        let zen_mode = self.zen_mode;
        let focus_mode = self.focus_mode;
        let typewriter_mode = self.typewriter_mode;
        *self = Self::new_untitled();
        self.theme_mode = theme_mode;
        self.zen_mode = zen_mode;
        if zen_mode {
            self.focus_mode = focus_mode;
            self.typewriter_mode = typewriter_mode;
        }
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
        self.notice = None;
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

/// Active sidebar width drag started from the right-edge hot zone.
#[derive(Debug, Clone, Copy)]
struct SidebarDrag {
    start_width: f32,
    start_x: f32,
}

/// Visibility of the three shell layers surrounding the editor canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChromeVisibility {
    /// Custom titlebar (filename, mode chip, window controls).
    pub titlebar: bool,
    /// Left sidebar panel.
    pub sidebar: bool,
    /// Bottom status bar.
    pub statusbar: bool,
}

/// Computes shell visibility. Zen mode hides every chrome layer; the sidebar's
/// own expanded/collapsed flag is never mutated, so leaving Zen restores
/// exactly what was visible before entering it.
pub fn chrome_visibility(zen_mode: bool, sidebar_visible: bool) -> ChromeVisibility {
    ChromeVisibility {
        titlebar: titlebar::titlebar_visible(zen_mode),
        sidebar: !zen_mode && sidebar_visible,
        statusbar: !zen_mode,
    }
}

/// Overlay closed by the next `DismissOverlay` (`Esc`) press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayDismiss {
    /// Single topmost quick-open / command palette layer.
    CommandPalette,
    /// Floating find/replace bar.
    FindBar,
    /// Leave Zen mode (last in the priority chain).
    ZenMode,
}

/// Dismissal priority for `Esc` and the `DismissOverlay` action:
/// command palette → find bar → Zen mode.
pub const fn overlay_dismiss_target(
    palette_open: bool,
    find_open: bool,
    zen_mode: bool,
) -> Option<OverlayDismiss> {
    if palette_open {
        Some(OverlayDismiss::CommandPalette)
    } else if find_open {
        Some(OverlayDismiss::FindBar)
    } else if zen_mode {
        Some(OverlayDismiss::ZenMode)
    } else {
        None
    }
}

/// Hooks the find bar onto a newly loaded document: an open bar recomputes
/// matches against `new_text` and restarts at its first match (dropping the
/// previous document's byte ranges); a closed bar is left untouched. Returns
/// whether the bar was open and must have its highlights re-synced.
pub fn refresh_find_for_document(find: &mut FindBarState, new_text: &str) -> bool {
    if !find.is_open() {
        return false;
    }
    find.reset_for_document(new_text);
    true
}

/// Text field currently owning native/IME text input in the workspace view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextInputTarget {
    /// Sidebar workspace-search field (default).
    #[default]
    SidebarSearch,
    /// Find bar query field.
    FindQuery,
    /// Find bar replacement field.
    FindReplace,
    /// Quick-open / command palette field.
    Palette,
}

/// GPUI view hosting the titlebar, left sidebar, editor canvas and status bar.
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
    editor_observer: Subscription,
    root_focus: FocusHandle,
    mode_chip_focus: FocusHandle,
    sidebar: SidebarState,
    sidebar_focus: SidebarFocusHandles,
    sidebar_drag: Option<SidebarDrag>,
    text_input_target: TextInputTarget,
    text_marked: Option<(TextInputTarget, Range<usize>)>,
    find: FindBarState,
    /// True while a find-bar replace is writing into the editor: the
    /// `Changed` event emitted by that write must not recompute matches a
    /// second time because the replace transaction already refreshed them
    /// against the post-replace text.
    find_refresh_suppressed: bool,
    find_focus: FindBarFocusHandles,
    palette: PaletteState,
    palette_focus: FocusHandle,
    menu_bar: MenuBarState,
    zen_restore_sidebar: Option<bool>,
    notice_generation: u64,
    statusbar_focus: StatusbarFocusHandles,
    titlebar_platform: TitlebarPlatform,
    /// Online updater phase; its compact badge is rendered in the status bar.
    update_phase: UpdatePhase,
    /// Monotonic token so a stale background check cannot overwrite state.
    update_check_generation: u64,
    /// Monotonic token for the one-shot feedback fade timer.
    update_feedback_generation: u64,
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
        let editor_observer = Self::writing_mode_observer(&editor, cx);
        let stats = Self::stats_for(&editor, cx);
        let last_version = editor.read(cx).state().buffer().version();
        let ime_marked = editor.read(cx).state().ime().is_marked();

        let (outline, viewport_byte) = {
            let editor_state = editor.read(cx).state();
            (
                typort_core::extract_outline(editor_state.text(), editor_state.ast()),
                editor_state.viewport_byte(),
            )
        };
        let mut sidebar = SidebarState::new();
        sidebar.on_viewport_byte(viewport_byte);
        sidebar.set_outline(outline);
        if let Some(path) = &path {
            sidebar.set_active_file(Some(path.clone()));
            sidebar.show_single_file_outline();
        }

        let root_focus = cx.focus_handle();
        let mode_chip_focus = cx.focus_handle();
        let sidebar_focus = SidebarFocusHandles {
            files_tab: cx.focus_handle(),
            outline_tab: cx.focus_handle(),
            search_tab: cx.focus_handle(),
            open_folder: cx.focus_handle(),
            tree_mode: cx.focus_handle(),
            flat_mode: cx.focus_handle(),
            case_toggle: cx.focus_handle(),
            search_input: cx.focus_handle(),
        };
        let statusbar_focus = StatusbarFocusHandles {
            sidebar_toggle: cx.focus_handle(),
            source_toggle: cx.focus_handle(),
            theme_toggle: cx.focus_handle(),
            stats_toggle: cx.focus_handle(),
            update_action: cx.focus_handle(),
        };

        let find_focus = FindBarFocusHandles {
            query: cx.focus_handle(),
            replace: cx.focus_handle(),
            prev: cx.focus_handle(),
            next: cx.focus_handle(),
            case_toggle: cx.focus_handle(),
            word_toggle: cx.focus_handle(),
            regex_toggle: cx.focus_handle(),
            replace_one: cx.focus_handle(),
            replace_all: cx.focus_handle(),
            close: cx.focus_handle(),
        };
        let palette_focus = cx.focus_handle();

        let mut view = Self {
            state,
            editor,
            theme,
            stats,
            last_version,
            ime_marked,
            autosave_timer: AutoSaveTimer::new(),
            autosave_generation: 0,
            editor_subscription,
            editor_observer,
            root_focus,
            mode_chip_focus,
            sidebar,
            sidebar_focus,
            sidebar_drag: None,
            text_input_target: TextInputTarget::default(),
            text_marked: None,
            find: FindBarState::new(),
            find_refresh_suppressed: false,
            find_focus,
            palette: PaletteState::new(),
            palette_focus,
            menu_bar: MenuBarState::new(),
            zen_restore_sidebar: None,
            notice_generation: 0,
            statusbar_focus,
            titlebar_platform: TitlebarPlatform::current(),
            update_phase: UpdatePhase::Idle,
            update_check_generation: 0,
            update_feedback_generation: 0,
        };
        view.sync_window_title(window);
        view.focus_editor(window, cx);
        // One silent background check at startup; failures stay invisible.
        view.start_update_check(false, window, cx);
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

    /// Re-renders the status bar badge when F8 / F9 flip the editor's writing
    /// modes (they do not emit an `EditorEvent`, only `cx.notify`).
    fn writing_mode_observer(editor: &Entity<EditorView>, cx: &mut Context<Self>) -> Subscription {
        cx.observe(editor, |this, editor, cx| {
            let (focus_mode, typewriter_mode) = {
                let editor = editor.read(cx);
                (editor.focus_mode(), editor.typewriter_mode())
            };
            if this.state.focus_mode() != focus_mode
                || this.state.typewriter_mode() != typewriter_mode
            {
                this.state.set_writing_modes(focus_mode, typewriter_mode);
                cx.notify();
            }
        })
    }

    /// Outline + viewport anchor mirrored from the current editor state.
    fn sidebar_editor_snapshot(
        editor: &Entity<EditorView>,
        cx: &App,
    ) -> (Vec<typort_core::OutlineItem>, usize) {
        let state = editor.read(cx).state();
        (
            typort_core::extract_outline(state.text(), state.ast()),
            state.viewport_byte(),
        )
    }

    fn sync_sidebar_outline(&mut self, cx: &App) {
        let (outline, viewport_byte) = Self::sidebar_editor_snapshot(&self.editor, cx);
        self.sidebar.on_viewport_byte(viewport_byte);
        self.sidebar.set_outline(outline);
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
        let observer = Self::writing_mode_observer(&editor, cx);
        self.editor = editor;
        self.editor_subscription = subscription;
        self.editor_observer = observer;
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
                self.sync_sidebar_outline(cx);
                if self.find.is_open() && !self.find_refresh_suppressed {
                    // External edits (typing in the editor, undo/redo) recompute
                    // in-document matches and highlight ranges without stealing
                    // the caret or scrolling on their own. Find-bar replaces
                    // suppress this: they already refreshed the state once
                    // against the post-replace text.
                    self.refresh_find_from_editor(false, cx);
                }
                cx.notify();
            }
            EditorEvent::ModeChanged(mode) => {
                self.state.set_mode(mode);
                cx.notify();
            }
            EditorEvent::ViewportByteChanged(offset) => {
                self.sidebar.on_viewport_byte(offset);
                cx.notify();
            }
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
        let writing_modes = {
            let editor = self.editor.read(cx);
            (editor.focus_mode(), editor.typewriter_mode())
        };
        let editor = Self::make_editor(&document.text, &theme, window, cx);
        self.install_editor(editor, window, cx);
        self.stats = Self::stats_for(&self.editor, cx);
        self.last_version = self.editor.read(cx).state().buffer().version();
        self.ime_marked = self.editor.read(cx).state().ime().is_marked();
        self.state.set_loaded(path.clone(), document.line_ending);
        self.restore_zen_writing_modes(writing_modes, cx);
        self.cancel_autosave();
        self.text_marked = None;
        self.sidebar.set_active_file(Some(path));
        self.sync_sidebar_outline(cx);
        if self.sidebar.workspace_root().is_none() {
            self.sidebar.show_single_file_outline();
        }
        self.sync_find_for_document(cx);
        self.focus_editor(window, cx);
        self.sync_window_title(window);
        cx.notify();
    }

    fn new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme.clone();
        let writing_modes = {
            let editor = self.editor.read(cx);
            (editor.focus_mode(), editor.typewriter_mode())
        };
        let editor = Self::make_editor("", &theme, window, cx);
        self.install_editor(editor, window, cx);
        self.stats = StatsSummary::default();
        self.last_version = self.editor.read(cx).state().buffer().version();
        self.ime_marked = self.editor.read(cx).state().ime().is_marked();
        self.state.reset_untitled();
        self.restore_zen_writing_modes(writing_modes, cx);
        self.cancel_autosave();
        self.text_marked = None;
        self.sidebar.set_active_file(None);
        self.sidebar.on_viewport_byte(0);
        self.sidebar.set_outline(Vec::new());
        self.sync_find_for_document(cx);
        self.focus_editor(window, cx);
        self.sync_window_title(window);
        cx.notify();
    }

    /// Re-applies the focus / typewriter overlay captured from the outgoing
    /// editor onto the freshly created one while Zen mode kept it across a
    /// document swap (outside Zen both flags reset with the document).
    fn restore_zen_writing_modes(&mut self, modes: (bool, bool), cx: &mut Context<Self>) {
        if !self.state.is_zen_mode() {
            return;
        }
        let (focus_mode, typewriter_mode) = modes;
        if !focus_mode && !typewriter_mode {
            return;
        }
        self.state.set_writing_modes(focus_mode, typewriter_mode);
        self.editor.update(cx, |editor, cx| {
            editor.set_focus_mode(focus_mode, cx);
            editor.set_typewriter_mode(typewriter_mode, cx);
        });
    }

    /// Re-anchors the find bar to the freshly installed editor after a
    /// document swap, dropping the previous document's byte ranges and
    /// re-syncing highlights (a closed bar is left untouched).
    fn sync_find_for_document(&mut self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).state().text().to_owned();
        if refresh_find_for_document(&mut self.find, &text) {
            self.apply_find_highlights(false, cx);
        }
    }

    fn open_from_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = file_ops::pick_open_file() {
            let _ = self.open_path(path, window, cx);
        }
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if is_current_document(self.state.path(), &path) {
            return true;
        }
        if switch_needs_flush(self.state.path(), self.state.should_autosave(), &path)
            && !self.save_before_switch(window, cx)
        {
            return false;
        }
        match file_ops::read_document(&path) {
            Ok(document) => {
                self.replace_with_document(path, document, window, cx);
                true
            }
            Err(err) => {
                self.state.set_error(format!("打开失败：{err}"));
                cx.notify();
                false
            }
        }
    }

    /// Synchronously flushes a dirty on-disk document before switching files.
    /// Returns `false` (and surfaces the error) when the write fails, so the
    /// caller can abort the switch without dropping edits.
    fn save_before_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.state.should_autosave() {
            return true;
        }
        let Some(path) = self.state.path().map(Path::to_path_buf) else {
            return true;
        };
        let text = self.editor.read(cx).state().text().to_owned();
        let line_ending = self.state.line_ending();
        match file_ops::save_document(&path, &text, line_ending) {
            Ok(()) => {
                self.state.mark_saved();
                self.autosave_timer.cancel();
                self.sync_window_title(window);
                cx.notify();
                true
            }
            Err(err) => {
                self.state.set_error(format!("保存失败，已中止切换：{err}"));
                cx.notify();
                false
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
        // Call the editor entity directly: `ToggleSourceMode` is bound on both
        // the workspace root and the editor canvas, so `dispatch_action`
        // through the focused handle re-entered the workspace listener while
        // the entity was borrowed and panicked.
        self.editor
            .update(cx, |editor, cx| editor.toggle_source_mode_view(cx));
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn copy_crash_log_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = crate::crash_log::log_path();
        let display = path.display().to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(display.clone()));
        self.show_transient_notice(format!("崩溃日志路径已复制：{display}"), window, cx);
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let mode = self.state.toggle_theme();
        let theme = ThemeTokens::for_mode(mode);
        self.theme = theme.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_theme(theme, cx));
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Online updater: silent startup check, manual check / one-click install
    // and the compact status-bar badge.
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
    /// (failures and "up to date" leave the status bar untouched); a manual
    /// check surfaces checking / up-to-date / failure feedback.
    fn start_update_check(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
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
    fn start_update_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn on_check_for_updates(
        &mut self,
        _: &CheckForUpdates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_update_check(true, window, cx);
    }

    fn on_install_update(
        &mut self,
        _: &InstallUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_update_install(window, cx);
    }

    fn on_update_badge_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_update_install(window, cx);
        self.focus_editor(window, cx);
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

    // ---------------------------------------------------------------------
    // Sidebar (M2-3): toggle, workspace open, files / outline / search views,
    // and right-edge width dragging.
    // ---------------------------------------------------------------------

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Sidebar chrome is hidden in Zen mode; ignore the shortcut so the
        // pre-Zen visibility flag stays authoritative until exit.
        if self.state.is_zen_mode() {
            return;
        }
        let visible = self.sidebar.toggle_visible();
        if !visible {
            self.text_marked = None;
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = file_ops::pick_folder() else {
            return;
        };
        match self.sidebar.open_workspace(root) {
            Ok(()) => {
                self.focus_editor(window, cx);
                cx.notify();
            }
            Err(err) => {
                self.state.set_error(format!("打开文件夹失败：{err}"));
                cx.notify();
            }
        }
    }

    fn on_toggle_sidebar_action(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_sidebar(window, cx);
    }

    fn on_open_folder_action(
        &mut self,
        _: &OpenFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_folder_dialog(window, cx);
    }

    fn on_workspace_search_action(
        &mut self,
        _: &WorkspaceSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.is_zen_mode() {
            return;
        }
        self.sidebar.focus_search();
        self.focus_text_input(TextInputTarget::SidebarSearch, window, cx);
    }

    fn on_toggle_sidebar_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_sidebar(window, cx);
        self.focus_editor(window, cx);
    }

    pub(crate) fn on_sidebar_tab_selected(
        &mut self,
        tab: SidebarTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.select_tab(tab);
        match tab {
            SidebarTab::Search => self.focus_text_input(TextInputTarget::SidebarSearch, window, cx),
            _ => self.focus_editor(window, cx),
        }
        cx.notify();
    }

    pub(crate) fn on_sidebar_file_mode_selected(
        &mut self,
        mode: FileViewMode,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.set_file_mode(mode);
        cx.notify();
    }

    pub(crate) fn on_sidebar_dir_toggled(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.sidebar.toggle_dir(&path);
        cx.notify();
    }

    pub(crate) fn on_sidebar_file_clicked(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_current_document(self.state.path(), &path) {
            // Already open: keep the editor buffer (and any unsaved edits,
            // undo history and writing modes) intact, just focus it.
            self.sidebar.set_active_file(Some(path));
            self.focus_editor(window, cx);
            cx.notify();
            return;
        }
        let _ = self.open_path(path, window, cx);
    }

    pub(crate) fn on_sidebar_outline_clicked(
        &mut self,
        byte_offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.scroll_to_byte(byte_offset, false, cx)
        });
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(crate) fn on_sidebar_search_hit_clicked(
        &mut self,
        path: PathBuf,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = is_current_document(self.state.path(), &path);
        if already_open || self.open_path(path, window, cx) {
            // Resolve against the loaded LF buffer rather than passing the raw
            // CRLF byte offset from `search_workspace`.
            let offset = search_hit_offset_in_buffer(self.editor.read(cx).state().buffer(), line);
            self.editor
                .update(cx, |editor, cx| editor.scroll_to_byte(offset, false, cx));
            self.focus_editor(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn on_sidebar_open_folder_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_folder_dialog(window, cx);
    }

    pub(crate) fn on_sidebar_case_toggled(&mut self, cx: &mut Context<Self>) {
        self.sidebar.toggle_case_sensitive();
        cx.notify();
    }

    pub(crate) fn on_sidebar_search_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_text_input(TextInputTarget::SidebarSearch, window, cx);
    }

    pub(crate) fn on_sidebar_search_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.text_input_target = TextInputTarget::SidebarSearch;
                self.text_marked = None;
                self.focus_editor(window, cx);
                cx.notify();
            }
            "enter" => {
                cx.stop_propagation();
                let first_hit = self.sidebar.hits().first().cloned();
                if let Some(hit) = first_hit {
                    self.on_sidebar_search_hit_clicked(hit.path, hit.line, window, cx);
                }
            }
            "backspace" => {
                cx.stop_propagation();
                self.text_input_target = TextInputTarget::SidebarSearch;
                self.text_marked = None;
                let mut query = self.sidebar.query().to_owned();
                if query.pop().is_some() {
                    self.sidebar.set_query(query);
                    window.notify_text_input_changed(&self.sidebar_focus.search_input);
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_sidebar_resize_start(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_drag = Some(SidebarDrag {
            start_width: self.sidebar.width(),
            start_x: event.position.x.as_f32(),
        });
        cx.notify();
    }

    pub(crate) fn on_sidebar_resize_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.sidebar_drag else {
            return;
        };
        if !event.dragging() {
            return;
        }
        let delta = event.position.x.as_f32() - drag.start_x;
        self.sidebar
            .set_width(sidebar::resized_sidebar_width(drag.start_width, delta));
        cx.notify();
    }

    pub(crate) fn on_sidebar_resize_end(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_drag.take().is_some() {
            cx.notify();
        }
    }

    /// Releases the width drag on the full-window resize overlay (GPUI has no
    /// implicit pointer capture for plain `on_mouse_down` listeners, so the
    /// overlay is rendered only while `sidebar_drag` is active).
    fn on_mouse_up_after_sidebar_resize(
        &mut self,
        _: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_sidebar_resize_end(window, cx);
    }

    /// Overlay mouse-move bridge: also clears a stale drag if the release was
    /// missed before the overlay painted.
    fn on_sidebar_resize_overlay_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_drag.is_none() {
            return;
        }
        if !event.dragging() {
            self.on_sidebar_resize_end(window, cx);
            return;
        }
        self.on_sidebar_resize_move(event, window, cx);
    }

    /// A fresh press while the overlay is still up means the previous release
    /// was missed; cancel the stale drag instead of blocking the click.
    fn on_sidebar_resize_overlay_cancel(
        &mut self,
        _: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_drag.take().is_some() {
            cx.notify();
        }
    }

    // ---------------------------------------------------------------------
    // M2-4: find/replace bar, quick-open / command palette, Zen mode and
    // overlay dismissal. Text input for every field (sidebar search, find
    // query/replace, palette) funnels through `EntityInputHandler` below,
    // selecting its text via `text_input_target`.
    // ---------------------------------------------------------------------

    fn target_text(&self, target: TextInputTarget) -> &str {
        match target {
            TextInputTarget::SidebarSearch => self.sidebar.query(),
            TextInputTarget::FindQuery => self.find.query(),
            TextInputTarget::FindReplace => self.find.replacement(),
            TextInputTarget::Palette => self.palette.field_text(),
        }
    }

    fn target_focus(&self, target: TextInputTarget) -> FocusHandle {
        match target {
            TextInputTarget::SidebarSearch => self.sidebar_focus.search_input.clone(),
            TextInputTarget::FindQuery => self.find_focus.query.clone(),
            TextInputTarget::FindReplace => self.find_focus.replace.clone(),
            TextInputTarget::Palette => self.palette_focus.clone(),
        }
    }

    fn active_marked_range(&self) -> Option<Range<usize>> {
        self.text_marked
            .as_ref()
            .and_then(|(target, range)| (*target == self.text_input_target).then(|| range.clone()))
    }

    /// Focuses one of the workspace text fields and makes it the native/IME
    /// input target.
    fn focus_text_input(
        &mut self,
        target: TextInputTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.text_input_target = target;
        self.text_marked = None;
        let focus = self.target_focus(target);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Applies new text to `target`'s field and runs its side effects (search
    /// refresh + editor highlight sync for the find query, workspace search
    /// for the sidebar). Callers clear or set `text_marked` themselves.
    fn set_target_text(
        &mut self,
        target: TextInputTarget,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.text_input_target = target;
        match target {
            TextInputTarget::SidebarSearch => {
                self.sidebar.set_query(text);
                window.notify_text_input_changed(&self.sidebar_focus.search_input);
            }
            TextInputTarget::FindQuery => {
                self.find.set_query(text);
                self.refresh_find_from_editor(true, cx);
                window.notify_text_input_changed(&self.find_focus.query);
            }
            TextInputTarget::FindReplace => {
                self.find.set_replacement(text);
                window.notify_text_input_changed(&self.find_focus.replace);
            }
            TextInputTarget::Palette => {
                self.palette.set_query(text);
                window.notify_text_input_changed(&self.palette_focus);
            }
        }
        cx.notify();
    }

    /// Backspace fallback for fields whose key event is not translated into
    /// `replace_text_in_range` by the platform: pops the last Unicode char.
    fn pop_target_char(
        &mut self,
        target: TextInputTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.text_input_target = target;
        self.text_marked = None;
        let mut text = self.target_text(target).to_owned();
        if text.pop().is_some() {
            self.set_target_text(target, text, window, cx);
        } else {
            let focus = self.target_focus(target);
            window.notify_text_input_changed(&focus);
            cx.notify();
        }
    }

    /// Pushes the find state's current matches + active index into the
    /// editor's search highlights and optionally scrolls/selects the active
    /// match.
    fn apply_find_highlights(&mut self, scroll: bool, cx: &mut Context<Self>) {
        let matches = self.find.matches().to_vec();
        let active = self.find.active_index();
        self.editor.update(cx, |editor, cx| {
            editor.set_search_highlights(matches, active, cx)
        });
        if scroll && let Some(offset) = self.find.active_match().map(|m| m.range.start) {
            self.editor
                .update(cx, |editor, cx| editor.scroll_to_byte(offset, true, cx));
        }
    }

    /// Recomputes find matches from the editor's current text and syncs
    /// highlights (scrolling to the active match when `scroll` is set).
    fn refresh_find_from_editor(&mut self, scroll: bool, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        let text = self.editor.read(cx).state().text().to_owned();
        self.find.refresh(&text);
        self.apply_find_highlights(scroll, cx);
    }

    fn open_find_bar(&mut self, with_replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The palette sits above the find bar; opening find closes it so the
        // query field is reachable.
        self.palette.close();
        let (text, selection) = {
            let state = self.editor.read(cx).state();
            (state.text().to_owned(), state.selection().range())
        };
        if let Some(seed) = find_bar::selection_query(&text, selection) {
            self.find.set_query(seed);
        }
        self.find.open(with_replace);
        self.text_input_target = TextInputTarget::FindQuery;
        self.text_marked = None;
        let focus = self.find_focus.query.clone();
        window.focus(&focus, cx);
        self.refresh_find_from_editor(true, cx);
        cx.notify();
    }

    fn close_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.close();
        self.text_marked = None;
        self.editor.update(cx, |editor, cx| {
            editor.set_search_highlights(Vec::new(), None, cx)
        });
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn find_jump(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        if forward {
            self.find.next();
        } else {
            self.find.prev();
        }
        self.apply_find_highlights(true, cx);
        cx.notify();
    }

    /// Replaces the active match in the real editor by routing the edit
    /// through `EntityInputHandler::replace_text_in_range` (so undo, IME
    /// settle, `Changed` and autosave all behave like a normal edit). The
    /// replacement range / caret / next active match are computed on a
    /// scratch `TextBuffer` with `typort_core::search::replace_match`, which
    /// re-validates the match list against the live editor text and refreshes
    /// the post-replace state exactly once. The `Changed` event emitted by
    /// the editor write is suppressed so it cannot recompute (and drift) the
    /// active slot a second time.
    fn replace_current_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        let text = self.editor.read(cx).state().text().to_owned();
        let mut scratch = TextBuffer::from_str(&text);
        let Some(edit) = self.find.replace_current(&mut scratch) else {
            cx.notify();
            return;
        };
        let replacement = self.find.replacement().to_owned();
        let range_utf16 = {
            let buffer = self.editor.read(cx).state().buffer();
            buffer.byte_to_utf16(edit.range.start)..buffer.byte_to_utf16(edit.range.end)
        };
        self.find_refresh_suppressed = true;
        self.editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(range_utf16), &replacement, window, cx);
        });
        self.find_refresh_suppressed = false;
        self.apply_find_highlights(true, cx);
        cx.notify();
    }

    /// Replaces every match as one whole-document `replace_text_in_range`
    /// edit, using `typort_core::search::replace_all` on a scratch buffer to
    /// compute the new text and count. A single undo restores the original.
    /// The post-replace match state is refreshed once by `replace_all`; the
    /// `Changed` emitted by the editor write is suppressed so it cannot
    /// recompute a second time.
    fn replace_all_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        let text = self.editor.read(cx).state().text().to_owned();
        let mut scratch = TextBuffer::from_str(&text);
        match self.find.replace_all(&mut scratch) {
            Ok(0) | Err(_) => {
                self.apply_find_highlights(false, cx);
            }
            Ok(_) => {
                let new_text = scratch.text();
                let len_utf16 = {
                    let buffer = self.editor.read(cx).state().buffer();
                    buffer.byte_to_utf16(buffer.len_bytes())
                };
                self.find_refresh_suppressed = true;
                self.editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(Some(0..len_utf16), &new_text, window, cx);
                });
                self.find_refresh_suppressed = false;
                self.apply_find_highlights(true, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn on_find_query_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_text_input(TextInputTarget::FindQuery, window, cx);
    }

    pub(crate) fn on_find_replace_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_text_input(TextInputTarget::FindReplace, window, cx);
    }

    pub(crate) fn on_find_query_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                let forward = !event.keystroke.modifiers.shift;
                self.find_jump(forward, cx);
            }
            "backspace" => {
                cx.stop_propagation();
                self.pop_target_char(TextInputTarget::FindQuery, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn on_find_replace_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                self.replace_current_match(window, cx);
            }
            "backspace" => {
                cx.stop_propagation();
                self.pop_target_char(TextInputTarget::FindReplace, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn on_find_prev_clicked(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.find_jump(false, cx);
    }

    pub(crate) fn on_find_next_clicked(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.find_jump(true, cx);
    }

    pub(crate) fn on_find_case_toggled(&mut self, cx: &mut Context<Self>) {
        self.find.toggle_case_sensitive();
        self.refresh_find_from_editor(true, cx);
        cx.notify();
    }

    pub(crate) fn on_find_word_toggled(&mut self, cx: &mut Context<Self>) {
        self.find.toggle_whole_word();
        self.refresh_find_from_editor(true, cx);
        cx.notify();
    }

    pub(crate) fn on_find_regex_toggled(&mut self, cx: &mut Context<Self>) {
        self.find.toggle_regex();
        self.refresh_find_from_editor(true, cx);
        cx.notify();
    }

    pub(crate) fn on_find_replace_one_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_current_match(window, cx);
    }

    pub(crate) fn on_find_replace_all_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_all_matches(window, cx);
    }

    pub(crate) fn on_find_close_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_find_bar(window, cx);
    }

    fn palette_files(&self) -> Vec<PaletteFile> {
        let root = self.sidebar.workspace_root();
        self.sidebar
            .markdown_files()
            .into_iter()
            .map(|path| {
                let relative = sidebar::workspace_display_path(root, &path);
                PaletteFile::new(path, relative)
            })
            .collect()
    }

    fn open_palette(&mut self, mode: PaletteMode, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.palette_files();
        self.palette.open(mode, files);
        self.text_input_target = TextInputTarget::Palette;
        self.text_marked = None;
        let focus = self.palette_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.close();
        self.text_marked = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn run_palette_command(
        &mut self,
        command: PaletteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PaletteCommand::ToggleSourceMode => self.toggle_source_mode(window, cx),
            PaletteCommand::ToggleFocusMode => {
                self.editor
                    .update(cx, |editor, cx| editor.toggle_focus_mode(cx));
            }
            PaletteCommand::ToggleTypewriterMode => {
                self.editor
                    .update(cx, |editor, cx| editor.toggle_typewriter_mode(cx));
            }
            PaletteCommand::ToggleZenMode => self.toggle_zen_mode(window, cx),
            PaletteCommand::ToggleSidebar => self.toggle_sidebar(window, cx),
            PaletteCommand::ToggleTheme => self.toggle_theme(cx),
            PaletteCommand::FileNew => self.new_untitled(window, cx),
            PaletteCommand::FileOpen => self.open_from_dialog(window, cx),
            PaletteCommand::OpenFolder => self.open_folder_dialog(window, cx),
            PaletteCommand::FileSave => self.save_current(window, cx),
            PaletteCommand::CopyCrashLogPath => self.copy_crash_log_path(window, cx),
            PaletteCommand::CheckForUpdates => self.start_update_check(true, window, cx),
            PaletteCommand::InstallUpdate => self.start_update_install(window, cx),
        }
        cx.notify();
    }

    fn execute_palette_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.palette.selected_item() else {
            return;
        };
        self.palette.close();
        self.text_marked = None;
        self.focus_editor(window, cx);
        match item {
            PaletteItem::File(file) => {
                let _ = self.open_path(file.path, window, cx);
            }
            PaletteItem::Command(command) => self.run_palette_command(command, window, cx),
        }
        cx.notify();
    }

    pub(crate) fn on_palette_input_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_text_input(TextInputTarget::Palette, window, cx);
    }

    pub(crate) fn on_palette_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                self.execute_palette_selection(window, cx);
            }
            "up" => {
                cx.stop_propagation();
                self.palette.move_up();
                cx.notify();
            }
            "down" => {
                cx.stop_propagation();
                self.palette.move_down();
                cx.notify();
            }
            "backspace" => {
                cx.stop_propagation();
                self.pop_target_char(TextInputTarget::Palette, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn on_palette_item_clicked(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette.select(index);
        self.execute_palette_selection(window, cx);
    }

    pub(crate) fn on_palette_backdrop_clicked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_palette(window, cx);
    }

    fn toggle_zen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let enable = !self.state.is_zen_mode();
        self.apply_zen_mode(enable);
        if !self.palette.is_open() && !self.find.is_open() {
            // Focus may have been sitting on a chrome control that Zen just
            // hid; return it to the canvas unless an overlay kept its field.
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    /// Enters/leaves Zen mode, snapshotting the sidebar's expanded flag on
    /// entry and restoring it exactly on exit (even if a workspace change
    /// expanded the hidden sidebar while Zen was active).
    fn apply_zen_mode(&mut self, enable: bool) {
        if enable == self.state.is_zen_mode() {
            return;
        }
        if enable {
            self.zen_restore_sidebar = Some(self.sidebar.is_visible());
            // No sidebar is painted while Zen is active, so drop any in-flight
            // width drag rather than leaving its overlay instructions alive.
            self.sidebar_drag = None;
        } else if let Some(visible) = self.zen_restore_sidebar.take() {
            self.sidebar.set_visible(visible);
        }
        self.state.set_zen_mode(enable);
    }

    fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = overlay_dismiss_target(
            self.palette.is_open(),
            self.find.is_open(),
            self.state.is_zen_mode(),
        ) {
            self.apply_overlay_dismiss(target, window, cx);
        }
    }

    fn apply_overlay_dismiss(
        &mut self,
        target: OverlayDismiss,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            OverlayDismiss::CommandPalette => self.close_palette(window, cx),
            OverlayDismiss::FindBar => self.close_find_bar(window, cx),
            OverlayDismiss::ZenMode => {
                self.apply_zen_mode(false);
                self.focus_editor(window, cx);
                cx.notify();
            }
        }
    }

    /// Root bubble-phase fallback for `Esc` when the focused node is not inside
    /// an overlay container (editor/menu/Zen-only focus). Deeper handlers
    /// (editor context menu, sidebar search field) stop propagation first so
    /// they keep priority within their own scope. An open titlebar dropdown
    /// menu takes precedence over other overlays.
    fn on_workspace_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "escape" {
            return;
        }
        if self.menu_bar.is_open() {
            cx.stop_propagation();
            self.on_menu_bar_event(MenuBarEvent::Dismiss, cx);
            return;
        }
        let Some(target) = overlay_dismiss_target(
            self.palette.is_open(),
            self.find.is_open(),
            self.state.is_zen_mode(),
        ) else {
            return;
        };
        cx.stop_propagation();
        self.apply_overlay_dismiss(target, window, cx);
    }

    fn on_open_find(&mut self, _: &OpenFind, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find_bar(false, window, cx);
    }

    fn on_open_replace(&mut self, _: &OpenReplace, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find_bar(true, window, cx);
    }

    fn on_quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Files, window, cx);
    }

    fn on_command_palette(
        &mut self,
        _: &CommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Commands, window, cx);
    }

    fn on_toggle_zen_mode(
        &mut self,
        _: &ToggleZenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_zen_mode(window, cx);
    }

    fn on_dismiss_overlay(
        &mut self,
        _: &DismissOverlay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlay(window, cx);
    }
}

impl EntityInputHandler for WorkspaceView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, actual) = sidebar::query_text_for_utf16_range(
            self.target_text(self.text_input_target),
            range_utf16,
        );
        *adjusted_range = Some(actual);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self
            .target_text(self.text_input_target)
            .encode_utf16()
            .count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let marked = self.active_marked_range()?;
        let text = self.target_text(self.text_input_target);
        let start = sidebar::byte_to_utf16_in_str(text, marked.start.min(text.len()));
        let end = sidebar::byte_to_utf16_in_str(text, marked.end.min(text.len())).max(start);
        Some(start..end)
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text_marked = None;
        let focus = self.target_focus(self.text_input_target);
        window.notify_text_input_changed(&focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.text_input_target;
        let marked = self.active_marked_range();
        let (next, _) =
            sidebar::apply_query_utf16_edit(self.target_text(target), range_utf16, marked, text);
        self.text_marked = None;
        self.set_target_text(target, next, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.text_input_target;
        let marked = self.active_marked_range();
        let (next, start) = sidebar::apply_query_utf16_edit(
            self.target_text(target),
            range_utf16,
            marked,
            new_text,
        );
        self.text_marked = if new_text.is_empty() {
            None
        } else {
            Some((target, start..start + new_text.len()))
        };
        self.set_target_text(target, next, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(
            element_bounds.origin,
            size(px(1.0), px(self.theme.typography.font_size_ui)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(
            self.target_text(self.text_input_target)
                .encode_utf16()
                .count(),
        )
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.clone();
        let zen = self.state.is_zen_mode();
        let chrome = chrome_visibility(zen, self.sidebar.is_visible());
        let view_entity = cx.entity();
        let menu_bar_slot = titlebar::layout_for(self.titlebar_platform).show_menu_bar;
        let menu_bar = (chrome.titlebar && menu_bar_slot)
            .then(|| menu_bar::render_menu_bar(&theme, &self.menu_bar, &[], &view_entity, window));

        let titlebar = chrome.titlebar.then(|| {
            titlebar::render_titlebar(
                &theme,
                TitlebarModel {
                    file_name: self.state.display_name(),
                    dirty: self.state.is_dirty(),
                    source_mode: self.state.chip_visible(),
                    maximized: window.is_maximized(),
                },
                self.titlebar_platform,
                menu_bar,
                cx.listener(Self::on_mode_chip_clicked),
                cx.listener(
                    |this: &mut Self,
                     _event: &MouseDownEvent,
                     _window: &mut Window,
                     cx: &mut Context<Self>| {
                        this.on_menu_bar_event(MenuBarEvent::Dismiss, cx);
                    },
                ),
                &self.mode_chip_focus,
            )
        });
        let update_badge = self.update_phase.badge();
        let statusbar = chrome.statusbar.then(|| {
            statusbar::render_statusbar(
                &theme,
                StatusbarModel {
                    sidebar_visible: self.sidebar.is_visible(),
                    source_mode: self.state.is_source_mode(),
                    theme_mode: self.state.theme_mode(),
                    stats: &self.stats,
                    stats_open: self.state.stats_open(),
                    error: self.state.error().or(self.state.notice()),
                    focus_mode: self.state.focus_mode(),
                    typewriter_mode: self.state.typewriter_mode(),
                    update: update_badge.as_ref(),
                },
                &self.statusbar_focus,
                cx.listener(Self::on_toggle_sidebar_clicked),
                cx.listener(Self::on_toggle_source_clicked),
                cx.listener(Self::on_toggle_theme_clicked),
                cx.listener(Self::on_toggle_stats_clicked),
                cx.listener(Self::on_update_badge_clicked),
            )
        });
        let popover = (chrome.statusbar && self.state.stats_open())
            .then(|| statusbar::render_stats_popover(&theme, &self.stats));

        let sidebar = chrome.sidebar.then(|| {
            sidebar::render_sidebar(&theme, &self.sidebar, &view_entity, &self.sidebar_focus)
        });

        // Zen mode keeps the editor's own centered write column and hides the
        // titlebar / sidebar / statusbar; focus & typewriter flags ride on the
        // editor entity untouched.
        let editor = self.editor.clone();
        let canvas: AnyElement = if zen {
            div()
                .flex()
                .flex_1()
                .w_full()
                .h_full()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .justify_center()
                .child(
                    div()
                        .h_full()
                        .w_full()
                        .max_w(px(theme.spacing.content_max_width))
                        .min_w(px(0.0))
                        .child(editor),
                )
                .into_any_element()
        } else {
            editor.into_any_element()
        };

        let find_bar = self
            .find
            .is_open()
            .then(|| find_bar::render_find_bar(&theme, &self.find, &view_entity, &self.find_focus));
        let palette = self.palette.is_open().then(|| {
            palette::render_palette(&theme, &self.palette, &view_entity, &self.palette_focus)
        });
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
            .on_action(cx.listener(Self::on_toggle_sidebar_action))
            .on_action(cx.listener(Self::on_open_folder_action))
            .on_action(cx.listener(Self::on_workspace_search_action))
            .on_action(cx.listener(Self::on_toggle_theme_action))
            .on_action(cx.listener(Self::on_toggle_source_mode_action))
            .on_action(cx.listener(Self::on_open_find))
            .on_action(cx.listener(Self::on_open_replace))
            .on_action(cx.listener(Self::on_quick_open))
            .on_action(cx.listener(Self::on_command_palette))
            .on_action(cx.listener(Self::on_toggle_zen_mode))
            .on_action(cx.listener(Self::on_dismiss_overlay))
            .on_action(cx.listener(Self::on_check_for_updates))
            .on_action(cx.listener(Self::on_install_update))
            .on_action(cx.listener(Self::on_show_outline))
            .on_action(cx.listener(Self::on_open_recent_file))
            .on_action(cx.listener(Self::on_open_markdown_guide))
            .on_action(cx.listener(Self::on_open_shortcuts_guide))
            .on_action(cx.listener(Self::on_open_log_dir))
            .on_action(cx.listener(Self::on_show_about))
            .on_key_down(cx.listener(Self::on_workspace_key_down))
            .when_some(titlebar, |root, titlebar| root.child(titlebar))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .when_some(sidebar, |row, sidebar| row.child(sidebar))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .child(canvas)
                            .when_some(find_bar, |column, bar| column.child(bar)),
                    ),
            )
            .when_some(statusbar, |root, statusbar| root.child(statusbar));

        if let Some(popover) = popover {
            root = root.child(popover);
        }
        if self.sidebar_drag.is_some() && !zen {
            root = root.child(
                div()
                    .id("sidebar-resize-overlay")
                    .occlude()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .left_0()
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(Self::on_sidebar_resize_overlay_cancel),
                    )
                    .on_mouse_move(cx.listener(Self::on_sidebar_resize_overlay_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(Self::on_mouse_up_after_sidebar_resize),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(Self::on_mouse_up_after_sidebar_resize),
                    ),
            );
        }
        if let Some(palette) = palette {
            root = root.child(palette);
        }
        root
    }
}

/// Whether `target` is already the active document; re-reading it would wipe
/// unsaved edits, undo history and writing modes.
fn is_current_document(current: Option<&Path>, target: &Path) -> bool {
    current == Some(target)
}

/// A dirty document being switched away from must be flushed synchronously:
/// replacing it cancels the pending autosave debounce before it can fire.
fn switch_needs_flush(current: Option<&Path>, should_autosave: bool, target: &Path) -> bool {
    current.is_some_and(|open| open != target) && should_autosave
}

/// Byte offset in the loaded LF-normalised buffer for a workspace search hit.
/// `search_workspace` reports offsets in raw file bytes (CRLF included), so
/// resolve via the hit's line index against the editor's own buffer instead.
fn search_hit_offset_in_buffer(buffer: &TextBuffer, line: usize) -> usize {
    buffer.line_range(line).start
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

    #[test]
    fn file_switch_plan_skips_current_file_and_flushes_dirty_other() {
        let current = Path::new("/ws/a.md");
        let other = Path::new("/ws/b.md");

        assert!(is_current_document(Some(current), current));
        assert!(!is_current_document(Some(current), other));
        assert!(!is_current_document(None, other));

        // Clicking the current file never switches or flushes it.
        assert!(!switch_needs_flush(Some(current), true, current));
        // Dirty file A switched to B must flush synchronously first.
        assert!(switch_needs_flush(Some(current), true, other));
        // Clean file, or an untitled doc with nothing autosavable, needs none.
        assert!(!switch_needs_flush(Some(current), false, other));
        assert!(!switch_needs_flush(None, false, other));
    }

    #[test]
    fn crlf_search_hit_line_maps_to_lf_buffer_offset() {
        let dir =
            std::env::temp_dir().join(format!("typort-app-search-crlf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("crlf.md");
        std::fs::write(&file, "# Title\r\n\r\nneedle here\r\n").unwrap();

        let hits =
            typort_core::search_workspace(&dir, "needle", typort_core::SearchOptions::default(), 8)
                .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        // Raw search offset counts both CRLFs; the loaded buffer is LF only.
        assert_eq!(hits[0].byte_offset, 11);

        let document = typort_core::read_file(&file).unwrap();
        assert_eq!(document.text, "# Title\n\nneedle here\n");
        let buffer = TextBuffer::from_str(&document.text);
        let offset = search_hit_offset_in_buffer(&buffer, hits[0].line);
        assert_eq!(offset, 9);
        assert_eq!(&buffer.text()[offset..offset + "needle".len()], "needle");
        assert_ne!(offset, hits[0].byte_offset);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writing_modes_are_mirrored_and_reset_with_document_swaps() {
        let mut state = WorkspaceState::new_untitled();
        assert!(!state.focus_mode());
        assert!(!state.typewriter_mode());
        state.set_writing_modes(true, false);
        assert!(state.focus_mode());
        assert!(!state.typewriter_mode());
        state.set_writing_modes(true, true);
        assert!(state.focus_mode());
        assert!(state.typewriter_mode());

        state.reset_untitled();
        assert!(!state.focus_mode());
        assert!(!state.typewriter_mode());

        state.set_writing_modes(false, true);
        state.set_loaded(PathBuf::from("notes.md"), LineEnding::Lf);
        assert!(!state.focus_mode());
        assert!(!state.typewriter_mode());
    }

    #[test]
    fn zen_mode_hides_all_chrome_and_restores_previous_sidebar_state() {
        let mut state = WorkspaceState::new_untitled();
        assert!(!state.is_zen_mode());
        assert_eq!(
            chrome_visibility(false, true),
            ChromeVisibility {
                titlebar: true,
                sidebar: true,
                statusbar: true,
            }
        );
        assert_eq!(
            chrome_visibility(false, false),
            ChromeVisibility {
                titlebar: true,
                sidebar: false,
                statusbar: true,
            }
        );
        assert_eq!(
            chrome_visibility(true, true),
            ChromeVisibility {
                titlebar: false,
                sidebar: false,
                statusbar: false,
            }
        );
        assert_eq!(
            chrome_visibility(true, false),
            ChromeVisibility {
                titlebar: false,
                sidebar: false,
                statusbar: false,
            }
        );

        // Entering Zen leaves the sidebar's own expanded flag untouched, so
        // leaving restores exactly what was visible before.
        let sidebar_visible = true;
        state.set_zen_mode(true);
        assert!(state.is_zen_mode());
        let hidden = chrome_visibility(state.is_zen_mode(), sidebar_visible);
        assert!(!hidden.titlebar && !hidden.sidebar && !hidden.statusbar);
        state.set_zen_mode(false);
        assert!(!state.is_zen_mode());
        assert_eq!(
            chrome_visibility(state.is_zen_mode(), sidebar_visible),
            ChromeVisibility {
                titlebar: true,
                sidebar: true,
                statusbar: true,
            }
        );

        // A sidebar that was collapsed before Zen stays collapsed afterwards.
        state.set_zen_mode(true);
        let restored = chrome_visibility(state.is_zen_mode(), false);
        assert!(!restored.titlebar && !restored.sidebar && !restored.statusbar);
        state.set_zen_mode(false);
        assert_eq!(
            chrome_visibility(state.is_zen_mode(), false),
            ChromeVisibility {
                titlebar: true,
                sidebar: false,
                statusbar: true,
            }
        );
    }

    #[test]
    fn zen_mode_survives_document_swaps_and_keeps_writing_modes() {
        let mut state = WorkspaceState::new_untitled();
        state.set_writing_modes(true, true);
        state.set_zen_mode(true);
        assert!(state.focus_mode());
        assert!(state.typewriter_mode());

        state.set_loaded(PathBuf::from("notes/a.md"), LineEnding::Lf);
        assert!(state.is_zen_mode(), "opening a document keeps Zen mode");
        assert!(
            state.focus_mode(),
            "Zen keeps focus mode across document swaps"
        );
        assert!(
            state.typewriter_mode(),
            "Zen keeps typewriter mode across document swaps"
        );

        state.set_writing_modes(false, true);
        state.reset_untitled();
        assert!(state.is_zen_mode(), "New keeps Zen mode");
        assert!(!state.focus_mode());
        assert!(
            state.typewriter_mode(),
            "Zen keeps typewriter mode across File → New"
        );

        // Outside Zen the plain swap semantics stay: writing modes reset.
        state.set_zen_mode(false);
        state.set_writing_modes(true, true);
        state.set_loaded(PathBuf::from("notes/b.md"), LineEnding::Lf);
        assert!(!state.focus_mode());
        assert!(!state.typewriter_mode());

        state.set_writing_modes(true, true);
        state.reset_untitled();
        assert!(!state.focus_mode());
        assert!(!state.typewriter_mode());
    }

    #[test]
    fn document_swap_reanchors_open_find_bar_and_drops_stale_offsets() {
        let mut find = FindBarState::new();
        find.open(false);
        find.set_query("foo");
        find.refresh("foo foo foo foo foo");
        find.next();
        find.next();
        assert_eq!(find.count_label(), "3/5");
        assert!(find.matches().iter().all(|m| m.range.end <= 19));

        // Simulates `replace_with_document` swapping to a shorter document.
        assert!(refresh_find_for_document(&mut find, "xx foo"));
        assert_eq!(find.count_label(), "1/1");
        assert_eq!(find.active_index(), Some(0));
        assert_eq!(find.matches()[0].range, 3..6);
        assert!(
            find.matches().iter().all(|m| m.range.end <= 6),
            "open bar holds no byte range from the previous document"
        );

        // `new_untitled` swaps to an empty buffer.
        assert!(refresh_find_for_document(&mut find, ""));
        assert!(find.matches().is_empty());
        assert_eq!(find.active_index(), None);
        assert_eq!(find.count_label(), "0/0");
        assert!(find.is_open(), "the bar stays open on the new document");

        // A closed bar keeps its remembered query and is not marked dirty.
        let mut closed = FindBarState::new();
        closed.set_query("foo");
        assert!(!refresh_find_for_document(&mut closed, "foo foo"));
        assert!(closed.matches().is_empty());
        assert_eq!(closed.query(), "foo");
    }

    #[test]
    fn dismiss_priority_is_palette_then_find_then_zen() {
        assert_eq!(overlay_dismiss_target(false, false, false), None);
        assert_eq!(
            overlay_dismiss_target(false, false, true),
            Some(OverlayDismiss::ZenMode)
        );
        assert_eq!(
            overlay_dismiss_target(false, true, false),
            Some(OverlayDismiss::FindBar)
        );
        assert_eq!(
            overlay_dismiss_target(false, true, true),
            Some(OverlayDismiss::FindBar),
            "find bar closes before Zen mode"
        );
        assert_eq!(
            overlay_dismiss_target(true, false, false),
            Some(OverlayDismiss::CommandPalette)
        );
        assert_eq!(
            overlay_dismiss_target(true, false, true),
            Some(OverlayDismiss::CommandPalette)
        );
        assert_eq!(
            overlay_dismiss_target(true, true, false),
            Some(OverlayDismiss::CommandPalette),
            "palette closes before the find bar"
        );
        assert_eq!(
            overlay_dismiss_target(true, true, true),
            Some(OverlayDismiss::CommandPalette)
        );
    }

    /// Renders every Live block and Source line of `editor` and verifies the
    /// visual spans cover each line's text on UTF-8 boundaries without panic.
    fn assert_all_rows_render_cleanly(editor: &EditorState, theme: &ThemeTokens) {
        let blocks = &editor.ast().blocks;
        let projected = editor.projected();
        assert_eq!(projected.len(), blocks.len());
        for (index, (projected, block)) in projected.iter().zip(blocks).enumerate() {
            let visual = typort_editor::build_block_row_visual(projected, block, theme);
            if visual.hr {
                // Thematic breaks draw as a horizontal rule with no text lines.
                continue;
            }
            assert!(!visual.lines.is_empty(), "block {index} produced no lines");
            for line in &visual.lines {
                let mut cursor = 0;
                for span in &line.spans {
                    assert_eq!(span.range.start, cursor, "spans must stay contiguous");
                    assert!(
                        line.text.is_char_boundary(span.range.start)
                            && line.text.is_char_boundary(span.range.end),
                        "span {:?} splits a UTF-8 character in {:?}",
                        span.range,
                        line.text
                    );
                    cursor = span.range.end;
                }
                assert_eq!(cursor, line.text.len(), "spans must cover the whole line");
            }
        }
        for line in 0..editor.buffer().len_lines() {
            let visual = typort_editor::build_source_row_visual(editor, line, theme);
            assert_eq!(visual.lines.len(), 1);
            let rendered = &visual.lines[0];
            let mut cursor = 0;
            for span in &rendered.spans {
                assert_eq!(span.range.start, cursor);
                assert!(
                    rendered.text.is_char_boundary(span.range.start)
                        && rendered.text.is_char_boundary(span.range.end),
                    "source line {line} span {:?} splits a UTF-8 character",
                    span.range
                );
                cursor = span.range.end;
            }
            assert_eq!(cursor, rendered.text.len());
        }
    }

    #[test]
    fn replace_with_document_swap_renders_cjk_yaml_frontmatter_and_code_fences() {
        let theme = ThemeTokens::for_mode(ThemeMode::Light);
        let markdown = "---\ntitle: 中文标题\ntags: [前端, yaml]\n---\n\n# 标题 😀\n\n正文 **加粗** `代码` [链接](https://example.com/中文)\n\n```rust\nfn 主函数() {\n    let 文本 = \"你好，世界\";\n    // 中文注释\n}\n```\n\n- [ ] 待办事项\n- [x] 已完成\n\n> 引用块\n";

        // Mirror `replace_with_document`: swap workspace state to the loaded
        // path + line ending, then build the fresh editor from the document.
        let mut state = WorkspaceState::new_untitled();
        state.set_notice("旧提示");
        state.set_loaded(PathBuf::from("笔记/中文.md"), LineEnding::CrLf);
        assert_eq!(state.path(), Some(Path::new("笔记/中文.md")));
        assert_eq!(state.display_name(), "中文.md");
        assert_eq!(state.line_ending(), LineEnding::CrLf);
        assert_eq!(state.notice(), None, "document swap drops stale hints");
        assert!(!state.is_source_mode());

        let editor = EditorState::new(markdown);
        assert_all_rows_render_cleanly(&editor, &theme);
        assert!(
            editor.ast().blocks.len() > 3,
            "frontmatter + heading + paragraph + fence + tasks + quote parse"
        );

        // Swapping to a shorter CJK document afterwards (and to an empty one)
        // must keep every row addressable with fresh byte ranges.
        let short_state = WorkspaceState::from_loaded(PathBuf::from("笔记/短.md"), LineEnding::Lf);
        assert_eq!(short_state.display_name(), "短.md");
        let short = EditorState::new("# 短\n\n中文");
        assert_all_rows_render_cleanly(&short, &theme);

        let empty_state = WorkspaceState::from_loaded(PathBuf::from("空.md"), LineEnding::Lf);
        assert_eq!(empty_state.display_name(), "空.md");
        let empty = EditorState::new("");
        assert_all_rows_render_cleanly(&empty, &theme);
    }

    #[test]
    fn notice_is_transient_and_cleared_by_document_swap_or_error() {
        let mut state = WorkspaceState::new_untitled();
        assert_eq!(state.notice(), None);
        state.set_notice("崩溃日志路径已复制");
        assert_eq!(state.notice(), Some("崩溃日志路径已复制"));
        state.clear_notice();
        assert_eq!(state.notice(), None);

        state.set_notice("提示一");
        state.set_error("保存失败");
        assert_eq!(state.notice(), None, "errors replace stale notices");
        assert_eq!(state.error(), Some("保存失败"));

        state.set_notice("提示二");
        state.set_loaded(PathBuf::from("a.md"), LineEnding::Lf);
        assert_eq!(state.notice(), None);
        state.set_notice("提示三");
        state.reset_untitled();
        assert_eq!(state.notice(), None);
    }
}
