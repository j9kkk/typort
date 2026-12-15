//! Transaction-level undo/redo history with continuous typing coalescing.
//!
//! Every edit is recorded as a reversible pair (`before` restores the previous
//! text, `after` re-applies the edit). Consecutive single-character typing
//! within [`TYPING_MERGE_WINDOW_MS`] is folded into one transaction so that a
//! single `undo()` removes the whole burst, while newlines, pastes and format
//! shortcuts stay separate transactions.

use crate::buffer::{EditOp, Selection};

/// Consecutive typing edits within this many milliseconds merge into one
/// transaction (`docs/ARCHITECTURE.md` §4.1: 500ms).
pub const TYPING_MERGE_WINDOW_MS: u64 = 500;

/// Classification of a recorded edit, used to decide coalescing eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Single non-newline character typed with a collapsed selection.
    Typing,
    /// Any other insertion.
    Insert,
    /// Any deletion.
    Delete,
    /// Replacement of a non-empty range.
    Replace,
}

impl EditKind {
    /// Classify an applied edit from its normalized forward operation.
    pub fn classify(op: &EditOp, removed_is_empty: bool) -> Self {
        let inserted_chars = op.inserted.chars().count();
        if op.inserted.is_empty() {
            if removed_is_empty {
                EditKind::Insert
            } else {
                EditKind::Delete
            }
        } else if op.range.is_empty()
            && removed_is_empty
            && inserted_chars == 1
            && !op.inserted.contains('\n')
            && !op.inserted.contains('\r')
        {
            EditKind::Typing
        } else if op.range.is_empty() {
            EditKind::Insert
        } else {
            EditKind::Replace
        }
    }

    fn is_typing(self) -> bool {
        matches!(self, EditKind::Typing)
    }
}

/// One atomic undo/redo step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    /// Inverse operation that restores the pre-edit text.
    pub before: EditOp,
    /// Forward operation that re-applies the edit.
    pub after: EditOp,
    /// Selection before the transaction (restored by `undo`).
    pub selection_before: Selection,
    /// Selection after the transaction (restored by `redo`).
    pub selection_after: Selection,
    /// Timestamp in milliseconds used for typing coalescing.
    pub timestamp_ms: u64,
    /// Edit classification.
    pub kind: EditKind,
}

impl Transaction {
    /// Create a new transaction record.
    pub fn new(
        before: EditOp,
        after: EditOp,
        selection_before: Selection,
        selection_after: Selection,
        timestamp_ms: u64,
        kind: EditKind,
    ) -> Self {
        Self {
            before,
            after,
            selection_before,
            selection_after,
            timestamp_ms,
            kind,
        }
    }

    /// Try to fold `next` into `self` as continuous typing.
    ///
    /// Merges only when both transactions are single-character typing with a
    /// collapsed caret, the next edit starts exactly where `self` ended, and
    /// the gap is within [`TYPING_MERGE_WINDOW_MS`].
    pub fn try_merge(&mut self, next: &Transaction) -> bool {
        if !self.kind.is_typing() || !next.kind.is_typing() {
            return false;
        }
        if !self.selection_after.is_collapsed() || !next.selection_before.is_collapsed() {
            return false;
        }
        if next.timestamp_ms < self.timestamp_ms
            || next.timestamp_ms - self.timestamp_ms > TYPING_MERGE_WINDOW_MS
        {
            return false;
        }
        if !self.after.range.is_empty() || !next.after.range.is_empty() {
            return false;
        }
        if !self.before.inserted.is_empty() || !next.before.inserted.is_empty() {
            return false;
        }
        if self.before.range.start != self.after.range.start
            || self.before.range.end != self.after.range.start + self.after.inserted.len()
            || next.before.range.start != next.after.range.start
            || next.before.range.end != next.after.range.start + next.after.inserted.len()
        {
            return false;
        }
        let expected = self.after.range.start + self.after.inserted.len();
        if next.after.range.start != expected {
            return false;
        }
        if self.selection_after.anchor != expected || next.selection_before.anchor != expected {
            return false;
        }
        let next_chars = next.after.inserted.chars().count();
        if next_chars != 1
            || next.after.inserted.contains('\n')
            || next.after.inserted.contains('\r')
        {
            return false;
        }

        self.after.inserted.push_str(&next.after.inserted);
        self.before.range.end = self.before.range.start + self.after.inserted.len();
        self.selection_after = next.selection_after;
        self.timestamp_ms = next.timestamp_ms;
        true
    }
}

/// Undo/redo stacks stored inside [`crate::TextBuffer`].
#[derive(Debug, Default, Clone)]
pub struct History {
    undo_stack: Vec<Transaction>,
    redo_stack: Vec<Transaction>,
    suppress_merge: bool,
}

impl History {
    /// Create an empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a new transaction, merging continuous typing when applicable.
    /// Any redo branch is discarded because the document diverged.
    pub fn record(&mut self, transaction: Transaction) {
        self.redo_stack.clear();
        // Never merge fresh typing into a transaction that predates an
        // undo/redo boundary.
        let suppress = std::mem::replace(&mut self.suppress_merge, false);
        if !suppress
            && let Some(last) = self.undo_stack.last_mut()
            && last.try_merge(&transaction)
        {
            return;
        }
        self.undo_stack.push(transaction);
    }

    /// Pop the latest undo transaction (keeping a copy on the redo stack).
    pub fn undo(&mut self) -> Option<Transaction> {
        let transaction = self.undo_stack.pop()?;
        self.redo_stack.push(transaction.clone());
        self.suppress_merge = true;
        Some(transaction)
    }

    /// Pop the latest redo transaction (keeping a copy on the undo stack).
    pub fn redo(&mut self) -> Option<Transaction> {
        let transaction = self.redo_stack.pop()?;
        self.undo_stack.push(transaction.clone());
        self.suppress_merge = true;
        Some(transaction)
    }

    /// Whether `undo` would succeed.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether `redo` would succeed.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Number of undo entries.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Number of redo entries.
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Drop all history (e.g. after loading a fresh file).
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.suppress_merge = false;
    }
}
