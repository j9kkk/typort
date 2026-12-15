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
    AnyElement, App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId, LayoutId,
    ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, Subscription, Window, div, list, point, px, size,
};
use typort_core::{
    BlockKind, ByteOffset, DocumentAst, EditOp, InlineKind, InlineSpan, ProjectedBlock, Selection,
    TextBuffer, parse_document, project_document,
};
use typort_theme::{ThemeMode, ThemeTokens};

use crate::actions::{
    Backspace, Delete, EDITOR_CONTEXT, End, Enter, Home, InsertLink, MoveDown, MoveLeft, MoveRight,
    MoveUp, Redo, SelectAll, SelectDown, SelectEnd, SelectHome, SelectLeft, SelectRight, SelectUp,
    SetHeading, SetParagraph, ToggleBold, ToggleItalic, ToggleSourceMode, Undo,
};
use crate::block_render::{
    LayoutCache, RowDecorations, RowElement, RowGeometry, RowKind, RowVisual, to_hsla, to_rgba,
};
use crate::input::{ImeComposition, ImeState};
use crate::source_render::build_source_row_visual;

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

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
    }

    pub fn toggle_source_mode(&mut self) -> ViewMode {
        self.mode = match self.mode {
            ViewMode::Live => ViewMode::Source,
            ViewMode::Source => ViewMode::Live,
        };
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

    pub fn insert_text(&mut self, text: &str) {
        self.settle_ime();
        let range = self.selection().range();
        let caret = range.start + text.len();
        self.replace_with_selection(range, text, Selection::collapsed(caret));
    }

    pub fn insert_newline(&mut self) {
        self.insert_text("\n");
    }

    pub fn backspace(&mut self) {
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

    pub(crate) fn after_edit(&mut self, cx: &mut Context<Self>) {
        self.sync_lists();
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
                Some(crate::block_render::build_block_row_visual(
                    projected,
                    block,
                    &self.theme,
                ))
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
                RowDecorations {
                    selection: display_selection,
                    caret,
                    marked,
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
                RowDecorations {
                    selection: display_selection,
                    caret,
                    marked,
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

    fn toggle_source_mode(
        &mut self,
        _: &ToggleSourceMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.state.mode();
        let (byte_offset, offset_in_item) = match from {
            ViewMode::Live => {
                let top = self.live_list.logical_scroll_top();
                let byte = self
                    .state
                    .ast()
                    .blocks
                    .get(top.item_ix)
                    .map_or(0, |block| block.range.start);
                (byte, top.offset_in_item)
            }
            ViewMode::Source => {
                let top = self.source_list.logical_scroll_top();
                let byte = self.state.buffer().line_range(top.item_ix).start;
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
        cx.emit(EditorEvent::ModeChanged(to));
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(EditorInputElement {
                view: view_entity,
                child: content,
            })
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
