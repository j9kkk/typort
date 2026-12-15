//! Rope-backed text buffer and UTF-8/UTF-16 coordinate conversion.
//!
//! [`TextBuffer`] wraps `ropey::Rope` as the single source of truth
//! (`docs/ARCHITECTURE.md` §4.1). Every edit/undo/redo bumps [`TextBuffer::version`]
//! monotonically so incremental parsing and dirty tracking can compare revisions.

use std::ops::Range;
use std::time::Instant;

use ropey::Rope;

use crate::history::{EditKind, History, Transaction};

/// Byte offset into the UTF-8 document buffer.
pub type ByteOffset = usize;

/// Anchor/head selection in byte offsets. `head` moves during shift-selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: ByteOffset,
    pub head: ByteOffset,
}

impl Selection {
    /// Collapsed caret at `offset`.
    pub fn collapsed(offset: ByteOffset) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    /// Normalized range `min..max` regardless of selection direction.
    pub fn range(&self) -> Range<ByteOffset> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// True when anchor and head coincide (no selected text).
    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.head
    }
}

/// A single text edit: replace `range` in the buffer with `inserted`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditOp {
    pub range: Range<ByteOffset>,
    pub inserted: String,
}

impl EditOp {
    /// Insert text at a collapsed position.
    pub fn insert(offset: ByteOffset, inserted: impl Into<String>) -> Self {
        Self {
            range: offset..offset,
            inserted: inserted.into(),
        }
    }

    /// Delete a byte range.
    pub fn delete(range: Range<ByteOffset>) -> Self {
        Self {
            range,
            inserted: String::new(),
        }
    }

    /// Replace a byte range with new text.
    pub fn replace(range: Range<ByteOffset>, inserted: impl Into<String>) -> Self {
        Self {
            range,
            inserted: inserted.into(),
        }
    }
}

/// Mutable document text buffer backed by a Rope.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    rope: Rope,
    version: u64,
    selection: Selection,
    history: History,
    origin: Instant,
}

impl TextBuffer {
    /// Create a buffer from an initial string (version starts at 0, history empty).
    // Signature is fixed by `docs/ARCHITECTURE.md` §4.1 even though it shadows
    // the `FromStr` trait method name.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            version: 0,
            selection: Selection::collapsed(0),
            history: History::new(),
            origin: Instant::now(),
        }
    }

    /// Full document text.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Length in UTF-8 bytes.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of lines (Ropey semantics: a trailing newline opens a new line).
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Byte range of line `line_idx`, excluding its trailing line terminator.
    ///
    /// Out-of-range indices are clamped to the last line.
    pub fn line_range(&self, line_idx: usize) -> Range<ByteOffset> {
        let last_line = self.rope.len_lines().saturating_sub(1);
        let idx = line_idx.min(last_line);
        let start = self.rope.line_to_byte(idx);
        let raw_end = if idx + 1 < self.rope.len_lines() {
            self.rope.line_to_byte(idx + 1)
        } else {
            self.rope.len_bytes()
        };
        let mut end = raw_end;
        if idx + 1 < self.rope.len_lines() {
            // Trim the line ending (LF or CRLF) before the next line begins.
            // `Rope::byte` is O(log N), avoiding a full document copy.
            if end > start && self.rope.byte(end - 1) == b'\n' {
                end -= 1;
            }
            if end > start && self.rope.byte(end - 1) == b'\r' {
                end -= 1;
            }
        }
        start..end
    }

    /// Zero-based line index containing `offset`.
    pub fn byte_to_line(&self, offset: ByteOffset) -> usize {
        let clamped = offset.min(self.rope.len_bytes());
        self.rope.byte_to_line(clamped)
    }

    /// Convert a UTF-8 byte offset to a UTF-16 code-unit offset for IME/GPUI.
    ///
    /// Offsets inside a multi-byte character snap to that character's start.
    pub fn byte_to_utf16(&self, offset: ByteOffset) -> usize {
        let char_idx = self.rope.byte_to_char(offset.min(self.rope.len_bytes()));
        self.rope.char_to_utf16_cu(char_idx)
    }

    /// Convert a UTF-16 code-unit offset back to a UTF-8 byte offset.
    ///
    /// The result always lands on a UTF-8 character boundary; an offset inside
    /// a surrogate pair snaps to the owning character's start.
    pub fn utf16_to_byte(&self, utf16: usize) -> ByteOffset {
        let clamped = utf16.min(self.rope.len_utf16_cu());
        let char_idx = self.rope.utf16_cu_to_char(clamped);
        self.rope.char_to_byte(char_idx)
    }

    /// Monotonically increasing revision number (bumped by edits and undo/redo).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Current selection.
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Update the current selection, clamped to the document bounds.
    pub fn set_selection(&mut self, selection: Selection) {
        let len = self.rope.len_bytes();
        self.selection = Selection {
            anchor: snap_byte(&self.rope, selection.anchor.min(len)),
            head: snap_byte(&self.rope, selection.head.min(len)),
        };
    }

    /// Whether undo has a transaction available.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether redo has a transaction available.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Number of undo transactions (after typing coalescing).
    pub fn undo_len(&self) -> usize {
        self.history.undo_len()
    }

    /// Apply an edit and return the inverse operation (usable for undo).
    pub fn apply_edit(&mut self, op: EditOp) -> EditOp {
        let now_ms = self.origin.elapsed().as_millis() as u64;
        self.apply_edit_at(op, now_ms)
    }

    /// Apply an edit with an explicit timestamp in milliseconds.
    ///
    /// Exposed for deterministic tests/replay of the 500ms typing merge window.
    pub fn apply_edit_at(&mut self, op: EditOp, now_ms: u64) -> EditOp {
        let selection_before = self.selection;
        let removed_is_empty = {
            let len = self.rope.len_bytes();
            let start = snap_byte(&self.rope, op.range.start.min(len));
            let end = snap_byte(&self.rope, op.range.end.min(len)).max(start);
            start == end
        };
        let (normalized, inverse) = self.normalize_and_apply(op);
        self.version += 1;

        let caret = normalized.range.start + normalized.inserted.len();
        let selection_after = Selection::collapsed(caret);
        self.selection = selection_after;

        let kind = EditKind::classify(&normalized, removed_is_empty);
        let transaction = Transaction::new(
            inverse.clone(),
            normalized,
            selection_before,
            selection_after,
            now_ms,
            kind,
        );
        self.history.record(transaction);

        inverse
    }

    /// Apply an edit without recording an undo transaction.
    ///
    /// Used for transient IME pre-edit updates so typing pinyin does not
    /// pollute the undo stack; the caller records one combined transaction
    /// when the composition commits. Returns the inverse operation, mirroring
    /// [`TextBuffer::apply_edit`].
    pub fn apply_untracked_edit(&mut self, op: EditOp) -> EditOp {
        let (normalized, inverse) = self.normalize_and_apply(op);
        self.version += 1;
        let caret = normalized.range.start + normalized.inserted.len();
        self.selection = Selection::collapsed(caret);
        inverse
    }

    /// Record a completed IME composition as one undoable transaction without
    /// changing the buffer text.
    ///
    /// `before` restores the document state prior to the composition and
    /// `after` re-applies the committed replacement from that state.
    pub fn record_composition(
        &mut self,
        before: EditOp,
        after: EditOp,
        selection_before: Selection,
        selection_after: Selection,
    ) {
        let now_ms = self.origin.elapsed().as_millis() as u64;
        let kind = EditKind::classify(&after, after.range.is_empty());
        self.history.record(Transaction::new(
            before,
            after,
            selection_before,
            selection_after,
            now_ms,
            kind,
        ));
    }

    /// Normalize byte offsets, mutate the Rope and return the normalized edit
    /// plus its inverse. History/version/selection bookkeeping stays with the
    /// caller so tracked and untracked edits share one code path.
    fn normalize_and_apply(&mut self, op: EditOp) -> (EditOp, EditOp) {
        let len = self.rope.len_bytes();
        let start = snap_byte(&self.rope, op.range.start.min(len));
        let end = snap_byte(&self.rope, op.range.end.min(len)).max(start);
        let normalized = EditOp {
            range: start..end,
            inserted: op.inserted,
        };

        // `ropey` indexing is char-based; translate UTF-8 byte offsets first.
        let char_start = self.rope.byte_to_char(normalized.range.start);
        let char_end = self.rope.byte_to_char(normalized.range.end);
        let removed = self.rope.slice(char_start..char_end).to_string();
        let inverse = EditOp {
            range: normalized.range.start..normalized.range.start + normalized.inserted.len(),
            inserted: removed,
        };

        if char_end > char_start {
            self.rope.remove(char_start..char_end);
        }
        if !normalized.inserted.is_empty() {
            self.rope.insert(char_start, &normalized.inserted);
        }
        (normalized, inverse)
    }

    /// Undo the most recent transaction and return the restored selection.
    pub fn undo(&mut self) -> Option<Selection> {
        let transaction = self.history.undo()?;
        self.apply_raw(&transaction.before);
        self.version += 1;
        self.selection = transaction.selection_before;
        Some(self.selection)
    }

    /// Redo the most recently undone transaction and return the restored selection.
    pub fn redo(&mut self) -> Option<Selection> {
        let transaction = self.history.redo()?;
        self.apply_raw(&transaction.after);
        self.version += 1;
        self.selection = transaction.selection_after;
        Some(self.selection)
    }

    fn apply_raw(&mut self, op: &EditOp) {
        let len = self.rope.len_bytes();
        let start = snap_byte(&self.rope, op.range.start.min(len));
        let end = snap_byte(&self.rope, op.range.end.min(len)).max(start);
        // Translate byte offsets to char indices before touching the Rope.
        let char_start = self.rope.byte_to_char(start);
        let char_end = self.rope.byte_to_char(end);
        if char_end > char_start {
            self.rope.remove(char_start..char_end);
        }
        if !op.inserted.is_empty() {
            self.rope.insert(char_start, &op.inserted);
        }
    }
}

/// Snap a byte offset down to the nearest UTF-8 character boundary.
fn snap_byte(rope: &Rope, byte: usize) -> usize {
    let char_idx = rope.byte_to_char(byte.min(rope.len_bytes()));
    rope.char_to_byte(char_idx)
}
