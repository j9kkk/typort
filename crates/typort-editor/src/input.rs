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
use typort_core::{ByteOffset, Selection, TextBuffer};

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
    let caret = target.start + text.len();
    state.ime.clear();
    state.replace_with_selection(target, text, Selection::collapsed(caret));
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
    if new_text.is_empty() {
        state.ime.clear();
    } else {
        state.ime.marked_range = Some(inserted);
        state.ime.marked_selection_utf16 = new_selected_range_utf16;
    }
    state.replace_with_selection(target, new_text, selection_after);
}

/// Finish an IME composition without changing the buffer text.
pub fn unmark_text(state: &mut EditorState) {
    state.ime.clear();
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
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        replace_text(&mut self.state, range_utf16, text);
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
        cx.notify();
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
            self.replace_text_in_range(None, &text, window, cx);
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
}
