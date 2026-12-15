//! Document search and replace with UTF-8 byte offsets.
//!
//! Supports case sensitivity, whole-word filtering and regular expressions
//! (`regex` crate). Match spans always point into the original `&str` and line
//! indices are zero-based, matching [`crate::TextBuffer::byte_to_line`].

use std::ops::Range;

use regex::RegexBuilder;

use crate::buffer::{ByteOffset, EditOp, Selection, TextBuffer};

/// Search behavior flags. `Default` is case-insensitive literal search.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Match letter case exactly when true; case-insensitive otherwise.
    pub case_sensitive: bool,
    /// Only accept matches not adjacent to another word character.
    pub whole_word: bool,
    /// Treat `pattern` as a regular expression instead of a literal string.
    pub regex: bool,
}

/// One match inside a document. `line` is the zero-based line index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub range: Range<ByteOffset>,
    pub line: usize,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_whole_word(text: &str, range: &Range<ByteOffset>) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

/// Find every non-overlapping match of `pattern` in `text`.
///
/// An empty pattern yields an empty list. Zero-length regex matches are
/// skipped. Invalid regular expressions return an error string.
pub fn find_all(
    text: &str,
    pattern: &str,
    opts: SearchOptions,
) -> Result<Vec<SearchMatch>, String> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }
    let source = if opts.regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };
    let regex = RegexBuilder::new(&source)
        .case_insensitive(!opts.case_sensitive)
        .build()
        .map_err(|err| err.to_string())?;

    let mut matches = Vec::new();
    let mut line = 0usize;
    let mut counted_to = 0usize;
    for found in regex.find_iter(text) {
        let range = found.range();
        if range.is_empty() {
            continue;
        }
        if opts.whole_word && !is_whole_word(text, &range) {
            continue;
        }
        line += text[counted_to..range.start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        counted_to = range.start;
        matches.push(SearchMatch { range, line });
    }
    Ok(matches)
}

/// Replace a single match in `buf` and return the resulting selection
/// (collapsed at the end of the inserted replacement).
pub fn replace_match(buf: &mut TextBuffer, m: &SearchMatch, replacement: &str) -> Selection {
    buf.apply_edit(EditOp::replace(m.range.clone(), replacement));
    buf.selection()
}

/// Replace every match of `pattern` in `buf` as one undoable transaction.
///
/// Returns the number of replacements. The whole document is rewritten with a
/// single [`EditOp::replace`], so one `undo()` restores the original text.
pub fn replace_all(
    buf: &mut TextBuffer,
    pattern: &str,
    replacement: &str,
    opts: SearchOptions,
) -> Result<usize, String> {
    let text = buf.text();
    let matches = find_all(&text, pattern, opts)?;
    if matches.is_empty() {
        return Ok(0);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for m in &matches {
        out.push_str(&text[last..m.range.start]);
        out.push_str(replacement);
        last = m.range.end;
    }
    out.push_str(&text[last..]);
    buf.apply_edit(EditOp::replace(0..buf.len_bytes(), out));
    Ok(matches.len())
}
