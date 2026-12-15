//! Markdown block + inline parser producing exact byte offsets.
//!
//! The M1 grammar (`docs/ARCHITECTURE.md` §4.2) is covered line-by-line for
//! blocks (with multi-line fenced code blocks) and scanned for inline spans:
//! headings H1-H6, paragraphs, blockquotes, ordered/unordered/task list items,
//! fenced code blocks, thematic breaks, blank lines, and inline bold, italic,
//! strikethrough, inline code and links.

use std::ops::Range;

use crate::buffer::ByteOffset;

/// Parsed document snapshot tied to a buffer revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentAst {
    pub version: u64,
    pub blocks: Vec<BlockNode>,
}

/// One block node. `range` covers the block prefix and content up to (but not
/// including) its trailing line terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockNode {
    pub id: u64,
    pub range: Range<ByteOffset>,
    pub kind: BlockKind,
    pub inlines: Vec<InlineSpan>,
}

/// Block-level syntax kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Heading {
        level: u8,
        marker_range: Range<ByteOffset>,
    },
    Paragraph,
    BlockQuote {
        depth: u8,
        marker_range: Range<ByteOffset>,
    },
    ListItem {
        ordered: bool,
        number: Option<u64>,
        /// `Some(true)` = `[x]`, `Some(false)` = `[ ]`, `None` = plain list.
        task: Option<bool>,
        indent: usize,
        marker_range: Range<ByteOffset>,
    },
    CodeFence {
        language: Option<String>,
        open_fence_range: Range<ByteOffset>,
        content_range: Range<ByteOffset>,
        close_fence_range: Option<Range<ByteOffset>>,
    },
    ThematicBreak,
    Blank,
}

/// Inline span with full syntax range and pure content range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub range: Range<ByteOffset>,
    pub content_range: Range<ByteOffset>,
    pub kind: InlineKind,
}

/// Inline syntax kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineKind {
    Bold,
    Italic,
    Strikethrough,
    InlineCode,
    Link { url: String },
}

/// Parse `text` into a [`DocumentAst`] tagged with `version`.
pub fn parse_document(text: &str, version: u64) -> DocumentAst {
    let lines = split_lines(text);
    let mut blocks: Vec<BlockNode> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        if let Some(fence) = parse_fence_open(line.text) {
            let mut close_idx = None;
            let mut j = i + 1;
            while j < lines.len() {
                if is_fence_close(lines[j].text, fence.ch, fence.count) {
                    close_idx = Some(j);
                    break;
                }
                j += 1;
            }
            let content_start = line.end;
            let (content_end, block_end) = if let Some(cj) = close_idx {
                let close_line = &lines[cj];
                (
                    trim_line_ending_before(text, content_start, close_line.start),
                    close_line.content_end,
                )
            } else {
                let end = trim_line_ending_before(text, content_start, text.len());
                (end, end)
            };
            let close_fence_range = close_idx.map(|cj| {
                let close_line = &lines[cj];
                close_line.start..close_line.content_end
            });
            let language = fence.language;
            let id = blocks.len() as u64;
            blocks.push(BlockNode {
                id,
                range: line.start..block_end,
                kind: BlockKind::CodeFence {
                    language,
                    open_fence_range: line.start..line.content_end,
                    content_range: content_start..content_end,
                    close_fence_range,
                },
                inlines: Vec::new(),
            });
            i = close_idx.map_or(lines.len(), |cj| cj + 1);
            continue;
        }

        let id = blocks.len() as u64;
        let range = line.start..line.content_end;

        if line.text.trim().is_empty() {
            blocks.push(BlockNode {
                id,
                range,
                kind: BlockKind::Blank,
                inlines: Vec::new(),
            });
            i += 1;
            continue;
        }

        if let Some((level, marker_len)) = parse_heading(line.text) {
            let marker_end = line.start + marker_len;
            let inlines = parse_inlines(text, marker_end, line.content_end);
            blocks.push(BlockNode {
                id,
                range,
                kind: BlockKind::Heading {
                    level,
                    marker_range: line.start..marker_end,
                },
                inlines,
            });
            i += 1;
            continue;
        }

        if is_thematic_break(line.text) {
            blocks.push(BlockNode {
                id,
                range,
                kind: BlockKind::ThematicBreak,
                inlines: Vec::new(),
            });
            i += 1;
            continue;
        }

        if let Some((depth, marker_len)) = parse_block_quote(line.text) {
            let marker_end = line.start + marker_len;
            let inlines = parse_inlines(text, marker_end, line.content_end);
            blocks.push(BlockNode {
                id,
                range,
                kind: BlockKind::BlockQuote {
                    depth,
                    marker_range: line.start..marker_end,
                },
                inlines,
            });
            i += 1;
            continue;
        }

        if let Some(list) = parse_list_item(line.text) {
            let marker_end = line.start + list.marker_len;
            let inlines = parse_inlines(text, marker_end, line.content_end);
            blocks.push(BlockNode {
                id,
                range,
                kind: BlockKind::ListItem {
                    ordered: list.ordered,
                    number: list.number,
                    task: list.task,
                    indent: list.indent,
                    marker_range: line.start..marker_end,
                },
                inlines,
            });
            i += 1;
            continue;
        }

        let inlines = parse_inlines(text, line.start, line.content_end);
        blocks.push(BlockNode {
            id,
            range,
            kind: BlockKind::Paragraph,
            inlines,
        });
        i += 1;
    }

    DocumentAst { version, blocks }
}

struct Line<'a> {
    start: usize,
    content_end: usize,
    end: usize,
    text: &'a str,
}

fn split_lines(text: &str) -> Vec<Line<'_>> {
    if text.is_empty() {
        return vec![Line {
            start: 0,
            content_end: 0,
            end: 0,
            text: "",
        }];
    }
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let mut i = start;
        while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
            i += 1;
        }
        let content_end = i;
        let mut next = i;
        if next < bytes.len() {
            if bytes[next] == b'\r' && next + 1 < bytes.len() && bytes[next + 1] == b'\n' {
                next += 2;
            } else {
                next += 1;
            }
        }
        let had_terminator = next > content_end;
        lines.push(Line {
            start,
            content_end,
            end: next,
            text: &text[start..content_end],
        });
        start = next;
        if start == bytes.len() && had_terminator {
            lines.push(Line {
                start,
                content_end: start,
                end: start,
                text: "",
            });
        }
    }
    lines
}

fn trim_line_ending_before(text: &str, min: usize, mut end: usize) -> usize {
    let bytes = text.as_bytes();
    if end > min && bytes[end - 1] == b'\n' {
        end -= 1;
        if end > min && bytes[end - 1] == b'\r' {
            end -= 1;
        }
    }
    end
}

struct FenceOpen {
    ch: char,
    count: usize,
    language: Option<String>,
}

fn parse_fence_open(s: &str) -> Option<FenceOpen> {
    let trimmed = s.trim_start_matches(' ');
    let indent = s.len() - trimmed.len();
    if indent > 3 {
        return None;
    }
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    if count < 3 {
        return None;
    }
    let rest = &trimmed[count..];
    if ch == '`' && rest.contains('`') {
        return None;
    }
    let rest = rest.trim();
    let language = rest.split_whitespace().next().map(str::to_string);
    Some(FenceOpen {
        ch,
        count,
        language,
    })
}

fn is_fence_close(s: &str, ch: char, min_count: usize) -> bool {
    let trimmed = s.trim_start_matches(' ');
    let indent = s.len() - trimmed.len();
    if indent > 3 {
        return false;
    }
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    if count < min_count || count == 0 {
        return false;
    }
    trimmed[count..].trim().is_empty()
}

fn parse_heading(s: &str) -> Option<(u8, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' && i < 3 {
        i += 1;
    }
    let hash_start = i;
    while i < bytes.len() && bytes[i] == b'#' {
        i += 1;
    }
    let level = i - hash_start;
    if !(1..=6).contains(&level) {
        return None;
    }
    if i < bytes.len() && bytes[i] != b' ' && bytes[i] != b'\t' {
        return None;
    }
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    Some((level as u8, i))
}

fn is_thematic_break(s: &str) -> bool {
    let trimmed = s.trim_start_matches(' ');
    let indent = s.len() - trimmed.len();
    if indent > 3 {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, '*' | '-' | '_') {
        return false;
    }
    let mut count = 1usize;
    for c in chars {
        if c == first {
            count += 1;
        } else if c != ' ' && c != '\t' {
            return false;
        }
    }
    count >= 3
}

fn parse_block_quote(s: &str) -> Option<(u8, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut depth = 0u8;
    let mut marker_len = 0usize;
    loop {
        let mut j = i;
        let mut spaces = 0;
        while j < bytes.len() && bytes[j] == b' ' && spaces < 3 {
            j += 1;
            spaces += 1;
        }
        if j < bytes.len() && bytes[j] == b'>' {
            j += 1;
            depth += 1;
            if j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            i = j;
            marker_len = j;
        } else {
            break;
        }
    }
    if depth > 0 {
        Some((depth, marker_len))
    } else {
        None
    }
}

struct ListItemInfo {
    indent: usize,
    ordered: bool,
    number: Option<u64>,
    task: Option<bool>,
    marker_len: usize,
}

fn parse_list_item(s: &str) -> Option<ListItemInfo> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let indent = s[..i].chars().count();
    if i >= bytes.len() {
        return None;
    }
    let ordered;
    let number;
    if matches!(bytes[i], b'-' | b'+' | b'*') {
        if i + 1 >= bytes.len() || !bytes[i + 1].is_ascii_whitespace() {
            return None;
        }
        ordered = false;
        number = None;
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        let digits_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'.' && bytes[i] != b')') {
            return None;
        }
        number = s[digits_start..i].parse::<u64>().ok();
        ordered = true;
        i += 1;
        if i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
            return None;
        }
    } else {
        return None;
    }
    let ws_start = i;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i == ws_start {
        return None;
    }
    let mut task = None;
    if i + 2 < bytes.len()
        && bytes[i] == b'['
        && bytes[i + 2] == b']'
        && matches!(bytes[i + 1], b' ' | b'x' | b'X')
        && (i + 3 == bytes.len() || bytes[i + 3].is_ascii_whitespace())
    {
        task = Some(bytes[i + 1] == b'x' || bytes[i + 1] == b'X');
        i += 3;
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
    }
    Some(ListItemInfo {
        indent,
        ordered,
        number,
        task,
        marker_len: i,
    })
}

fn parse_inlines(text: &str, start: usize, end: usize) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut i = start;
    while i < end {
        let ch = match text[i..end].chars().next() {
            Some(c) => c,
            None => break,
        };
        if ch == '\\' {
            let next = i + ch.len_utf8();
            if next < end
                && let Some(escaped) = text[next..end].chars().next()
            {
                i = next + escaped.len_utf8();
                continue;
            }
            i = next;
            continue;
        }
        if ch == '`' {
            let run = repeat_count(text, i, end, '`');
            let open_end = i + run;
            let delim = &text[i..open_end];
            if let Some(rel) = text[open_end..end].find(delim) {
                let close_start = open_end + rel;
                if close_start > open_end {
                    let close_end = close_start + run;
                    spans.push(InlineSpan {
                        range: i..close_end,
                        content_range: open_end..close_start,
                        kind: InlineKind::InlineCode,
                    });
                    i = close_end;
                    continue;
                }
            }
            i = open_end;
            continue;
        }
        if text[i..end].starts_with("~~") {
            if let Some(cs) = find_unless_escaped(text, i + 2, end, "~~")
                && cs > i + 2
            {
                spans.push(InlineSpan {
                    range: i..cs + 2,
                    content_range: i + 2..cs,
                    kind: InlineKind::Strikethrough,
                });
                i = cs + 2;
                continue;
            }
            i += 2;
            continue;
        }
        if text[i..end].starts_with("**") || text[i..end].starts_with("__") {
            let delim = &text[i..i + 2];
            if delim == "__" && !underscore_open_ok(text, start, i) {
                i += 1;
                continue;
            }
            if let Some(cs) = find_unless_escaped(text, i + 2, end, delim)
                && cs > i + 2
                && (delim != "__" || underscore_close_ok(text, cs + 2, end))
            {
                spans.push(InlineSpan {
                    range: i..cs + 2,
                    content_range: i + 2..cs,
                    kind: InlineKind::Bold,
                });
                i = cs + 2;
                continue;
            }
            i += 2;
            continue;
        }
        if ch == '[' {
            if let Some(next_i) = parse_link(text, i, end, &mut spans) {
                i = next_i;
                continue;
            }
            i += 1;
            continue;
        }
        if ch == '*' || ch == '_' {
            if ch == '_' && !underscore_open_ok(text, start, i) {
                i += 1;
                continue;
            }
            let close = if ch == '_' {
                text[i + 1..end]
                    .find('_')
                    .map(|rel| i + 1 + rel)
                    .filter(|&cs| cs > i + 1 && underscore_close_ok(text, cs + 1, end))
            } else {
                text[i + 1..end]
                    .find('*')
                    .map(|rel| i + 1 + rel)
                    .filter(|&cs| cs > i + 1)
            };
            if let Some(cs) = close {
                let close_end = cs + ch.len_utf8();
                spans.push(InlineSpan {
                    range: i..close_end,
                    content_range: i + ch.len_utf8()..cs,
                    kind: InlineKind::Italic,
                });
                i = close_end;
                continue;
            }
            i += ch.len_utf8();
            continue;
        }
        i += ch.len_utf8();
    }
    spans
}

fn repeat_count(text: &str, start: usize, end: usize, ch: char) -> usize {
    let bytes = text.as_bytes();
    let b = ch as u8;
    let mut i = start;
    while i < end && bytes[i] == b {
        i += 1;
    }
    i - start
}

fn find_unless_escaped(text: &str, from: usize, end: usize, delim: &str) -> Option<usize> {
    let mut pos = from;
    while pos < end {
        let rel = text[pos..end].find(delim)?;
        let idx = pos + rel;
        if idx > from && text.as_bytes()[idx - 1] == b'\\' {
            pos = idx + delim.len();
            continue;
        }
        return Some(idx);
    }
    None
}

fn prev_char(text: &str, pos: usize) -> Option<char> {
    text[..pos].chars().next_back()
}

fn next_char(text: &str, pos: usize, end: usize) -> Option<char> {
    if pos >= end {
        None
    } else {
        text[pos..end].chars().next()
    }
}

fn underscore_open_ok(text: &str, start: usize, pos: usize) -> bool {
    if pos <= start {
        return true;
    }
    !prev_char(text, pos).is_some_and(char::is_alphanumeric)
}

fn underscore_close_ok(text: &str, after: usize, end: usize) -> bool {
    !next_char(text, after, end).is_some_and(char::is_alphanumeric)
}

fn parse_link(text: &str, i: usize, end: usize, spans: &mut Vec<InlineSpan>) -> Option<usize> {
    let rel_close = text[i + 1..end].find(']')?;
    let close_bracket = i + 1 + rel_close;
    if close_bracket + 1 >= end || text.as_bytes()[close_bracket + 1] != b'(' {
        return None;
    }
    let paren_start = close_bracket + 1;
    let rel_paren = text[paren_start + 1..end].find(')')?;
    let close_paren = paren_start + 1 + rel_paren;
    let url = text[paren_start + 1..close_paren].trim().to_string();
    spans.push(InlineSpan {
        range: i..close_paren + 1,
        content_range: i + 1..close_bracket,
        kind: InlineKind::Link { url },
    });
    Some(close_paren + 1)
}
