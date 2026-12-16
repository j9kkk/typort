//! [`EditorView`] — the GPUI entity hosting the Typort editor canvas — and the
//! pure [`EditorState`] that owns the Rope buffer, AST projection, mode,
//! history and IME bookkeeping.
//!
//! Live Preview and Source mode render through virtualized GPUI lists
//! (`ListState` + `list`) whose rows are custom [`RowElement`]s. The element
//! layer shapes text with `Window::text_system`, records geometry for mouse
//! hit-testing, and paints all decorations from [`ThemeTokens`] colors.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, Edges, Element, ElementId,
    ElementInputHandler, Entity, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, KeyDownEvent, LayoutId, ListAlignment, ListOffset, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Subscription, Window,
    anchored, deferred, div, list, point, px, size,
};
use typort_core::{
    BlockKind, BlockNode, ByteOffset, DocumentAst, EditOp, InlineKind, InlineSpan, ProjectedBlock,
    SearchMatch, Selection, SmartEdit, TextBuffer, auto_pair_char, parse_document,
    project_document, smart_backspace, smart_enter, smart_tab,
};
use typort_theme::{ThemeMode, ThemeTokens};

use crate::actions::{
    Backspace, Delete, EDITOR_CONTEXT, End, Enter, Home, IndentLine, InsertLink, MoveDown,
    MoveLeft, MoveRight, MoveUp, OutdentLine, Redo, SelectAll, SelectDown, SelectEnd, SelectHome,
    SelectLeft, SelectRight, SelectUp, SetHeading, SetParagraph, ToggleBold, ToggleFocusMode,
    ToggleItalic, ToggleSourceMode, ToggleTypewriterMode, Undo,
};
use crate::block_render::{
    LayoutCache, RowDecorations, RowElement, RowGeometry, RowKind, RowVisual, apply_focus_dim,
    to_hsla, to_rgba,
};
use crate::context_menu::{
    ContextMenuAction, ContextMenuChecked, ContextMenuController, render_context_menu,
};
use crate::input::{ImeComposition, ImeState};
use crate::source_render::{build_source_row_visual, search_highlights_for_source_line};

/// Rendering mode of the editor canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// Typora-like seam-free live preview (Active-Token Concealment).
    Live,
    /// Raw Markdown with line numbers and syntax coloring.
    Source,
}

/// Events emitted by [`EditorView`] so desktop shells can mirror document
/// state (dirty flag, autosave schedule, mode chip, status-bar stats) without
/// reaching into the view's internals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorEvent {
    /// The buffer content, selection, caret or focus state changed.
    Changed,
    /// The canvas switched between Live Preview and Source mode.
    ModeChanged(ViewMode),
    /// Throttled report of the active block / top visible block byte offset
    /// while scrolling or moving the caret, for outline linkage (M2-3).
    ViewportByteChanged(ByteOffset),
}

/// Scroll position retained across mode switches, keyed by document byte
/// offset instead of a block/line index (blocks and lines differ per mode).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollAnchor {
    pub byte_offset: ByteOffset,
    pub offset_in_item: f32,
}

impl Default for ScrollAnchor {
    fn default() -> Self {
        Self {
            byte_offset: 0,
            offset_in_item: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineWrap {
    Bold,
    Italic,
    Link,
}

impl InlineWrap {
    fn matches(self, kind: &InlineKind) -> bool {
        matches!(
            (self, kind),
            (InlineWrap::Bold, InlineKind::Bold)
                | (InlineWrap::Italic, InlineKind::Italic)
                | (InlineWrap::Link, InlineKind::Link { .. })
        )
    }

    fn marker(self) -> &'static str {
        match self {
            InlineWrap::Bold => "**",
            InlineWrap::Italic => "*",
            InlineWrap::Link => "",
        }
    }
}

/// Target pixel scroll offset that puts the block spanning
/// `block_top..block_top + block_height` (document space) on the viewport's
/// vertical centre line, clamped to `0..=(content_height - viewport_height)`.
pub fn typewriter_scroll_target(
    block_top: f32,
    block_height: f32,
    viewport_height: f32,
    content_height: f32,
) -> f32 {
    let raw = block_top + block_height / 2.0 - viewport_height / 2.0;
    let max_scroll = (content_height - viewport_height).max(0.0);
    raw.clamp(0.0, max_scroll)
}

/// Byte offset reported for a virtualized Live list whose top item is
/// `item_ix`.
///
/// GPUI's `ListState::logical_scroll_top()` can report `item_ix ==
/// blocks.len()` when scrolled to the very bottom; clamp such out-of-range
/// indices to the last block instead of falling back to byte 0.
pub fn live_viewport_offset(blocks: &[BlockNode], item_ix: usize) -> ByteOffset {
    blocks
        .get(item_ix)
        .or_else(|| blocks.last())
        .map_or(0, |block| block.range.start)
}

/// Byte offset reported for a virtualized Source list whose first visible line
/// is `visible_start`.
///
/// Scroll handlers receive [`gpui::ListScrollEvent::visible_range`], whose
/// start index can sit at (or past) the end of the buffer: an empty trailing
/// row, or a stale range right after a document swap. Clamp to the last line
/// (and return `0` for an empty buffer) before indexing.
pub fn source_viewport_offset(buffer: &TextBuffer, visible_start: usize) -> ByteOffset {
    let line_count = buffer.len_lines();
    if line_count == 0 {
        return 0;
    }
    buffer.line_range(visible_start.min(line_count - 1)).start
}

/// Pure editing state: one Rope truth source plus its derived AST/projection.
pub struct EditorState {
    buffer: TextBuffer,
    ast: DocumentAst,
    text: String,
    mode: ViewMode,
    focused: bool,
    projected: Vec<ProjectedBlock>,
    pub(crate) ime: ImeState,
    pub(crate) ime_composition: Option<ImeComposition>,
    scroll_anchor: ScrollAnchor,
    focus_mode: bool,
    typewriter_mode: bool,
    search_matches: Vec<SearchMatch>,
    active_search: Option<usize>,
    pending_scroll: Option<ByteOffset>,
    viewport_byte: ByteOffset,
    last_reported_viewport_byte: Option<ByteOffset>,
    pending_typewriter_center: bool,
}

impl EditorState {
    pub fn new(text: &str) -> Self {
        let buffer = TextBuffer::from_str(text);
        let mut state = Self {
            buffer,
            ast: DocumentAst {
                version: 0,
                blocks: Vec::new(),
            },
            text: String::new(),
            mode: ViewMode::Live,
            focused: true,
            projected: Vec::new(),
            ime: ImeState::default(),
            ime_composition: None,
            scroll_anchor: ScrollAnchor::default(),
            focus_mode: false,
            typewriter_mode: false,
            search_matches: Vec::new(),
            active_search: None,
            pending_scroll: None,
            viewport_byte: 0,
            last_reported_viewport_byte: None,
            pending_typewriter_center: false,
        };
        state.refresh();
        state
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    pub fn ast(&self) -> &DocumentAst {
        &self.ast
    }

    pub fn projected(&self) -> &[ProjectedBlock] {
        &self.projected
    }

    pub fn selection(&self) -> Selection {
        self.buffer.selection()
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn ime(&self) -> &ImeState {
        &self.ime
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn scroll_anchor(&self) -> ScrollAnchor {
        self.scroll_anchor
    }

    pub fn set_scroll_anchor(&mut self, anchor: ScrollAnchor) {
        self.scroll_anchor = anchor;
    }

    // ---- Immersion modes -------------------------------------------------

    /// Whether focus mode (F8) is enabled: non-caret blocks dim.
    pub fn focus_mode(&self) -> bool {
        self.focus_mode
    }

    pub fn set_focus_mode(&mut self, enabled: bool) {
        self.focus_mode = enabled;
    }

    /// Toggle focus mode and return its new state.
    pub fn toggle_focus_mode(&mut self) -> bool {
        self.focus_mode = !self.focus_mode;
        self.focus_mode
    }

    /// Whether typewriter mode (F9) is enabled: the caret block centres.
    pub fn typewriter_mode(&self) -> bool {
        self.typewriter_mode
    }

    pub fn set_typewriter_mode(&mut self, enabled: bool) {
        self.typewriter_mode = enabled;
        self.pending_typewriter_center = enabled;
    }

    /// Toggle typewriter mode and return its new state.
    pub fn toggle_typewriter_mode(&mut self) -> bool {
        let enabled = !self.typewriter_mode;
        self.set_typewriter_mode(enabled);
        enabled
    }

    /// Whether a typewriter-centre request is still waiting for the target
    /// row to be laid out (prepainted) before scrolling it to the centre line.
    pub fn typewriter_center_pending(&self) -> bool {
        self.pending_typewriter_center
    }

    /// Arm a typewriter-centre pass; a no-op while typewriter mode is off.
    pub fn request_typewriter_center(&mut self) {
        self.pending_typewriter_center = self.typewriter_mode;
    }

    /// Drop any outstanding typewriter-centre request.
    pub fn cancel_typewriter_center(&mut self) {
        self.pending_typewriter_center = false;
    }

    /// Resolve the pending typewriter-centre request once the target row has
    /// been laid out (`row_ready`). Returns `true` exactly once per request.
    pub fn resolve_typewriter_center(&mut self, row_ready: bool) -> bool {
        if !self.pending_typewriter_center {
            return false;
        }
        if !self.typewriter_mode {
            self.pending_typewriter_center = false;
            return false;
        }
        if !row_ready {
            return false;
        }
        self.pending_typewriter_center = false;
        true
    }

    /// Index of the block holding the caret, used by focus mode.
    pub fn active_block_index(&self) -> Option<usize> {
        if self.ast.blocks.is_empty() {
            None
        } else {
            Some(self.block_index_for_byte(self.buffer.selection().head))
        }
    }

    /// Opacity applied to `block_index` in the current focus-mode state.
    pub fn block_opacity(&self, block_index: usize, theme: &ThemeTokens) -> f32 {
        if self.focus_mode && self.active_block_index() != Some(block_index) {
            theme.focus_dim_opacity
        } else {
            1.0
        }
    }

    // ---- Search highlights -----------------------------------------------

    /// Current in-document search matches rendered as background highlights.
    pub fn search_matches(&self) -> &[SearchMatch] {
        &self.search_matches
    }

    /// Index of the emphasised active match, clamped at insertion time.
    pub fn active_search_index(&self) -> Option<usize> {
        self.active_search
    }

    /// Replace search highlight state; out-of-range active indices are dropped.
    pub fn set_search_highlights(
        &mut self,
        matches: Vec<SearchMatch>,
        active_index: Option<usize>,
    ) {
        self.active_search = active_index.filter(|index| *index < matches.len());
        self.search_matches = matches;
    }

    // ---- Navigation / viewport reporting ---------------------------------

    /// Byte anchor of `offset` in the active view mode: the containing block's
    /// start in Live Preview and the containing line's start in Source mode.
    pub fn viewport_anchor_for_offset(&self, offset: ByteOffset) -> ByteOffset {
        let clamped = self.snap_offset(offset);
        match self.mode {
            ViewMode::Live => {
                if self.ast.blocks.is_empty() {
                    0
                } else {
                    let index = self.block_index_for_byte(clamped);
                    self.ast
                        .blocks
                        .get(index)
                        .map_or(0, |block| block.range.start)
                }
            }
            ViewMode::Source => {
                let line = self.buffer.byte_to_line(clamped);
                self.buffer.line_range(line).start
            }
        }
    }

    /// Item index (Live block / Source line) that should be scrolled into view
    /// for `offset` in the current view mode.
    pub fn scroll_target_item(&self, offset: ByteOffset) -> usize {
        let clamped = self.snap_offset(offset);
        match self.mode {
            ViewMode::Live => self.block_index_for_byte(clamped),
            ViewMode::Source => self.buffer.byte_to_line(clamped),
        }
    }

    /// Shared outline/workspace-search navigation entry point.
    ///
    /// `select == true` moves the caret to `offset`; `select == false` only
    /// requests the scroll. Either way the request is recorded in
    /// `pending_scroll` for [`EditorView`] to apply to the active list
    /// (Live block or Source line), and the viewport anchor updates in both
    /// modes.
    pub fn scroll_to_byte(&mut self, offset: ByteOffset, select: bool) {
        let snapped = self.snap_offset(offset);
        if select {
            self.set_selection(Selection::collapsed(snapped));
        }
        self.pending_scroll = Some(snapped);
        self.viewport_byte = self.viewport_anchor_for_offset(snapped);
    }

    /// Offset requested by the last [`Self::scroll_to_byte`], if not yet
    /// applied by the view.
    pub fn pending_scroll(&self) -> Option<ByteOffset> {
        self.pending_scroll
    }

    /// Consume the pending scroll request.
    pub fn take_pending_scroll(&mut self) -> Option<ByteOffset> {
        self.pending_scroll.take()
    }

    /// Current viewport / active block byte offset.
    pub fn viewport_byte(&self) -> ByteOffset {
        self.viewport_byte
    }

    /// Record a viewport offset caused by user scrolling.
    pub fn set_viewport_byte_from_scroll(&mut self, offset: ByteOffset) {
        self.viewport_byte = self.viewport_anchor_for_offset(offset);
    }

    /// Return the viewport offset when it changed since the last report.
    /// Repeated caret moves inside one block/line yield `None` (throttled).
    pub fn poll_viewport_event(&mut self) -> Option<ByteOffset> {
        if self.last_reported_viewport_byte == Some(self.viewport_byte) {
            None
        } else {
            self.last_reported_viewport_byte = Some(self.viewport_byte);
            Some(self.viewport_byte)
        }
    }

    fn snap_offset(&self, offset: ByteOffset) -> ByteOffset {
        let mut clamped = offset.min(self.text.len());
        while clamped > 0 && !self.text.is_char_boundary(clamped) {
            clamped -= 1;
        }
        clamped
    }

    fn sync_viewport_byte_from_caret(&mut self) {
        let head = self.buffer.selection().head;
        self.viewport_byte = self.viewport_anchor_for_offset(head);
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
        self.sync_viewport_byte_from_caret();
        self.request_typewriter_center();
    }

    pub fn toggle_source_mode(&mut self) -> ViewMode {
        self.mode = match self.mode {
            ViewMode::Live => ViewMode::Source,
            ViewMode::Source => ViewMode::Live,
        };
        self.sync_viewport_byte_from_caret();
        self.request_typewriter_center();
        self.mode
    }

    pub fn set_focused(&mut self, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.reproject();
        }
    }

    pub fn set_selection(&mut self, selection: Selection) {
        self.settle_ime();
        self.buffer.set_selection(selection);
        self.reproject();
        self.sync_viewport_byte_from_caret();
        self.request_typewriter_center();
    }

    /// End an active IME composition, keeping its pre-edit text in the buffer
    /// as a single undoable edit, then drop IME bookkeeping.
    pub(crate) fn settle_ime(&mut self) {
        let Some(comp) = self.ime_composition.take() else {
            self.ime.clear();
            return;
        };
        let Some(marked) = self.ime.marked_range.clone() else {
            self.ime.clear();
            return;
        };
        let preedit = self.text.get(marked.clone()).unwrap_or("").to_owned();
        let before = EditOp::replace(marked, comp.removed.clone());
        let after = EditOp::replace(comp.origin_range.clone(), preedit);
        let selection_after = self.buffer.selection();
        self.buffer
            .record_composition(before, after, comp.selection_before, selection_after);
        self.ime.clear();
    }

    /// Record a retained pre-edit composition as one undoable transaction.
    pub(crate) fn record_ime_composition(&mut self, comp: ImeComposition) {
        let Some(marked) = self.ime.marked_range.clone() else {
            return;
        };
        let preedit = self.text.get(marked.clone()).unwrap_or("").to_owned();
        let before = EditOp::replace(marked, comp.removed.clone());
        let after = EditOp::replace(comp.origin_range, preedit);
        let selection_after = self.buffer.selection();
        self.buffer
            .record_composition(before, after, comp.selection_before, selection_after);
    }

    /// Record a completed IME composition as one undoable transaction.
    pub(crate) fn record_composition(
        &mut self,
        before: EditOp,
        after: EditOp,
        selection_before: Selection,
        selection_after: Selection,
    ) {
        self.buffer
            .record_composition(before, after, selection_before, selection_after);
    }

    /// Cancel an active IME composition: restore the pre-composition text and
    /// selection without touching the undo history.
    pub(crate) fn restore_ime_origin(&mut self, comp: ImeComposition) {
        let target = self.ime.marked_range.clone().unwrap_or(comp.origin_range);
        self.ime.clear();
        self.replace_with_selection_untracked(target, &comp.removed, comp.selection_before);
    }

    fn projection_selection(&self) -> Selection {
        if self.focused {
            self.buffer.selection()
        } else {
            // A sentinel outside every block: nothing is highlighted, so every
            // syntax marker folds in Live Preview.
            Selection::collapsed(usize::MAX)
        }
    }

    fn reproject(&mut self) {
        let selection = self.projection_selection();
        self.projected = project_document(&self.ast, &self.text, &selection);
    }

    /// Re-read the Rope text, reparse and reproject. Called after every buffer
    /// mutation (the Rope remains the single source of truth).
    fn refresh(&mut self) {
        let text = self.buffer.text();
        let ast = parse_document(&text, self.buffer.version());
        let selection = self.projection_selection();
        let projected = project_document(&ast, &text, &selection);
        self.text = text;
        self.ast = ast;
        self.projected = projected;
        self.sync_viewport_byte_from_caret();
        self.request_typewriter_center();
    }

    /// Replace `range` in the buffer and restore `selection_after`.
    /// Does not touch IME state; callers own mark/unmark bookkeeping.
    pub(crate) fn replace_with_selection(
        &mut self,
        range: Range<ByteOffset>,
        inserted: &str,
        selection_after: Selection,
    ) {
        let _ = self.buffer.apply_edit(EditOp::replace(range, inserted));
        self.buffer.set_selection(selection_after);
        self.refresh();
    }

    /// Apply a transient edit (IME pre-edit) without touching the undo
    /// history, then restore `selection_after`.
    pub(crate) fn replace_with_selection_untracked(
        &mut self,
        range: Range<ByteOffset>,
        inserted: &str,
        selection_after: Selection,
    ) {
        let _ = self
            .buffer
            .apply_untracked_edit(EditOp::replace(range, inserted));
        self.buffer.set_selection(selection_after);
        self.refresh();
    }

    // ---- Editing ---------------------------------------------------------

    /// Apply a pure `smart_edit` proposal as one undoable edit.
    ///
    /// Closer-skip proposals (`auto_pair_char` stepping over an existing
    /// closing symbol) carry an empty insert at the caret; they only move the
    /// selection and must not bump `buffer.version()` or push an empty undo
    /// transaction.
    pub(crate) fn apply_smart_edit(&mut self, edit: SmartEdit) {
        self.settle_ime();
        if edit.op.range.is_empty() && edit.op.inserted.is_empty() {
            self.set_selection(edit.selection);
            return;
        }
        let _ = self.buffer.apply_edit(edit.op);
        self.buffer.set_selection(edit.selection);
        self.refresh();
    }

    pub fn insert_text(&mut self, text: &str) {
        self.settle_ime();
        let range = self.selection().range();
        let caret = range.start + text.len();
        self.replace_with_selection(range, text, Selection::collapsed(caret));
    }

    /// Enter: continue list/quote markers or exit an empty item via
    /// `smart_edit`; IME pre-edit keeps the plain newline path (no mistrigger).
    pub fn insert_newline(&mut self) {
        if !self.ime.is_marked() {
            let selection = self.selection();
            if let Some(edit) = smart_enter(&self.text, selection) {
                self.apply_smart_edit(edit);
                return;
            }
        }
        self.insert_text("\n");
    }

    pub fn backspace(&mut self) {
        if !self.ime.is_marked() {
            let selection = self.selection();
            if selection.is_collapsed()
                && let Some(edit) = smart_backspace(&self.text, selection)
            {
                self.apply_smart_edit(edit);
                return;
            }
        }
        self.settle_ime();
        let selection = self.selection();
        if !selection.is_collapsed() {
            let range = selection.range();
            let start = range.start;
            self.replace_with_selection(range, "", Selection::collapsed(start));
            return;
        }
        let head = selection.head;
        if head == 0 {
            return;
        }
        let prev = prev_boundary(&self.text, head);
        self.replace_with_selection(prev..head, "", Selection::collapsed(prev));
    }

    /// Tab: indent selected/current list item(s) by two spaces.
    /// Returns whether the document changed.
    pub fn indent_line(&mut self) -> bool {
        self.smart_tab_action(false)
    }

    /// Shift+Tab: outdent selected/current list item(s) by two spaces.
    /// Returns whether the document changed.
    pub fn outdent_line(&mut self) -> bool {
        self.smart_tab_action(true)
    }

    fn smart_tab_action(&mut self, outdent: bool) -> bool {
        if self.ime.is_marked() {
            return false;
        }
        let selection = self.selection();
        let Some(edit) = smart_tab(&self.text, selection, outdent) else {
            return false;
        };
        self.apply_smart_edit(edit);
        true
    }

    /// Type a character through the smart-input path: auto-pair opening
    /// symbols only when no IME composition is marked.
    pub(crate) fn insert_typed_char_or_pair(&mut self, ch: char) -> bool {
        if self.ime.is_marked() {
            return false;
        }
        let selection = self.selection();
        let Some(edit) = auto_pair_char(&self.text, selection, ch) else {
            return false;
        };
        self.apply_smart_edit(edit);
        true
    }

    pub fn delete_forward(&mut self) {
        self.settle_ime();
        let selection = self.selection();
        if !selection.is_collapsed() {
            let range = selection.range();
            let start = range.start;
            self.replace_with_selection(range, "", Selection::collapsed(start));
            return;
        }
        let head = selection.head;
        if head >= self.text.len() {
            return;
        }
        let next = next_boundary(&self.text, head);
        self.replace_with_selection(head..next, "", Selection::collapsed(head));
    }

    pub fn undo(&mut self) -> bool {
        if let Some(comp) = self.ime_composition.take() {
            self.restore_ime_origin(comp);
            return true;
        }
        if self.buffer.undo().is_some() {
            self.ime.clear();
            self.refresh();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(comp) = self.ime_composition.take() {
            self.restore_ime_origin(comp);
        } else {
            self.ime.clear();
        }
        if self.buffer.redo().is_some() {
            self.refresh();
            true
        } else {
            false
        }
    }

    pub fn select_all(&mut self) {
        let end = self.text.len();
        self.set_selection(Selection {
            anchor: 0,
            head: end,
        });
    }

    // ---- Caret movement --------------------------------------------------

    pub fn move_left(&mut self, extend: bool) {
        let selection = self.selection();
        let target = if extend || selection.is_collapsed() {
            prev_boundary(&self.text, selection.head)
        } else {
            selection.range().start
        };
        self.select_or_move(selection, target, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        let selection = self.selection();
        let target = if extend || selection.is_collapsed() {
            next_boundary(&self.text, selection.head)
        } else {
            selection.range().end
        };
        self.select_or_move(selection, target, extend);
    }

    pub fn move_home(&mut self, extend: bool) {
        let selection = self.selection();
        let line = self.buffer.byte_to_line(selection.head);
        let start = self.buffer.line_range(line).start;
        self.select_or_move(selection, start, extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        let selection = self.selection();
        let line = self.buffer.byte_to_line(selection.head);
        let end = self.buffer.line_range(line).end;
        self.select_or_move(selection, end, extend);
    }

    pub fn move_up(&mut self, extend: bool) {
        self.move_vertical(false, extend);
    }

    pub fn move_down(&mut self, extend: bool) {
        self.move_vertical(true, extend);
    }

    fn select_or_move(&mut self, previous: Selection, target: ByteOffset, extend: bool) {
        let next = if extend {
            Selection {
                anchor: previous.anchor,
                head: target,
            }
        } else {
            Selection::collapsed(target)
        };
        self.set_selection(next);
    }

    fn move_vertical(&mut self, down: bool, extend: bool) {
        let selection = self.selection();
        let head = selection.head;
        let line = self.buffer.byte_to_line(head);
        let lr = self.buffer.line_range(line);
        let column = self.text[lr.start..head.min(lr.end)].chars().count();
        let last_line = self.buffer.len_lines().saturating_sub(1);

        let target = if down {
            if line >= last_line {
                self.text.len()
            } else {
                let tr = self.buffer.line_range(line + 1);
                let slice = &self.text[tr.clone()];
                tr.start + char_col_to_byte(slice, column)
            }
        } else if line == 0 {
            0
        } else {
            let tr = self.buffer.line_range(line - 1);
            let slice = &self.text[tr.clone()];
            tr.start + char_col_to_byte(slice, column)
        };
        self.select_or_move(selection, target, extend);
    }

    // ---- Formatting ------------------------------------------------------

    fn enclosing_span(&self, selection: Selection, wrap: InlineWrap) -> Option<InlineSpan> {
        let sel_range = selection.range();
        self.ast
            .blocks
            .iter()
            .flat_map(|block| block.inlines.iter())
            .find(|span| {
                wrap.matches(&span.kind)
                    && if selection.is_collapsed() {
                        span.range.start <= selection.head && selection.head <= span.range.end
                    } else {
                        sel_range.start >= span.range.start && sel_range.end <= span.range.end
                    }
            })
            .cloned()
    }

    fn unwrap_span(&mut self, span: &InlineSpan) {
        let selection = self.buffer.selection();
        let inner_len = span.content_range.len();
        let total_len = span.range.len();
        let shift = total_len - inner_len;
        let map = |offset: usize| -> usize {
            if offset <= span.range.start {
                offset
            } else if offset >= span.range.end {
                offset - shift
            } else if offset <= span.content_range.start {
                span.range.start
            } else if offset >= span.content_range.end {
                span.range.start + inner_len
            } else {
                span.range.start + (offset - span.content_range.start)
            }
        };
        let new_selection = Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        };
        let inner = self.text[span.content_range.clone()].to_owned();
        self.settle_ime();
        self.replace_with_selection(span.range.clone(), &inner, new_selection);
    }

    pub fn toggle_bold(&mut self) {
        self.toggle_inline(InlineWrap::Bold);
    }

    pub fn toggle_italic(&mut self) {
        self.toggle_inline(InlineWrap::Italic);
    }

    fn toggle_inline(&mut self, wrap: InlineWrap) {
        let selection = self.buffer.selection();
        if let Some(span) = self.enclosing_span(selection, wrap) {
            self.unwrap_span(&span);
            return;
        }
        let sel_range = selection.range();
        let marker = wrap.marker();
        let mlen = marker.len();

        if selection.is_collapsed() && mlen > 0 {
            let head = selection.head;
            let should_unwrap = match (self.text.get(..head), self.text.get(head..)) {
                (Some(before), Some(after)) => {
                    let pair =
                        head >= mlen && before.ends_with(marker) && after.starts_with(marker);
                    let italic_ambiguity = wrap == InlineWrap::Italic
                        && (before.ends_with("**") || after.starts_with("**"));
                    pair && !italic_ambiguity
                }
                _ => false,
            };
            if should_unwrap {
                let new_head = head - mlen;
                self.settle_ime();
                self.replace_with_selection(
                    head - mlen..head + mlen,
                    "",
                    Selection::collapsed(new_head),
                );
                return;
            }
        }

        let selected = self.text[sel_range.clone()].to_owned();
        let inserted = format!("{marker}{selected}{marker}");
        let new_selection = if selection.is_collapsed() {
            Selection::collapsed(sel_range.start + marker.len())
        } else {
            let start = sel_range.start + marker.len();
            Selection {
                anchor: start,
                head: start + selected.len(),
            }
        };
        self.settle_ime();
        self.replace_with_selection(sel_range, &inserted, new_selection);
    }

    pub fn insert_link(&mut self) {
        let selection = self.buffer.selection();
        if let Some(span) = self.enclosing_span(selection, InlineWrap::Link) {
            self.unwrap_span(&span);
            return;
        }
        let range = selection.range();
        let label = self.text[range.clone()].to_owned();
        let url = "https://";
        let inserted = format!("[{label}]({url})");
        let url_start = range.start + 1 + label.len() + 2;
        let url_end = url_start + url.len();
        self.settle_ime();
        self.replace_with_selection(
            range,
            &inserted,
            Selection {
                anchor: url_start,
                head: url_end,
            },
        );
    }

    fn heading_marker_for_line(
        &self,
        line_idx: usize,
        lr: &Range<ByteOffset>,
    ) -> Option<Range<ByteOffset>> {
        self.ast.blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Heading { marker_range, .. }
                if marker_range.start >= lr.start
                    && marker_range.start <= lr.end
                    && self.buffer.byte_to_line(marker_range.start) == line_idx =>
            {
                Some(marker_range.clone())
            }
            _ => None,
        })
    }

    pub fn set_heading(&mut self, level: u8) {
        let head = self.buffer.selection().head;
        let line_idx = self.buffer.byte_to_line(head);
        let lr = self.buffer.line_range(line_idx);
        let existing = self.heading_marker_for_line(line_idx, &lr);
        let replace_range = existing.clone().unwrap_or(lr.start..lr.start);
        let old_content_start = existing.as_ref().map_or(lr.start, |r| r.end);
        let marker = format!("{} ", "#".repeat(level.clamp(1, 6) as usize));
        let content_start_new = replace_range.start + marker.len();
        let delta = marker.len() as isize - replace_range.len() as isize;
        let selection = self.buffer.selection();
        let map = |offset: usize| -> usize {
            if offset < lr.start {
                offset
            } else if offset <= old_content_start {
                content_start_new
            } else if offset <= lr.end {
                content_start_new + (offset - old_content_start)
            } else {
                (offset as isize + delta).max(0) as usize
            }
        };
        let new_selection = Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        };
        self.settle_ime();
        self.replace_with_selection(replace_range, &marker, new_selection);
    }

    pub fn set_paragraph(&mut self) {
        let head = self.buffer.selection().head;
        let line_idx = self.buffer.byte_to_line(head);
        let lr = self.buffer.line_range(line_idx);
        let Some(marker) = self.heading_marker_for_line(line_idx, &lr) else {
            return;
        };
        let selection = self.buffer.selection();
        let old_content_start = marker.end;
        let content_start_new = marker.start;
        let delta = -(marker.len() as isize);
        let map = |offset: usize| -> usize {
            if offset < lr.start {
                offset
            } else if offset <= old_content_start {
                content_start_new
            } else if offset <= lr.end {
                content_start_new + (offset - old_content_start)
            } else {
                (offset as isize + delta).max(0) as usize
            }
        };
        let new_selection = Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        };
        self.settle_ime();
        self.replace_with_selection(marker, "", new_selection);
    }

    /// Toggle `[ ]` / `[x]` of the task-list block identified by `block_id`.
    pub fn toggle_task(&mut self, block_id: u64) -> bool {
        let Some(block) = self.ast.blocks.iter().find(|block| block.id == block_id) else {
            return false;
        };
        let BlockKind::ListItem {
            task: Some(checked),
            marker_range,
            ..
        } = &block.kind
        else {
            return false;
        };
        let Some(rel) = self.text[marker_range.clone()].find('[') else {
            return false;
        };
        let idx = marker_range.start + rel + 1;
        let current = self.text[idx..].chars().next().unwrap_or(' ');
        let replacement = if *checked {
            if current == ' ' {
                return false;
            }
            " "
        } else {
            if current != ' ' {
                return false;
            }
            "x"
        };
        let selection = self.buffer.selection();
        self.settle_ime();
        self.replace_with_selection(idx..idx + 1, replacement, selection);
        true
    }

    // ---- Scroll helpers --------------------------------------------------

    /// Index of the block containing (or immediately following) `offset`.
    pub fn block_index_for_byte(&self, offset: ByteOffset) -> usize {
        let len = self.ast.blocks.len();
        if len == 0 {
            return 0;
        }
        self.ast
            .blocks
            .iter()
            .position(|block| block.range.end >= offset)
            .unwrap_or(len - 1)
    }
}

fn prev_boundary(text: &str, offset: ByteOffset) -> ByteOffset {
    let mut idx = offset.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    if idx == 0 {
        return 0;
    }
    idx - text[..idx].chars().next_back().map_or(0, char::len_utf8)
}

fn next_boundary(text: &str, offset: ByteOffset) -> ByteOffset {
    let mut idx = offset.min(text.len());
    while idx < text.len() && !text.is_char_boundary(idx) {
        idx += 1;
    }
    if idx >= text.len() {
        return text.len();
    }
    idx + text[idx..].chars().next().map_or(0, char::len_utf8)
}

fn char_col_to_byte(text: &str, column: usize) -> ByteOffset {
    text.char_indices()
        .nth(column)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len())
}

// ---- GPUI view -------------------------------------------------------------

/// The GPUI editor canvas entity.
pub struct EditorView {
    pub(crate) state: EditorState,
    pub(crate) theme: ThemeTokens,
    pub(crate) focus_handle: FocusHandle,
    live_list: ListState,
    source_list: ListState,
    live_count: usize,
    source_count: usize,
    pub(crate) layout_cache: Rc<LayoutCache>,
    caret_visible: bool,
    selecting: bool,
    context_menu: ContextMenuController,
    _subscriptions: Vec<Subscription>,
}

struct HitTest {
    offset: ByteOffset,
    task_block: Option<usize>,
}

impl EditorView {
    pub fn new(text: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = text.into();
        let mut state = EditorState::new(&text);
        state.set_focused(false);
        let live_count = state.ast().blocks.len();
        let source_count = state.buffer().len_lines();
        let live_list = ListState::new(live_count, ListAlignment::Top, px(200.0));
        let source_list = ListState::new(source_count, ListAlignment::Top, px(200.0));
        let focus_handle = cx.focus_handle();
        let focus_sub = cx.on_focus(&focus_handle, window, |this, _window, cx| {
            this.state.set_focused(true);
            this.after_edit(cx);
        });
        let blur_sub = cx.on_blur(&focus_handle, window, |this, _window, cx| {
            this.state.set_focused(false);
            this.after_edit(cx);
        });
        // GPUI calls scroll handlers while holding a mutable borrow of the
        // `ListState`'s inner state, so calling `logical_scroll_top()` here
        // would re-enter the `RefCell` and panic. Consume the event's
        // `visible_range.start` instead and clamp it against the block slice.
        let weak_live = cx.entity().downgrade();
        live_list.set_scroll_handler(move |event, _window, cx| {
            let visible_start = event.visible_range.start;
            let _ = weak_live.update(cx, |this, cx| {
                if this.state.mode() != ViewMode::Live {
                    return;
                }
                let offset = live_viewport_offset(&this.state.ast().blocks, visible_start);
                this.state.set_viewport_byte_from_scroll(offset);
                if let Some(offset) = this.state.poll_viewport_event() {
                    cx.emit(EditorEvent::ViewportByteChanged(offset));
                }
            });
        });
        let weak_source = cx.entity().downgrade();
        source_list.set_scroll_handler(move |event, _window, cx| {
            let visible_start = event.visible_range.start;
            let _ = weak_source.update(cx, |this, cx| {
                if this.state.mode() != ViewMode::Source {
                    return;
                }
                let offset = source_viewport_offset(this.state.buffer(), visible_start);
                this.state.set_viewport_byte_from_scroll(offset);
                if let Some(offset) = this.state.poll_viewport_event() {
                    cx.emit(EditorEvent::ViewportByteChanged(offset));
                }
            });
        });
        Self {
            state,
            theme: ThemeTokens::for_mode(ThemeMode::Light),
            focus_handle,
            live_list,
            source_list,
            live_count,
            source_count,
            layout_cache: Rc::new(LayoutCache::new()),
            caret_visible: true,
            selecting: false,
            context_menu: ContextMenuController::default(),
            _subscriptions: vec![focus_sub, blur_sub],
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut EditorState {
        &mut self.state
    }

    /// Focus handle used to focus the canvas and activate `EDITOR_CONTEXT`
    /// keybindings from host views (`typort-app`).
    pub fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn theme(&self) -> &ThemeTokens {
        &self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeTokens, cx: &mut Context<Self>) {
        self.theme = theme;
        self.layout_cache.clear();
        cx.notify();
    }

    // ---- Immersion modes / navigation / search (public contract) ----------

    pub fn focus_mode(&self) -> bool {
        self.state.focus_mode()
    }

    pub fn set_focus_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.state.set_focus_mode(enabled);
        self.layout_cache.clear();
        cx.notify();
    }

    pub fn toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        let enabled = self.state.toggle_focus_mode();
        self.set_focus_mode(enabled, cx);
    }

    pub fn typewriter_mode(&self) -> bool {
        self.state.typewriter_mode()
    }

    pub fn set_typewriter_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        // Arms/clears the deferred centre request; the scroll itself happens
        // in `resolve_typewriter_center` once the caret row is laid out.
        self.state.set_typewriter_mode(enabled);
        cx.notify();
    }

    pub fn toggle_typewriter_mode(&mut self, cx: &mut Context<Self>) {
        let enabled = self.state.toggle_typewriter_mode();
        self.set_typewriter_mode(enabled, cx);
    }

    /// Scroll the active view (Live block or Source line) to `offset`.
    /// `select == true` also moves the caret to `offset`. Shared by outline
    /// jumps and workspace-search results.
    pub fn scroll_to_byte(&mut self, offset: ByteOffset, select: bool, cx: &mut Context<Self>) {
        self.state.scroll_to_byte(offset, select);
        self.apply_pending_scroll();
        if let Some(offset) = self.state.poll_viewport_event() {
            cx.emit(EditorEvent::ViewportByteChanged(offset));
        }
        if select {
            cx.emit(EditorEvent::Changed);
        }
        cx.notify();
    }

    /// Install search highlight ranges (regular + active match emphasis).
    pub fn set_search_highlights(
        &mut self,
        matches: Vec<SearchMatch>,
        active_index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.state.set_search_highlights(matches, active_index);
        self.layout_cache.clear();
        cx.notify();
    }

    fn apply_pending_scroll(&mut self) {
        let Some(offset) = self.state.take_pending_scroll() else {
            return;
        };
        let mut scrolled = false;
        match self.state.mode() {
            ViewMode::Live => {
                if self.live_count > 0 {
                    let item_ix = self
                        .state
                        .scroll_target_item(offset)
                        .min(self.live_count - 1);
                    self.live_list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item: px(0.0),
                    });
                    scrolled = true;
                }
            }
            ViewMode::Source => {
                if self.source_count > 0 {
                    let item_ix = self
                        .state
                        .scroll_target_item(offset)
                        .min(self.source_count - 1);
                    self.source_list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item: px(0.0),
                    });
                    scrolled = true;
                }
            }
        }
        if scrolled {
            // Row geometry recorded for the previous scroll offset is stale
            // until the list lays out again; drop it so nothing (hit-testing,
            // typewriter centring) measures against old coordinates.
            self.layout_cache.clear();
        }
    }

    /// Resolve a pending typewriter-centre request.
    ///
    /// Runs from [`EditorInputElement::prepaint`] after the visible rows have
    /// been laid out and recorded in `layout_cache`, so newly inserted
    /// blocks/lines (Enter, cross-screen jumps, mode switches) are measured
    /// with fresh geometry. If the caret row is not on screen yet, the list is
    /// scrolled to it and the request stays pending for the next frame.
    pub(crate) fn resolve_typewriter_center(&mut self, cx: &mut Context<Self>) {
        if !self.state.typewriter_center_pending() {
            return;
        }
        let (kind, list, item_ix, item_count) = match self.state.mode() {
            ViewMode::Live => {
                let Some(block_index) = self.state.active_block_index() else {
                    self.state.cancel_typewriter_center();
                    return;
                };
                (
                    RowKind::LiveBlock(block_index),
                    self.live_list.clone(),
                    block_index,
                    self.live_count,
                )
            }
            ViewMode::Source => {
                let line = self
                    .state
                    .buffer()
                    .byte_to_line(self.state.selection().head);
                (
                    RowKind::SourceLine(line),
                    self.source_list.clone(),
                    line,
                    self.source_count,
                )
            }
        };
        if item_count == 0 {
            self.state.cancel_typewriter_center();
            return;
        }
        let viewport = list.viewport_bounds();
        if viewport.size.height <= px(0.0) {
            // Not laid out yet: keep the request pending for a later frame.
            return;
        }
        let row_bounds = self
            .layout_cache
            .with_rows(|rows| rows.get(&kind).map(|row| row.bounds));
        let Some(row_bounds) = row_bounds else {
            // The caret row has not been laid out this frame (new block/line,
            // cross-screen jump, or mode switch). Bring it into view so the
            // next prepaint records fresh geometry, and stay pending.
            list.scroll_to(ListOffset {
                item_ix: item_ix.min(item_count - 1),
                offset_in_item: px(0.0),
            });
            cx.notify();
            return;
        };
        if !self.state.resolve_typewriter_center(true) {
            return;
        }
        let current_scroll = -list.scroll_px_offset_for_scrollbar().y;
        let block_top_in_doc = row_bounds.top() - viewport.top() + current_scroll;
        let max_scroll = list.max_offset_for_scrollbar().y;
        let content_height = max_scroll + viewport.size.height;
        let target = typewriter_scroll_target(
            block_top_in_doc.as_f32(),
            row_bounds.size.height.as_f32(),
            viewport.size.height.as_f32(),
            content_height.as_f32(),
        );
        let delta = target - current_scroll.as_f32();
        if delta.abs() > 0.5 {
            list.scroll_by(px(delta));
            cx.notify();
        }
    }

    pub(crate) fn after_edit(&mut self, cx: &mut Context<Self>) {
        self.sync_lists();
        if let Some(offset) = self.state.poll_viewport_event() {
            cx.emit(EditorEvent::ViewportByteChanged(offset));
        }
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn sync_lists(&mut self) {
        let block_count = self.state.ast().blocks.len();
        if block_count != self.live_count {
            let previous = self.live_list.logical_scroll_top();
            self.live_list.reset(block_count);
            self.live_count = block_count;
            if block_count > 0 {
                self.live_list.scroll_to(ListOffset {
                    item_ix: previous.item_ix.min(block_count - 1),
                    offset_in_item: previous.offset_in_item,
                });
            }
        }
        let line_count = self.state.buffer().len_lines();
        if line_count != self.source_count {
            let previous = self.source_list.logical_scroll_top();
            self.source_list.reset(line_count);
            self.source_count = line_count;
            if line_count > 0 {
                self.source_list.scroll_to(ListOffset {
                    item_ix: previous.item_ix.min(line_count - 1),
                    offset_in_item: previous.offset_in_item,
                });
            }
        }
    }

    // ---- Row providers used by RowElement --------------------------------

    pub(crate) fn row_visual(&self, kind: RowKind) -> Option<RowVisual> {
        match kind {
            RowKind::LiveBlock(index) => {
                let projected = self.state.projected().get(index)?;
                let block = self.state.ast().blocks.get(index)?;
                let mut visual =
                    crate::block_render::build_block_row_visual(projected, block, &self.theme);
                apply_focus_dim(&mut visual, self.state.block_opacity(index, &self.theme));
                Some(visual)
            }
            RowKind::SourceLine(line) => {
                if line >= self.state.buffer().len_lines() {
                    return None;
                }
                Some(build_source_row_visual(&self.state, line, &self.theme))
            }
        }
    }

    pub(crate) fn fallback_offset(&self, kind: RowKind) -> ByteOffset {
        match kind {
            RowKind::LiveBlock(index) => self
                .state
                .ast()
                .blocks
                .get(index)
                .map_or(0, |block| block.range.start),
            RowKind::SourceLine(line) => self.state.buffer().line_range(line).start,
        }
    }

    pub(crate) fn row_decorations(&self, kind: RowKind) -> RowDecorations {
        let selection = self.state.selection();
        let sel_range = selection.range();
        let focused = self.state.focused();
        match kind {
            RowKind::LiveBlock(index) => {
                let Some(projected) = self.state.projected().get(index) else {
                    return RowDecorations::default();
                };
                let Some(block) = self.state.ast().blocks.get(index) else {
                    return RowDecorations::default();
                };
                let display_selection = if !selection.is_collapsed() {
                    let start = projected.offset_map.buffer_to_display(sel_range.start);
                    let end = projected.offset_map.buffer_to_display(sel_range.end);
                    (end > start).then_some(start..end)
                } else {
                    None
                };
                let caret = if focused
                    && self.caret_visible
                    && selection.head >= block.range.start
                    && selection.head <= block.range.end
                {
                    Some(projected.offset_map.buffer_to_display(selection.head))
                } else {
                    None
                };
                let marked = self.state.ime.marked_range.as_ref().and_then(|marked| {
                    if marked.end < block.range.start || marked.start > block.range.end {
                        return None;
                    }
                    let start = projected
                        .offset_map
                        .buffer_to_display(marked.start.max(block.range.start));
                    let end = projected
                        .offset_map
                        .buffer_to_display(marked.end.min(block.range.end))
                        .max(start);
                    Some(start..end)
                });
                let search = crate::block_render::search_highlights_for_block(
                    projected,
                    self.state.search_matches(),
                    self.state.active_search_index(),
                );
                RowDecorations {
                    selection: display_selection,
                    caret,
                    marked,
                    search_matches: search.matches,
                    search_active: search.active,
                }
            }
            RowKind::SourceLine(line) => {
                let lr = self.state.buffer().line_range(line);
                let line_len = lr.end - lr.start;
                let display_selection = if !selection.is_collapsed()
                    && sel_range.end >= lr.start
                    && sel_range.start <= lr.end
                {
                    let start = sel_range.start.saturating_sub(lr.start).min(line_len);
                    let end = sel_range.end.saturating_sub(lr.start).min(line_len);
                    (end > start).then_some(start..end)
                } else {
                    None
                };
                let caret = if focused
                    && self.caret_visible
                    && selection.head >= lr.start
                    && selection.head <= lr.end
                {
                    Some((selection.head - lr.start).min(line_len))
                } else {
                    None
                };
                let marked = self.state.ime.marked_range.as_ref().and_then(|marked| {
                    if marked.end < lr.start || marked.start > lr.end {
                        return None;
                    }
                    let start = marked.start.saturating_sub(lr.start).min(line_len);
                    let end = marked.end.saturating_sub(lr.start).min(line_len);
                    Some(start..end.max(start))
                });
                let search = search_highlights_for_source_line(
                    &lr,
                    self.state.search_matches(),
                    self.state.active_search_index(),
                );
                RowDecorations {
                    selection: display_selection,
                    caret,
                    marked,
                    search_matches: search.matches,
                    search_active: search.active,
                }
            }
        }
    }

    // ---- Hit testing / input geometry ------------------------------------

    fn hit_test_point(&self, point: Point<Pixels>) -> Option<HitTest> {
        self.layout_cache.with_rows(|rows| {
            let py = point.y.as_f32();
            let mut best: Option<(&RowGeometry, f32, u64)> = None;
            for row in rows.values() {
                let top = row.bounds.origin.y.as_f32();
                let bottom = top + row.bounds.size.height.as_f32();
                let distance = if py < top {
                    top - py
                } else if py > bottom {
                    py - bottom
                } else {
                    0.0
                };
                let better = match best {
                    None => true,
                    Some((_, best_distance, best_stamp)) => {
                        distance < best_distance
                            || (distance == best_distance && row.stamp > best_stamp)
                    }
                };
                if better {
                    best = Some((row, distance, row.stamp));
                }
            }
            let row = best?.0;

            let offset = if row.lines.is_empty() {
                row.fallback_offset
            } else {
                let px_x = point.x.as_f32();
                let mut chosen = &row.lines[0];
                let mut chosen_distance = f32::MAX;
                for line in &row.lines {
                    let top = line.origin.y.as_f32();
                    let bottom = top + line.line_height.as_f32();
                    let distance = if py < top {
                        top - py
                    } else if py > bottom {
                        py - bottom
                    } else {
                        0.0
                    };
                    if distance < chosen_distance {
                        chosen_distance = distance;
                        chosen = line;
                    }
                }
                let local_x = (px_x - chosen.origin.x.as_f32()).max(0.0);
                let index = chosen
                    .shaped
                    .closest_index_for_x(px(local_x))
                    .min(chosen.display_range.len());
                let display_offset = chosen.display_range.start + index;
                match row.kind {
                    RowKind::LiveBlock(block_index) => self
                        .state
                        .projected()
                        .get(block_index)
                        .map_or(0, |projected| {
                            projected.offset_map.display_to_buffer(display_offset)
                        }),
                    RowKind::SourceLine(line_index) => {
                        self.state.buffer().line_range(line_index).start + display_offset
                    }
                }
            };

            let task_block = match row.kind {
                RowKind::LiveBlock(block_index) => row
                    .task_toggle
                    .and_then(|rect| rect.contains(&point).then_some(block_index)),
                RowKind::SourceLine(_) => None,
            };
            Some(HitTest { offset, task_block })
        })
    }

    pub(crate) fn buffer_offset_for_point(&self, point: Point<Pixels>) -> Option<ByteOffset> {
        self.hit_test_point(point).map(|hit| hit.offset)
    }

    pub(crate) fn caret_bounds_for_offset(&self, offset: ByteOffset) -> Option<Bounds<Pixels>> {
        let mode = self.state.mode();
        self.layout_cache.with_rows(|rows| {
            let mut best: Option<(u64, Bounds<Pixels>)> = None;
            for row in rows.values() {
                let is_live = matches!(row.kind, RowKind::LiveBlock(_));
                if (mode == ViewMode::Live) != is_live {
                    continue;
                }
                let Some(bounds) = self.caret_bounds_in_row(row, offset) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(stamp, _)| row.stamp > *stamp) {
                    best = Some((row.stamp, bounds));
                }
            }
            best.map(|(_, bounds)| bounds)
        })
    }

    fn caret_bounds_in_row(&self, row: &RowGeometry, offset: ByteOffset) -> Option<Bounds<Pixels>> {
        match row.kind {
            RowKind::LiveBlock(index) => {
                let projected = self.state.projected().get(index)?;
                if offset < projected.block_range.start || offset > projected.block_range.end {
                    return None;
                }
                let display = projected.offset_map.buffer_to_display(offset);
                if let Some(line) = line_for_display(row, display) {
                    let local = display
                        .saturating_sub(line.display_range.start)
                        .min(line.display_range.len());
                    let x = line.origin.x + line.shaped.x_for_index(local);
                    return Some(Bounds::new(
                        point(x, line.origin.y),
                        size(px(1.0), line.line_height),
                    ));
                }
                Some(Bounds::new(
                    row.bounds.origin,
                    size(px(1.0), px(self.theme.typography.font_size_body)),
                ))
            }
            RowKind::SourceLine(line_index) => {
                let lr = self.state.buffer().line_range(line_index);
                if offset < lr.start || offset > lr.end {
                    return None;
                }
                let line = row.lines.first()?;
                let local = (offset - lr.start).min(line.display_range.len());
                let x = line.origin.x + line.shaped.x_for_index(local);
                Some(Bounds::new(
                    point(x, line.origin.y),
                    size(px(1.0), line.line_height),
                ))
            }
        }
    }

    // ---- Action handlers -------------------------------------------------

    /// Toggle Live Preview / Source mode from a host view (or an action
    /// handler) without dispatching an action through the focused window.
    ///
    /// `ToggleSourceMode` is bound on both the workspace root and the editor
    /// canvas; calling `focus.dispatch_action(&ToggleSourceMode, ...)` from
    /// the workspace listener re-entered the workspace entity while it was
    /// borrowed and panicked. Hosts call this method through `Entity::update`
    /// and focus the canvas afterwards.
    pub fn toggle_source_mode_view(&mut self, cx: &mut Context<Self>) {
        let from = self.state.mode();
        let (byte_offset, offset_in_item) = match from {
            ViewMode::Live => {
                let top = self.live_list.logical_scroll_top();
                let byte = live_viewport_offset(&self.state.ast().blocks, top.item_ix);
                (byte, top.offset_in_item)
            }
            ViewMode::Source => {
                let top = self.source_list.logical_scroll_top();
                let byte = source_viewport_offset(self.state.buffer(), top.item_ix);
                (byte, top.offset_in_item)
            }
        };
        self.state.set_scroll_anchor(ScrollAnchor {
            byte_offset,
            offset_in_item: offset_in_item.as_f32(),
        });
        let to = self.state.toggle_source_mode();
        match to {
            ViewMode::Live => {
                if self.live_count > 0 {
                    let item_ix = self
                        .state
                        .block_index_for_byte(byte_offset)
                        .min(self.live_count - 1);
                    self.live_list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item,
                    });
                }
            }
            ViewMode::Source => {
                if self.source_count > 0 {
                    let item_ix = self
                        .state
                        .buffer()
                        .byte_to_line(byte_offset)
                        .min(self.source_count - 1);
                    self.source_list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item,
                    });
                }
            }
        }
        self.layout_cache.clear();
        if let Some(offset) = self.state.poll_viewport_event() {
            cx.emit(EditorEvent::ViewportByteChanged(offset));
        }
        cx.emit(EditorEvent::ModeChanged(to));
        cx.notify();
    }

    fn toggle_source_mode(
        &mut self,
        _: &ToggleSourceMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_source_mode_view(cx);
    }

    fn on_toggle_focus_mode(
        &mut self,
        _: &ToggleFocusMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_focus_mode(cx);
    }

    fn on_toggle_typewriter_mode(
        &mut self,
        _: &ToggleTypewriterMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_typewriter_mode(cx);
    }

    fn on_indent_line(&mut self, _: &IndentLine, _window: &mut Window, cx: &mut Context<Self>) {
        if self.state.indent_line() {
            self.after_edit(cx);
        }
    }

    fn on_outdent_line(&mut self, _: &OutdentLine, _window: &mut Window, cx: &mut Context<Self>) {
        if self.state.outdent_line() {
            self.after_edit(cx);
        }
    }

    // ---- Canvas context menu ---------------------------------------------

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.state.set_focused(true);
        self.context_menu.open_at(event.position);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.is_open() && event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close_context_menu(window, cx);
        }
    }

    pub(crate) fn close_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.close() {
            // Always hand focus back to the canvas handle on dismissal.
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn selected_text(&self) -> Option<String> {
        let selection = self.state.selection();
        if selection.is_collapsed() {
            return None;
        }
        Some(self.state.text()[selection.range()].to_owned())
    }

    pub(crate) fn activate_context_menu_action(
        &mut self,
        action: ContextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu.close();
        match action {
            ContextMenuAction::Bold => {
                self.state.toggle_bold();
                self.after_edit(cx);
            }
            ContextMenuAction::Italic => {
                self.state.toggle_italic();
                self.after_edit(cx);
            }
            ContextMenuAction::Link => {
                self.state.insert_link();
                self.after_edit(cx);
            }
            ContextMenuAction::Heading(level) => {
                self.state.set_heading(level);
                self.after_edit(cx);
            }
            ContextMenuAction::Paragraph => {
                self.state.set_paragraph();
                self.after_edit(cx);
            }
            ContextMenuAction::Cut => {
                if let Some(text) = self.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.insert_text("");
                    self.after_edit(cx);
                }
            }
            ContextMenuAction::Copy => {
                if let Some(text) = self.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            ContextMenuAction::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.state.insert_text(&text);
                    self.after_edit(cx);
                }
            }
            ContextMenuAction::ToggleSourceMode => {
                self.toggle_source_mode_view(cx);
            }
            ContextMenuAction::ToggleFocusMode => {
                self.toggle_focus_mode(cx);
            }
            ContextMenuAction::ToggleTypewriterMode => {
                self.toggle_typewriter_mode(cx);
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.undo();
        self.after_edit(cx);
    }

    fn redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.redo();
        self.after_edit(cx);
    }

    fn toggle_bold(&mut self, _: &ToggleBold, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.toggle_bold();
        self.after_edit(cx);
    }

    fn toggle_italic(&mut self, _: &ToggleItalic, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.toggle_italic();
        self.after_edit(cx);
    }

    fn insert_link(&mut self, _: &InsertLink, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.insert_link();
        self.after_edit(cx);
    }

    fn set_heading(&mut self, action: &SetHeading, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_heading(action.level);
        self.after_edit(cx);
    }

    fn set_paragraph(&mut self, _: &SetParagraph, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_paragraph();
        self.after_edit(cx);
    }

    fn move_left(&mut self, _: &MoveLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_left(false);
        self.after_edit(cx);
    }

    fn move_right(&mut self, _: &MoveRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_right(false);
        self.after_edit(cx);
    }

    fn move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_up(false);
        self.after_edit(cx);
    }

    fn move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_down(false);
        self.after_edit(cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_left(true);
        self.after_edit(cx);
    }

    fn select_right(&mut self, _: &SelectRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_right(true);
        self.after_edit(cx);
    }

    fn select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_up(true);
        self.after_edit(cx);
    }

    fn select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_down(true);
        self.after_edit(cx);
    }

    fn home(&mut self, _: &Home, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_home(false);
        self.after_edit(cx);
    }

    fn end(&mut self, _: &End, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_end(false);
        self.after_edit(cx);
    }

    fn select_home(&mut self, _: &SelectHome, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_home(true);
        self.after_edit(cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.move_end(true);
        self.after_edit(cx);
    }

    fn backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.backspace();
        self.after_edit(cx);
    }

    fn delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.delete_forward();
        self.after_edit(cx);
    }

    fn enter(&mut self, _: &Enter, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.insert_newline();
        self.after_edit(cx);
    }

    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.select_all();
        self.after_edit(cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some(hit) = self.hit_test_point(event.position) else {
            return;
        };
        if let Some(block_index) = hit.task_block {
            if let Some(block_id) = self.state.ast().blocks.get(block_index).map(|b| b.id)
                && self.state.toggle_task(block_id)
            {
                self.after_edit(cx);
            }
            return;
        }
        let anchor = if event.modifiers.shift {
            self.state.selection().anchor
        } else {
            hit.offset
        };
        self.state.set_selection(Selection {
            anchor,
            head: hit.offset,
        });
        self.selecting = true;
        self.state.set_focused(true);
        self.after_edit(cx);
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            if event.pressed_button.is_none() {
                self.selecting = false;
            }
            return;
        }
        if let Some(hit) = self.hit_test_point(event.position) {
            let anchor = self.state.selection().anchor;
            let next = Selection {
                anchor,
                head: hit.offset,
            };
            if self.state.selection() != next {
                self.state.set_selection(next);
                self.after_edit(cx);
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<EditorEvent> for EditorView {}

fn line_for_display(
    row: &RowGeometry,
    display: usize,
) -> Option<&crate::block_render::LineGeometry> {
    row.lines
        .iter()
        .find(|line| display >= line.display_range.start && display <= line.display_range.end)
        .or_else(|| {
            // Clamp to the nearest line for offsets at row boundaries.
            row.lines.iter().min_by_key(|line| {
                if display < line.display_range.start {
                    line.display_range.start - display
                } else {
                    display.saturating_sub(line.display_range.end)
                }
            })
        })
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.layout_cache.clear();
        let view_entity = cx.entity();

        let content: AnyElement = match self.state.mode() {
            ViewMode::Live => {
                let list_state = self.live_list.clone();
                let view = view_entity.clone();
                let cache = self.layout_cache.clone();
                let theme = self.theme.clone();
                div()
                    .size_full()
                    .px(px(theme.spacing.editor_padding_x))
                    .py(px(theme.spacing.editor_padding_y))
                    .child(
                        list(list_state, move |index, _window, _cx| {
                            RowElement {
                                view: view.clone(),
                                kind: RowKind::LiveBlock(index),
                                cache: cache.clone(),
                            }
                            .into_any()
                        })
                        .size_full(),
                    )
                    .into_any()
            }
            ViewMode::Source => {
                let list_state = self.source_list.clone();
                let view = view_entity.clone();
                let cache = self.layout_cache.clone();
                let theme = self.theme.clone();
                let total_lines = self.source_count.max(1);
                let digits = total_lines.to_string().len().max(1);
                let gutter_width =
                    theme.typography.font_size_code * 0.62 * digits as f32 + theme.spacing.sm;
                let line_height_px =
                    theme.typography.font_size_code * theme.typography.line_height_code;
                div()
                    .size_full()
                    .px(px(theme.spacing.editor_padding_x))
                    .py(px(theme.spacing.editor_padding_y))
                    .child(
                        list(list_state, move |index, _window, _cx| {
                            let gutter = div()
                                .flex_shrink_0()
                                .w(px(gutter_width))
                                .pr(px(theme.spacing.sm))
                                .flex()
                                .justify_end()
                                .text_color(to_hsla(theme.text_tertiary))
                                .font_family(theme.typography.mono_font)
                                .text_size(px(theme.typography.font_size_code))
                                .line_height(px(line_height_px))
                                .child(format!("{}", index + 1));
                            div()
                                .flex()
                                .flex_row()
                                .w_full()
                                .child(gutter)
                                .child(
                                    RowElement {
                                        view: view.clone(),
                                        kind: RowKind::SourceLine(index),
                                        cache: cache.clone(),
                                    }
                                    .into_any(),
                                )
                                .into_any()
                        })
                        .size_full(),
                    )
                    .into_any()
            }
        };

        let menu_overlay: Option<AnyElement> = self.context_menu.state().map(|menu| {
            let checked = ContextMenuChecked {
                mode: self.state.mode(),
                focus_mode: self.state.focus_mode(),
                typewriter_mode: self.state.typewriter_mode(),
            };
            deferred(
                anchored()
                    .position(menu.position())
                    .snap_to_window_with_margin(Edges::all(px(self.theme.spacing.sm)))
                    .child(render_context_menu(
                        &self.theme,
                        checked,
                        view_entity.clone(),
                    )),
            )
            .with_priority(1)
            .into_any_element()
        });

        div()
            .key_context(EDITOR_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(to_rgba(self.theme.bg))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::toggle_source_mode))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::toggle_bold))
            .on_action(cx.listener(Self::toggle_italic))
            .on_action(cx.listener(Self::insert_link))
            .on_action(cx.listener(Self::set_heading))
            .on_action(cx.listener(Self::set_paragraph))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::on_toggle_focus_mode))
            .on_action(cx.listener(Self::on_toggle_typewriter_mode))
            .on_action(cx.listener(Self::on_indent_line))
            .on_action(cx.listener(Self::on_outdent_line))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(EditorInputElement {
                view: view_entity,
                child: content,
            })
            .children(menu_overlay)
    }
}

/// Thin wrapper that installs the `ElementInputHandler` for the whole canvas
/// while delegating layout/prepaint/paint to the active list.
struct EditorInputElement {
    view: Entity<EditorView>,
    child: AnyElement,
}

impl Element for EditorInputElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.child.request_layout(window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
        // Visible rows have now recorded fresh geometry in `layout_cache`;
        // resolve any pending typewriter-centre request against it.
        let view = self.view.clone();
        view.update(cx, |view, cx| view.resolve_typewriter_center(cx));
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let focus_handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_scroll_offset_clamps_empty_and_out_of_range_starts() {
        assert_eq!(live_viewport_offset(&[], 0), 0);
        assert_eq!(live_viewport_offset(&[], 99), 0);

        let ast = parse_document("# 标题\n\n中文段落\n\n```rust\nlet x = 1;\n```\n", 1);
        let blocks = &ast.blocks;
        assert!(blocks.len() > 1);
        let last_byte = blocks.last().map_or(0, |block| block.range.start);
        assert_eq!(live_viewport_offset(blocks, 0), blocks[0].range.start);
        assert_eq!(live_viewport_offset(blocks, blocks.len() - 1), last_byte);
        assert_eq!(live_viewport_offset(blocks, blocks.len()), last_byte);
        assert_eq!(live_viewport_offset(blocks, usize::MAX), last_byte);
    }

    #[test]
    fn source_scroll_offset_clamps_out_of_range_starts() {
        let buffer = TextBuffer::from_str("第一行\n\nabc\n");
        assert_eq!(source_viewport_offset(&buffer, 0), 0);
        let last_line = buffer.len_lines() - 1;
        let last_start = buffer.line_range(last_line).start;
        assert_eq!(source_viewport_offset(&buffer, last_line), last_start);
        assert_eq!(
            source_viewport_offset(&buffer, buffer.len_lines()),
            last_start
        );
        assert_eq!(source_viewport_offset(&buffer, usize::MAX), last_start);

        let empty = TextBuffer::from_str("");
        assert_eq!(source_viewport_offset(&empty, 0), 0);
        assert_eq!(source_viewport_offset(&empty, 42), 0);
    }
}
