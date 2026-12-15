//! GPUI `EntityInputHandler` for [`EditorView`] plus testable IME/edit logic.
//!
//! GPUI and native text services address text with UTF-16 code units, while
//! [`typort_core::TextBuffer`] stores UTF-8 byte offsets. All conversions here
//! go through `TextBuffer::byte_to_utf16` / `utf16_to_byte` (snapping to UTF-8
//! character boundaries), so CJK input, emoji surrogate pairs, IME pre-edit
//! text and marked ranges never split a character.

use std::ops::Range;

use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, px,
    size,
};
use typort_core::{ByteOffset, EditOp, Selection, TextBuffer};

use crate::view::{EditorState, EditorView};

/// IME composition bookkeeping. Ranges are UTF-8 byte offsets into the
/// document buffer / UTF-16 units into the marked string.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImeState {
    /// Byte range of the pre-edit text currently inserted into the buffer.
    pub marked_range: Option<Range<ByteOffset>>,
    /// Selection reported by the IME inside the marked text (UTF-16).
    pub marked_selection_utf16: Option<Range<usize>>,
}

/// Pre-composition snapshot captured when an IME composition starts, so the
/// whole sequence of pre-edit updates commits or cancels as one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImeComposition {
    /// Buffer range replaced by the pre-edit text in the original document.
    pub origin_range: Range<ByteOffset>,
    /// Original text removed from `origin_range` (restored by undo/cancel).
    pub removed: String,
    /// Selection before the composition started (restored by undo/cancel).
    pub selection_before: Selection,
}

impl ImeState {
    pub fn clear(&mut self) {
        self.marked_range = None;
        self.marked_selection_utf16 = None;
    }

    pub fn is_marked(&self) -> bool {
        self.marked_range.is_some()
    }
}

/// Convert a UTF-16 range into a clamped UTF-8 byte range.
pub fn utf16_range_to_bytes(buffer: &TextBuffer, range: Range<usize>) -> Range<ByteOffset> {
    let start = buffer.utf16_to_byte(range.start);
    let end = buffer.utf16_to_byte(range.end).max(start);
    start..end
}

/// Convert a UTF-8 byte range into a UTF-16 range.
pub fn bytes_range_to_utf16(buffer: &TextBuffer, range: Range<ByteOffset>) -> Range<usize> {
    let start = buffer.byte_to_utf16(range.start);
    let end = buffer.byte_to_utf16(range.end).max(start);
    start..end
}

/// Convert a UTF-16 code-unit offset inside `text` to a UTF-8 byte offset.
pub fn utf16_to_byte_in_str(text: &str, utf16: usize) -> usize {
    let mut units = 0usize;
    for (byte, ch) in text.char_indices() {
        if units >= utf16 {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

/// Text for a UTF-16 range plus the clamped range actually returned.
pub fn text_for_utf16_range(state: &EditorState, range: Range<usize>) -> (String, Range<usize>) {
    let bytes = utf16_range_to_bytes(state.buffer(), range);
    let clamped_utf16 = bytes_range_to_utf16(state.buffer(), bytes.clone());
    let slice = &state.text()[bytes];
    (slice.to_string(), clamped_utf16)
}

/// Current selection in GPUI's UTF-16 representation.
pub fn selected_text_utf16(state: &EditorState) -> UTF16Selection {
    let selection = state.selection();
    let buffer = state.buffer();
    UTF16Selection {
        range: bytes_range_to_utf16(buffer, selection.range()),
        reversed: selection.anchor > selection.head,
    }
}

/// Marked pre-edit range in UTF-16 units, if an IME composition is active.
pub fn marked_text_utf16(state: &EditorState) -> Option<Range<usize>> {
    state
        .ime()
        .marked_range
        .as_ref()
        .map(|range| bytes_range_to_utf16(state.buffer(), range.clone()))
}

/// Replace text (typing, paste or IME commit) addressed by an optional UTF-16
/// range. `None` targets the active marked text, or the selection when no
/// composition is active.
pub fn replace_text(state: &mut EditorState, range_utf16: Option<Range<usize>>, text: &str) {
    let target = resolve_target_range(state, range_utf16);

    if let Some(comp) = state.ime_composition.take() {
        if target.start == comp.origin_range.start {
            let selection_after = Selection::collapsed(target.start + text.len());
            if text.is_empty() {
                state.restore_ime_origin(comp);
                return;
            }
            let before = EditOp::replace(
                comp.origin_range.start..comp.origin_range.start + text.len(),
                comp.removed.clone(),
            );
            let after = EditOp::replace(comp.origin_range.clone(), text);
            state.ime.clear();
            state.replace_with_selection_untracked(target, text, selection_after);
            state.record_composition(before, after, comp.selection_before, selection_after);
            return;
        }
        // Composition ended on another range: keep its text as its own undo
        // step, then apply this replacement normally.
        state.record_ime_composition(comp);
    }

    let caret = target.start + text.len();
    state.ime.clear();
    state.replace_with_selection(target, text, Selection::collapsed(caret));
}

/// Entry point for user typing (`EntityInputHandler::replace_text_in_range`).
///
/// Single ASCII characters typed while no IME composition is marked go
/// through `typort_core::auto_pair_char` for paired-symbol completion; during
/// IME pre-edit (`ime().is_marked()`) or when replacing an explicit range the
/// plain [`replace_text`] path is taken so composition never mistriggers.
pub fn replace_text_input(state: &mut EditorState, range_utf16: Option<Range<usize>>, text: &str) {
    if range_utf16.is_none() && !state.ime().is_marked() {
        let mut chars = text.chars();
        if let (Some(ch), None) = (chars.next(), chars.next())
            && state.insert_typed_char_or_pair(ch)
        {
            return;
        }
    }
    replace_text(state, range_utf16, text);
}

/// Paste entry point: replace the selection (or active marked text) with the
/// clipboard payload verbatim. Never goes through `auto_pair_char`, so pasting
/// `(`, `"` or `*` inserts exactly those characters just like the context-menu
/// Paste action.
pub fn paste_text(state: &mut EditorState, text: &str) {
    replace_text(state, None, text);
}

/// Replace and mark text for an IME pre-edit update
/// (`replace_and_mark_text_in_range`).
pub fn replace_and_mark_text(
    state: &mut EditorState,
    range_utf16: Option<Range<usize>>,
    new_text: &str,
    new_selected_range_utf16: Option<Range<usize>>,
) {
    let target = resolve_target_range(state, range_utf16);

    if new_text.is_empty() {
        if let Some(comp) = state.ime_composition.take() {
            state.restore_ime_origin(comp);
        } else {
            state.ime.clear();
            state.replace_with_selection(target.clone(), "", Selection::collapsed(target.start));
        }
        return;
    }

    let inserted = target.start..target.start + new_text.len();
    let selection_after = match new_selected_range_utf16.as_ref() {
        Some(selected) => {
            let start = inserted.start + utf16_to_byte_in_str(new_text, selected.start);
            let end = inserted.start + utf16_to_byte_in_str(new_text, selected.end);
            Selection {
                anchor: start,
                head: end.max(start),
            }
        }
        None => Selection::collapsed(target.start + new_text.len()),
    };
    if state.ime_composition.is_none() {
        let removed = state.text()[target.clone()].to_owned();
        state.ime_composition = Some(ImeComposition {
            origin_range: target.clone(),
            removed,
            selection_before: state.selection(),
        });
    }
    state.ime.marked_range = Some(inserted);
    state.ime.marked_selection_utf16 = new_selected_range_utf16;
    state.replace_with_selection_untracked(target, new_text, selection_after);
}

/// Finish an IME composition without changing the buffer text.
pub fn unmark_text(state: &mut EditorState) {
    state.settle_ime();
}

fn resolve_target_range(
    state: &EditorState,
    range_utf16: Option<Range<usize>>,
) -> Range<ByteOffset> {
    if let Some(range) = range_utf16 {
        return utf16_range_to_bytes(state.buffer(), range);
    }
    if let Some(marked) = state.ime.marked_range.clone() {
        return marked;
    }
    state.selection().range()
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, actual) = text_for_utf16_range(&self.state, range_utf16);
        *adjusted_range = Some(actual);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(selected_text_utf16(&self.state))
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        marked_text_utf16(&self.state)
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        unmark_text(&mut self.state);
        // `settle_ime` retains the composed pre-edit text as a real edit; emit
        // `Changed` so the shell mirrors dirty state and re-arms autosave that
        // was suppressed while the composition was marked.
        self.after_edit(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        replace_text_input(&mut self.state, range_utf16, text);
        self.after_edit(cx);
        window.notify_text_input_changed(&self.focus_handle);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        replace_and_mark_text(&mut self.state, range_utf16, new_text, new_selected_range);
        self.after_edit(cx);
        window.notify_text_input_changed(&self.focus_handle);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let byte = self.state.buffer().utf16_to_byte(range_utf16.start);
        if let Some(bounds) = self.caret_bounds_for_offset(byte) {
            return Some(bounds);
        }
        let height = px(self.theme.typography.font_size_body);
        Some(Bounds::new(element_bounds.origin, size(px(1.0), height)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = self.buffer_offset_for_point(point)?;
        Some(self.state.buffer().byte_to_utf16(byte))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bytes = utf16_range_to_bytes(self.state.buffer(), range_utf16);
        self.state.set_selection(Selection {
            anchor: bytes.start,
            head: bytes.end,
        });
        // Selection changes feed the status bar's live selection word count;
        // emit `Changed` just like keyboard/mouse selection moves do.
        self.after_edit(cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(
            self.state
                .buffer()
                .byte_to_utf16(self.state.buffer().len_bytes()),
        )
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            paste_text(&mut self.state, &text);
            self.after_edit(cx);
            window.notify_text_input_changed(&self.focus_handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_roundtrip_handles_cjk_and_emoji() {
        let buffer = TextBuffer::from_str("a中😀b");
        assert_eq!(buffer.byte_to_utf16(0), 0);
        assert_eq!(buffer.byte_to_utf16(1), 1); // after 'a'
        assert_eq!(buffer.byte_to_utf16(4), 2); // after '中'
        assert_eq!(buffer.byte_to_utf16(8), 4); // emoji = surrogate pair
        assert_eq!(buffer.byte_to_utf16(9), 5);
        assert_eq!(buffer.utf16_to_byte(2), 4);
        assert_eq!(buffer.utf16_to_byte(3), 4); // inside surrogate pair snaps back
        assert_eq!(buffer.utf16_to_byte(4), 8);
        assert_eq!(buffer.utf16_to_byte(99), 9);
    }

    #[test]
    fn text_for_range_returns_clamped_utf16_actual_range() {
        let state = EditorState::new("中a😀");
        let (text, adjusted) = text_for_utf16_range(&state, 0..2);
        assert_eq!(text, "中a");
        assert_eq!(adjusted, 0..2);
        let (tail, adjusted) = text_for_utf16_range(&state, 2..99);
        assert_eq!(tail, "😀");
        assert_eq!(adjusted, 2..4);
    }

    #[test]
    fn chinese_ime_preedit_then_commit_replaces_marked_text() {
        let mut state = EditorState::new("你好");
        state.set_selection(Selection::collapsed(state.buffer().len_bytes()));

        // Start composition: marked text inserted at caret.
        replace_and_mark_text(&mut state, None, "shi", Some(0..3));
        assert_eq!(state.text(), "你好shi");
        assert_eq!(state.ime().marked_range, Some(6..9));
        assert_eq!(marked_text_utf16(&state), Some(2..5));
        assert_eq!(state.ime().marked_selection_utf16.clone(), Some(0..3));

        // Update composition in place: replaces previous marked text.
        let marked_utf16 = marked_text_utf16(&state);
        replace_and_mark_text(&mut state, marked_utf16, "shi'jie", Some(0..7));
        assert_eq!(state.text(), "你好shi'jie");

        // Commit final CJK text via replace_text with the marked range.
        let marked_utf16 = marked_text_utf16(&state);
        replace_text(&mut state, marked_utf16, "世界");
        assert_eq!(state.text(), "你好世界");
        assert!(!state.ime().is_marked());
        assert_eq!(state.selection(), Selection::collapsed("你好世界".len()));
    }

    #[test]
    fn unmark_keeps_preedit_text_and_clears_mark() {
        let mut state = EditorState::new("");
        replace_and_mark_text(&mut state, None, "zhong", None);
        assert!(state.ime().is_marked());
        unmark_text(&mut state);
        assert!(!state.ime().is_marked());
        assert_eq!(state.text(), "zhong");
    }

    #[test]
    fn replace_text_uses_selection_when_range_is_none() {
        let mut state = EditorState::new("abcdef");
        state.set_selection(Selection { anchor: 1, head: 4 });
        replace_text(&mut state, None, "X");
        assert_eq!(state.text(), "aXef");
        assert_eq!(state.selection(), Selection::collapsed(2));
    }

    #[test]
    fn selected_text_utf16_reports_direction_and_surrogates() {
        let mut state = EditorState::new("a😀b");
        state.set_selection(Selection { anchor: 6, head: 1 });
        let selection = selected_text_utf16(&state);
        assert_eq!(selection.range, 1..4);
        assert!(selection.reversed);
    }

    #[test]
    fn multi_step_preedit_commits_as_single_undo_step() {
        let mut state = EditorState::new("你好");
        state.set_selection(Selection::collapsed(state.buffer().len_bytes()));

        replace_and_mark_text(&mut state, None, "shi", None);
        replace_and_mark_text(&mut state, None, "shijie", None);
        assert_eq!(state.text(), "你好shijie");
        assert_eq!(
            state.buffer().undo_len(),
            0,
            "preedit must not pollute undo"
        );

        replace_text(&mut state, None, "世界");
        assert_eq!(state.text(), "你好世界");
        assert_eq!(state.buffer().undo_len(), 1);
        assert!(!state.ime().is_marked());

        assert!(state.undo());
        assert_eq!(state.text(), "你好");
        assert_eq!(state.selection(), Selection::collapsed("你好".len()));
        assert!(state.redo());
        assert_eq!(state.text(), "你好世界");
    }

    #[test]
    fn empty_preedit_cancel_adds_no_undo_step() {
        let mut state = EditorState::new("你好");
        state.set_selection(Selection::collapsed(state.buffer().len_bytes()));

        replace_and_mark_text(&mut state, None, "shi", None);
        assert_eq!(state.text(), "你好shi");
        replace_and_mark_text(&mut state, None, "", None);
        assert_eq!(state.text(), "你好");
        assert_eq!(state.selection(), Selection::collapsed("你好".len()));
        assert_eq!(state.buffer().undo_len(), 0);
        assert!(!state.ime().is_marked());

        // Empty commit via replace_text is also a cancellation.
        replace_and_mark_text(&mut state, None, "shi", None);
        replace_text(&mut state, None, "");
        assert_eq!(state.text(), "你好");
        assert_eq!(state.buffer().undo_len(), 0);
        assert!(!state.ime().is_marked());
    }

    #[test]
    fn preedit_over_selection_cancel_restores_original_selection() {
        let mut state = EditorState::new("abcdef");
        state.set_selection(Selection { anchor: 1, head: 4 });
        replace_and_mark_text(&mut state, None, "shi", None);
        assert_eq!(state.text(), "ashief");
        replace_and_mark_text(&mut state, None, "", None);
        assert_eq!(state.text(), "abcdef");
        assert_eq!(state.selection(), Selection { anchor: 1, head: 4 });
        assert_eq!(state.buffer().undo_len(), 0);
    }

    #[test]
    fn unmark_commits_retained_preedit_as_one_undo_step() {
        let mut state = EditorState::new("你好");
        state.set_selection(Selection::collapsed(state.buffer().len_bytes()));
        replace_and_mark_text(&mut state, None, "zhong", None);
        unmark_text(&mut state);
        assert_eq!(state.text(), "你好zhong");
        assert_eq!(state.buffer().undo_len(), 1);
        assert!(!state.ime().is_marked());
        assert!(state.undo());
        assert_eq!(state.text(), "你好");
    }

    #[test]
    fn moving_selection_clears_ime_mark_and_next_replace_uses_caret() {
        let mut state = EditorState::new("hello");
        state.set_selection(Selection::collapsed(5));
        replace_and_mark_text(&mut state, None, "shi", None);
        assert_eq!(state.text(), "helloshi");
        assert_eq!(state.ime().marked_range, Some(5..8));

        // Caret leaves the composition: mark must be dropped and the pre-edit
        // text retained as one undoable step.
        state.set_selection(Selection::collapsed(0));
        assert!(!state.ime().is_marked());
        assert_eq!(state.ime().marked_range, None);

        replace_text(&mut state, None, "X");
        assert_eq!(state.text(), "Xhelloshi");
        assert_eq!(state.selection(), Selection::collapsed(1));
    }
}
