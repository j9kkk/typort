//! Markdown smart editing rules: list/quote continuation and block exit,
//! list indent/outdent, paired-symbol auto insertion and symmetric deletion.
//!
//! Every function is pure: it inspects the current `text` and `Selection` and
//! returns the [`EditOp`] plus resulting [`Selection`] to apply, or `None` when
//! the default editing behavior should run instead.

use crate::buffer::{EditOp, Selection};

/// A proposed smart edit: the operation to apply and the caret/selection to
/// leave behind afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartEdit {
    pub op: EditOp,
    pub selection: Selection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ListKind {
    Unordered(char),
    Ordered { number: u64, delimiter: char },
    Task { bullet: char },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ListMarker {
    kind: ListKind,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LinePrefix {
    indent: String,
    quote: String,
    list: Option<ListMarker>,
    prefix_end: usize,
}

/// Clamp `offset` to `text.len()` and snap it down to a UTF-8 char boundary.
fn snap_char_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// True when `text`[start..end] is a line prefix (indent+quote+list) worth
/// acting on.
fn parse_line_prefix(line: &str) -> Option<LinePrefix> {
    let bytes = line.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
        pos += 1;
    }
    let indent = line[..pos].to_string();
    let quote_start = pos;
    while line[pos..].starts_with('>') {
        pos += 1;
        if line[pos..].starts_with(' ') {
            pos += 1;
        }
    }
    let quote = line[quote_start..pos].to_string();
    let mut list = None;
    if let Some((kind, marker_len)) = parse_list_marker(&line[pos..]) {
        list = Some(ListMarker {
            kind,
            start: pos,
            end: pos + marker_len,
        });
        pos += marker_len;
    }
    if quote.is_empty() && list.is_none() {
        return None;
    }
    Some(LinePrefix {
        indent,
        quote,
        list,
        prefix_end: pos,
    })
}

fn parse_list_marker(rest: &str) -> Option<(ListKind, usize)> {
    let first = rest.chars().next()?;
    let first_len = first.len_utf8();
    if matches!(first, '-' | '*' | '+') {
        if !rest[first_len..].starts_with(' ') {
            return None;
        }
        let after_bullet = first_len + 1;
        if let Some(task_len) = parse_task_marker(&rest[after_bullet..]) {
            return Some((ListKind::Task { bullet: first }, after_bullet + task_len));
        }
        return Some((ListKind::Unordered(first), after_bullet));
    }
    if !first.is_ascii_digit() {
        return None;
    }
    let digit_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    let after_digits = &rest[digit_len..];
    let delimiter = after_digits.chars().next()?;
    if delimiter != '.' && delimiter != ')' {
        return None;
    }
    let delim_len = delimiter.len_utf8();
    if !after_digits[delim_len..].starts_with(' ') {
        return None;
    }
    let number: u64 = rest[..digit_len].parse().ok()?;
    Some((
        ListKind::Ordered { number, delimiter },
        digit_len + delim_len + 1,
    ))
}

fn parse_task_marker(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'[' || bytes[2] != b']' {
        return None;
    }
    if !matches!(bytes[1], b' ' | b'x' | b'X') {
        return None;
    }
    // A task marker must be followed by whitespace or end of line:
    // `- [ ]foo` is an ordinary bullet whose text starts with `[ ]`.
    match rest[3..].chars().next() {
        None => Some(3),
        Some(ch) if ch.is_whitespace() => Some(3 + ch.len_utf8()),
        Some(_) => None,
    }
}

fn next_marker(kind: &ListKind) -> String {
    match kind {
        ListKind::Unordered(bullet) => format!("{bullet} "),
        ListKind::Task { bullet } => format!("{bullet} [ ] "),
        ListKind::Ordered { number, delimiter } => {
            format!("{}{delimiter} ", number.saturating_add(1))
        }
    }
}

fn normalize_quote(quote: &str) -> String {
    if quote.is_empty() || quote.ends_with(' ') {
        quote.to_string()
    } else {
        format!("{quote} ")
    }
}

fn line_start(text: &str, offset: usize) -> usize {
    let clamped = snap_char_boundary(text, offset);
    text[..clamped].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, offset: usize) -> usize {
    let clamped = snap_char_boundary(text, offset);
    let ls = line_start(text, clamped);
    let raw_end = text[clamped..]
        .find('\n')
        .map(|i| clamped + i)
        .unwrap_or(text.len());
    if raw_end > ls && text.as_bytes()[raw_end - 1] == b'\r' {
        raw_end - 1
    } else {
        raw_end
    }
}

/// Byte bounds of the line starting at `pos`: `(content_end, next_line_start)`.
///
/// `content_end` excludes the line terminator (`\r\n` or `\n`) and
/// `next_line_start` points past it, so callers can both transform line
/// content and preserve the original separator bytes.
fn line_content_bounds(text: &str, pos: usize) -> (usize, usize) {
    match text[pos..].find('\n') {
        Some(i) => {
            let nl = pos + i;
            let content_end = if nl > pos && text.as_bytes()[nl - 1] == b'\r' {
                nl - 1
            } else {
                nl
            };
            (content_end, nl + 1)
        }
        None => (text.len(), text.len()),
    }
}

/// Byte length of the leading indent + blockquote prefix permitted before a
/// fenced code block marker (`^\s*(?:>\s*)*`).
fn fence_line_prefix_len(line: &str) -> usize {
    let mut pos = 0usize;
    while let Some(ch) = line[pos..].chars().next() {
        if ch.is_whitespace() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    loop {
        if line[pos..].starts_with('>') {
            pos += 1;
            while let Some(ch) = line[pos..].chars().next() {
                if ch.is_whitespace() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
        } else {
            break;
        }
    }
    pos
}

/// A fenced code block marker run (` ``` ` or `~~~`) together with the
/// indent/quote prefix it was written under; closing fences must reuse the
/// same prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FenceMarker {
    ch: char,
    count: usize,
    prefix: String,
}

fn parse_fence_marker_line(line: &str) -> Option<FenceMarker> {
    let prefix_len = fence_line_prefix_len(line);
    let rest = &line[prefix_len..];
    let ch = rest.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = rest.chars().take_while(|&c| c == ch).count();
    if count < 3 {
        return None;
    }
    let info = &rest[count..];
    if ch == '`' && info.contains('`') {
        return None;
    }
    Some(FenceMarker {
        ch,
        count,
        prefix: line[..prefix_len].to_string(),
    })
}

fn is_fence_close_for(line: &str, marker: &FenceMarker) -> bool {
    let prefix_len = fence_line_prefix_len(line);
    if line[..prefix_len] != marker.prefix {
        return false;
    }
    let rest = &line[prefix_len..];
    let count = rest.chars().take_while(|&c| c == marker.ch).count();
    count > 0 && count >= marker.count && rest[count..].trim().is_empty()
}

/// Fence state just before the line starting at `limit`: `Some` when that line
/// sits inside an open fence body or is its closing fence.
fn fence_open_before_line(text: &str, limit: usize) -> Option<FenceMarker> {
    let mut pos = 0usize;
    let mut open: Option<FenceMarker> = None;
    while pos < limit {
        let (content_end, next_start) = line_content_bounds(text, pos);
        let line = &text[pos..content_end];
        match &open {
            Some(marker) => {
                if is_fence_close_for(line, marker) {
                    open = None;
                }
            }
            None => {
                if let Some(marker) = parse_fence_marker_line(line) {
                    open = Some(marker);
                }
            }
        }
        if next_start <= pos {
            break;
        }
        pos = next_start;
    }
    open
}

/// True when `offset` sits in the body of a fenced code block (between its
/// opening and closing fence lines), so inline auto-pairing must stay off.
fn offset_inside_code_fence(text: &str, offset: usize) -> bool {
    let offset = offset.min(text.len());
    let mut pos = 0usize;
    let mut open: Option<FenceMarker> = None;
    loop {
        let (content_end, next_start) = line_content_bounds(text, pos);
        let line = &text[pos..content_end];
        // A final line without a trailing terminator still owns the byte offset
        // at `content_end`; `next_start == pos` must not fabricate an extra
        // ghost line inside the fence.
        let has_terminator = next_start > content_end;
        let contains = if has_terminator {
            offset >= pos && offset < next_start
        } else {
            offset >= pos && offset <= content_end
        };
        match &open {
            Some(marker) => {
                if is_fence_close_for(line, marker) {
                    if contains {
                        return false;
                    }
                    open = None;
                } else if contains {
                    return true;
                }
            }
            None => {
                if let Some(marker) = parse_fence_marker_line(line) {
                    if contains {
                        return false;
                    }
                    open = Some(marker);
                } else if contains {
                    return false;
                }
            }
        }
        if !has_terminator || next_start <= pos {
            return false;
        }
        pos = next_start;
    }
}

/// Line terminator to reuse for edits at the end of the line whose content
/// ends at `le`: the document's own CRLF/LF style.
fn preferred_line_ending(text: &str, le: usize) -> &'static str {
    if text[le..].starts_with("\r\n") {
        "\r\n"
    } else if text[le..].starts_with('\n') {
        "\n"
    } else if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn has_closing_fence_below(text: &str, le: usize, marker: &FenceMarker) -> bool {
    let mut pos = if text[le..].starts_with("\r\n") {
        le + 2
    } else if text[le..].starts_with('\n') {
        le + 1
    } else {
        return false;
    };
    let mut lines: Vec<&str> = Vec::new();
    loop {
        let (content_end, next_start) = line_content_bounds(text, pos);
        lines.push(&text[pos..content_end]);
        if next_start <= pos {
            break;
        }
        pos = next_start;
    }
    // Pair complete fence blocks below from the bottom up; a leftover bare
    // closing fence above all pairs is the only thing that means the opener
    // already has its own closing fence.
    let mut pending_close: Option<FenceMarker> = None;
    for line in lines.iter().rev() {
        let Some(parsed) = parse_fence_marker_line(line) else {
            continue;
        };
        match &pending_close {
            Some(close_marker) => {
                if parsed.ch == close_marker.ch
                    && parsed.count <= close_marker.count
                    && parsed.prefix == close_marker.prefix
                {
                    pending_close = None;
                }
            }
            None => {
                if is_fence_close_for(line, &parsed) {
                    pending_close = Some(parsed);
                }
            }
        }
    }
    match pending_close {
        Some(close_marker) => {
            close_marker.ch == marker.ch
                && close_marker.count >= marker.count
                && close_marker.prefix == marker.prefix
        }
        None => false,
    }
}

/// Enter at the end of a fence opener line (` ``` ` / ` ```bash `, with
/// optional indent or quote prefix) auto-closes the block when no matching
/// closing fence exists below, leaving the caret on the blank code line.
fn fence_enter(text: &str, ls: usize, caret: usize, line: &str, le: usize) -> Option<SmartEdit> {
    if caret != le {
        return None;
    }
    // A line inside an open fence body or on its closing fence is never a new
    // opener, even when it consists of nothing but backticks.
    if fence_open_before_line(text, ls).is_some() {
        return None;
    }
    let prefix_len = fence_line_prefix_len(line);
    let rest = &line[prefix_len..];
    let fence_len = rest.chars().take_while(|&c| c == '`').count();
    if fence_len < 3 {
        return None;
    }
    let info = &rest[fence_len..];
    if !info
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
    {
        return None;
    }
    let marker = FenceMarker {
        ch: '`',
        count: fence_len,
        prefix: line[..prefix_len].to_string(),
    };
    if has_closing_fence_below(text, le, &marker) {
        return None;
    }
    let prefix = &line[..prefix_len];
    let eol = preferred_line_ending(text, le);
    let mut inserted = String::with_capacity(eol.len() * 2 + prefix.len() * 2 + fence_len);
    inserted.push_str(eol);
    inserted.push_str(prefix);
    inserted.push_str(eol);
    inserted.push_str(prefix);
    for _ in 0..fence_len {
        inserted.push('`');
    }
    let caret_after = caret + eol.len() + prefix.len();
    Some(SmartEdit {
        op: EditOp::insert(caret, inserted),
        selection: Selection::collapsed(caret_after),
    })
}

/// Enter on a list/quote line: continue the marker, exit an empty item, or
/// auto-close a fenced code block opener.
pub fn smart_enter(text: &str, sel: Selection) -> Option<SmartEdit> {
    if !sel.is_collapsed() {
        return None;
    }
    let caret = snap_char_boundary(text, sel.head);
    let ls = line_start(text, caret);
    let le = line_end(text, caret);
    let line = &text[ls..le];
    if let Some(edit) = fence_enter(text, ls, caret, line, le) {
        return Some(edit);
    }
    let prefix = parse_line_prefix(line)?;
    let content_start = ls + prefix.prefix_end;
    if caret < content_start {
        return None;
    }
    let content = &line[prefix.prefix_end..];

    if content.trim().is_empty() {
        // Exit the block: drop the entire empty line content. When a list is
        // nested inside a quote, only drop the list marker so the quote
        // remains.
        if let Some(list) = &prefix.list
            && !prefix.quote.is_empty()
        {
            let range = ls + list.start..le;
            let new_caret = range.start;
            return Some(SmartEdit {
                op: EditOp::delete(range),
                selection: Selection::collapsed(new_caret),
            });
        }
        let range = ls..le;
        let new_caret = ls;
        return Some(SmartEdit {
            op: EditOp::delete(range),
            selection: Selection::collapsed(new_caret),
        });
    }

    let mut inserted = String::from("\n");
    inserted.push_str(&prefix.indent);
    inserted.push_str(&normalize_quote(&prefix.quote));
    if let Some(list) = &prefix.list {
        inserted.push_str(&next_marker(&list.kind));
    }
    let inserted_len = inserted.len();
    Some(SmartEdit {
        op: EditOp::insert(caret, inserted),
        selection: Selection::collapsed(caret + inserted_len),
    })
}

fn count_leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

fn transform_indent(line: &str, outdent: bool) -> (String, i32) {
    let Some(prefix) = parse_line_prefix(line) else {
        return (line.to_string(), 0);
    };
    // Only non-quote list lines are indented: inserting spaces before a quote
    // marker would break the blockquote.
    if prefix.list.is_none() || !prefix.quote.is_empty() {
        return (line.to_string(), 0);
    }
    if outdent {
        let removed = count_leading_spaces(line).min(2);
        if removed == 0 {
            return (line.to_string(), 0);
        }
        (line[removed..].to_string(), -(removed as i32))
    } else {
        (format!("  {line}"), 2)
    }
}

/// Tab/Shift+Tab on list items: add or remove two leading spaces on every
/// list line touched by the selection (works for multi-line selections).
pub fn smart_tab(text: &str, sel: Selection, outdent: bool) -> Option<SmartEdit> {
    let anchor = snap_char_boundary(text, sel.anchor);
    let head = snap_char_boundary(text, sel.head);
    let range_start = anchor.min(head);
    let range_end = anchor.max(head);
    let mut end_probe = range_end;
    if end_probe > range_start && end_probe > 0 && line_start(text, end_probe) == end_probe {
        // A selection ending at column 0 does not include that line.
        end_probe -= 1;
    }
    let first_ls = line_start(text, range_start);
    let last_le = line_end(text, end_probe);

    let mut lines: Vec<(usize, usize, String, i32)> = Vec::new();
    let mut separators: Vec<&str> = Vec::new();
    let mut pos = first_ls;
    loop {
        let (le, next) = line_content_bounds(text, pos);
        let (new_line, delta) = transform_indent(&text[pos..le], outdent);
        lines.push((pos, le, new_line, delta));
        if le >= last_le || next <= pos || next >= text.len() {
            break;
        }
        separators.push(&text[le..next]);
        pos = next;
    }
    if lines.iter().all(|(_, _, _, delta)| *delta == 0) {
        return None;
    }

    let span_start = lines[0].0;
    let span_end = lines[lines.len() - 1].1;
    let mut inserted = String::new();
    let mut new_starts = Vec::with_capacity(lines.len());
    for (idx, (_, _, new_line, _)) in lines.iter().enumerate() {
        if idx > 0 {
            inserted.push_str(separators[idx - 1]);
        }
        new_starts.push(inserted.len());
        inserted.push_str(new_line);
    }

    let map_offset = |offset: usize| -> usize {
        for (idx, (old_ls, old_le, _, delta)) in lines.iter().enumerate() {
            if offset <= *old_le {
                let rel = offset.saturating_sub(*old_ls);
                let new_rel = if *delta >= 0 {
                    rel + (*delta as usize)
                } else {
                    rel.saturating_sub((-*delta) as usize)
                };
                return span_start + new_starts[idx] + new_rel;
            }
        }
        span_start + inserted.len() + offset.saturating_sub(span_end)
    };

    let selection = Selection {
        anchor: map_offset(anchor),
        head: map_offset(head),
    };
    Some(SmartEdit {
        op: EditOp::replace(span_start..span_end, inserted),
        selection,
    })
}

fn pair_for_open(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        '*' => Some('*'),
        '“' => Some('”'),
        '‘' => Some('’'),
        '（' => Some('）'),
        '【' => Some('】'),
        '《' => Some('》'),
        '「' => Some('」'),
        _ => None,
    }
}

fn is_pair_closer(ch: char) -> bool {
    matches!(
        ch,
        ')' | ']' | '}' | '"' | '\'' | '`' | '*' | '”' | '’' | '）' | '】' | '》' | '」'
    )
}

/// Backspace on an empty list/quote prefix exits the block; Backspace between
/// an adjacent empty symbol pair deletes both characters.
pub fn smart_backspace(text: &str, sel: Selection) -> Option<SmartEdit> {
    if !sel.is_collapsed() {
        return None;
    }
    let caret = snap_char_boundary(text, sel.head);

    if let (Some(open), Some(close)) = (
        text[..caret].chars().next_back(),
        text[caret..].chars().next(),
    ) && pair_for_open(open) == Some(close)
    {
        // Only an exactly-two-long backtick run is an empty inline-code pair:
        // a longer fence run (` ``` `) deletes one character at a time so
        // backspacing never leaps over a character and leaves an orphan
        // backtick behind.
        let empty_backtick_pair = open != '`' || {
            let before = text[..caret]
                .bytes()
                .rev()
                .take_while(|b| *b == b'`')
                .count();
            let after = text[caret..].bytes().take_while(|b| *b == b'`').count();
            before == 1 && after == 1
        };
        if empty_backtick_pair {
            let start = caret - open.len_utf8();
            let end = caret + close.len_utf8();
            return Some(SmartEdit {
                op: EditOp::delete(start..end),
                selection: Selection::collapsed(start),
            });
        }
    }

    let ls = line_start(text, caret);
    let le = line_end(text, caret);
    let line = &text[ls..le];
    let prefix = parse_line_prefix(line)?;
    let content = &line[prefix.prefix_end..];
    if !content.trim().is_empty() || caret < ls || caret > le {
        return None;
    }
    if let Some(list) = &prefix.list
        && !prefix.quote.is_empty()
    {
        // Only exit the nested list when the caret is at or after the list
        // marker; a caret inside the quote prefix belongs to the quote.
        let list_start = ls + list.start;
        if caret < list_start {
            return None;
        }
        let range = list_start..le;
        let new_caret = range.start;
        return Some(SmartEdit {
            op: EditOp::delete(range),
            selection: Selection::collapsed(new_caret),
        });
    }
    Some(SmartEdit {
        op: EditOp::delete(ls..le),
        selection: Selection::collapsed(ls),
    })
}

/// Backtick-specific pairing. A run of consecutive backticks must never grow
/// past what the user actually typed (typing the third backtick of a fence
/// must not append a fourth), and backticks inside a fenced code block are
/// always inserted verbatim so code never gets inline-code pairs.
fn auto_pair_backtick(text: &str, caret: usize) -> Option<SmartEdit> {
    if offset_inside_code_fence(text, caret) {
        return None;
    }
    let run_before = text[..caret]
        .bytes()
        .rev()
        .take_while(|b| *b == b'`')
        .count();
    if text[caret..].starts_with('`') {
        // Step over an auto-inserted or already written closing backtick
        // instead of doubling it: `` `|` `` -> `` ``| `` and the third
        // backtick of `` ``|` `` absorbs the stray closer -> `` ```| ``.
        return Some(SmartEdit {
            op: EditOp::insert(caret, ""),
            selection: Selection::collapsed(caret + 1),
        });
    }
    if run_before >= 1 {
        // Continuing a backtick run: type exactly one backtick (default path).
        return None;
    }
    // First backtick of a run opens an inline-code pair: `` `|` ``.
    Some(SmartEdit {
        op: EditOp::insert(caret, "``"),
        selection: Selection::collapsed(caret + 1),
    })
}

/// Auto-pair a typed opening symbol: wrap the selection, insert an empty pair
/// with the caret between, or skip over an already-present closing symbol.
pub fn auto_pair_char(text: &str, sel: Selection, ch: char) -> Option<SmartEdit> {
    let anchor = snap_char_boundary(text, sel.anchor);
    let head = snap_char_boundary(text, sel.head);
    if anchor != head {
        let close = pair_for_open(ch)?;
        let range = anchor.min(head)..anchor.max(head);
        let selected = &text[range.clone()];
        let mut inserted = String::with_capacity(selected.len() + ch.len_utf8() + close.len_utf8());
        inserted.push(ch);
        inserted.push_str(selected);
        inserted.push(close);
        let inner_start = range.start + ch.len_utf8();
        let inner_end = inner_start + selected.len();
        let selection = if anchor < head {
            Selection {
                anchor: inner_start,
                head: inner_end,
            }
        } else {
            Selection {
                anchor: inner_end,
                head: inner_start,
            }
        };
        return Some(SmartEdit {
            op: EditOp::replace(range, inserted),
            selection,
        });
    }

    let caret = head;
    if ch == '`' {
        return auto_pair_backtick(text, caret);
    }
    let next = text[caret..].chars().next();
    if is_pair_closer(ch) && next == Some(ch) {
        return Some(SmartEdit {
            op: EditOp::insert(caret, ""),
            selection: Selection::collapsed(caret + ch.len_utf8()),
        });
    }
    // An apostrophe right after a word character is a contraction, not an
    // opening quote to be paired (`don'` must not become `don''`).
    if ch == '\''
        && text[..caret]
            .chars()
            .next_back()
            .is_some_and(|prev| prev.is_alphanumeric())
    {
        return None;
    }
    let close = pair_for_open(ch)?;
    let mut inserted = String::with_capacity(ch.len_utf8() + close.len_utf8());
    inserted.push(ch);
    inserted.push(close);
    let caret_after = caret + ch.len_utf8();
    Some(SmartEdit {
        op: EditOp::insert(caret, inserted),
        selection: Selection::collapsed(caret_after),
    })
}
