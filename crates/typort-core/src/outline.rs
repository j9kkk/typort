//! Outline extraction (H1-H6) and mixed CJK/Latin document statistics.

use crate::buffer::ByteOffset;
use crate::parser::{BlockKind, DocumentAst, parse_document};

/// One heading entry in the document outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub byte_offset: ByteOffset,
    pub line: usize,
}

/// Document word/character/line counters (`docs/ARCHITECTURE.md` §4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentStats {
    /// CJK characters count 1 word each; other text splits on whitespace.
    pub words: usize,
    pub chars: usize,
    pub chars_no_spaces: usize,
    pub lines: usize,
    /// `ceil(words / 300)`; empty documents report 0.
    pub reading_minutes: usize,
}

/// Extract H1-H6 outline items from an existing AST.
pub fn extract_outline(text: &str, ast: &DocumentAst) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for block in &ast.blocks {
        if let BlockKind::Heading {
            level,
            marker_range,
        } = &block.kind
        {
            let title_start = marker_range.end.min(block.range.end);
            let title = text[title_start..block.range.end].trim().to_string();
            let line = count_lines_before(text, block.range.start);
            items.push(OutlineItem {
                level: *level,
                title,
                byte_offset: block.range.start,
                line,
            });
        }
    }
    items
}

/// Parse `text` and extract its H1-H6 outline.
pub fn outline(text: &str) -> Vec<OutlineItem> {
    let ast = parse_document(text, 0);
    extract_outline(text, &ast)
}

/// Compute character, line and mixed CJK/Latin word statistics for `text`.
pub fn document_stats(text: &str) -> DocumentStats {
    let mut words = 0usize;
    let mut in_latin_token = false;
    let mut chars = 0usize;
    let mut chars_no_spaces = 0usize;

    for ch in text.chars() {
        chars += 1;
        if !ch.is_whitespace() {
            chars_no_spaces += 1;
        }
        if is_cjk(ch) {
            if in_latin_token {
                words += 1;
                in_latin_token = false;
            }
            words += 1;
        } else if ch.is_whitespace() {
            if in_latin_token {
                words += 1;
                in_latin_token = false;
            }
        } else {
            in_latin_token = true;
        }
    }
    if in_latin_token {
        words += 1;
    }

    let lines = text.lines().count();
    let reading_minutes = if words == 0 { 0 } else { words.div_ceil(300) };

    DocumentStats {
        words,
        chars,
        chars_no_spaces,
        lines,
        reading_minutes,
    }
}

fn count_lines_before(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
}

/// CJK ideographs, kana and hangul each count as one word.
fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF        // Hiragana + Katakana
            | 0x3400..=0x4DBF  // CJK Extension A
            | 0x4E00..=0x9FFF  // CJK Unified Ideographs
            | 0xAC00..=0xD7AF  // Hangul Syllables
            | 0xF900..=0xFAFF  // CJK Compatibility Ideographs
            | 0x20000..=0x2A6DF // CJK Extension B
    )
}
