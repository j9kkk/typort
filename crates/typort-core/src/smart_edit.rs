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
    let mut len = 3;
    if bytes.get(3) == Some(&b' ') {
        len = 4;
    }
    Some(len)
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
    let clamped = offset.min(text.len());
    text[..clamped].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, offset: usize) -> usize {
    let clamped = offset.min(text.len());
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

/// Enter on a list/quote line: continue the marker, or exit the block when the
/// current list/quote item has no content.
pub fn smart_enter(text: &str, sel: Selection) -> Option<SmartEdit> {
    if !sel.is_collapsed() {
        return None;
    }
    let caret = sel.head.min(text.len());
    let ls = line_start(text, caret);
    let le = line_end(text, caret);
    let line = &text[ls..le];
    let prefix = parse_line_prefix(line)?;
    let content_start = ls + prefix.prefix_end;
    if caret < content_start {
        return None;
    }
    let content = &line[prefix.prefix_end..];

    if content.trim().is_empty() {
        // Exit the block: drop the list marker (leaving quote/indent when the
        // list is nested in a quote), otherwise drop the whole prefix.
        if let Some(list) = &prefix.list
            && !prefix.quote.is_empty()
        {
            let range = ls + list.start..ls + list.end;
            let new_caret = range.start;
            return Some(SmartEdit {
                op: EditOp::delete(range),
                selection: Selection::collapsed(new_caret),
            });
        }
        let range = ls..ls + prefix.prefix_end;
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

fn is_list_line(line: &str) -> bool {
    parse_line_prefix(line).is_some_and(|prefix| prefix.list.is_some())
}

fn transform_indent(line: &str, outdent: bool) -> (String, i32) {
    if !is_list_line(line) {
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
    let range = sel.range();
    let mut end_probe = range.end.min(text.len());
    if end_probe > range.start && end_probe > 0 && line_start(text, end_probe) == end_probe {
        // A selection ending at column 0 does not include that line.
        end_probe -= 1;
    }
    let first_ls = line_start(text, range.start.min(text.len()));
    let last_le = line_end(text, end_probe);

    let mut lines: Vec<(usize, usize, String, i32)> = Vec::new();
    let mut pos = first_ls;
    loop {
        let le = line_end(text, pos);
        let (new_line, delta) = transform_indent(&text[pos..le], outdent);
        lines.push((pos, le, new_line, delta));
        if le >= last_le || le >= text.len() {
            break;
        }
        pos = le + 1;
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
            inserted.push('\n');
        }
        new_starts.push(inserted.len());
        inserted.push_str(new_line);
    }

    let map_offset = |offset: usize| -> usize {
        let offset = offset.min(text.len());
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
        anchor: map_offset(sel.anchor),
        head: map_offset(sel.head),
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
    let caret = sel.head.min(text.len());

    if let (Some(open), Some(close)) = (
        text[..caret].chars().next_back(),
        text[caret..].chars().next(),
    ) && pair_for_open(open) == Some(close)
    {
        let start = caret - open.len_utf8();
        let end = caret + close.len_utf8();
        return Some(SmartEdit {
            op: EditOp::delete(start..end),
            selection: Selection::collapsed(start),
        });
    }

    let ls = line_start(text, caret);
    let le = line_end(text, caret);
    let line = &text[ls..le];
    let prefix = parse_line_prefix(line)?;
    let prefix_end = ls + prefix.prefix_end;
    let content = &line[prefix.prefix_end..];
    if !content.trim().is_empty() || caret < ls || caret > prefix_end {
        return None;
    }
    if let Some(list) = &prefix.list
        && !prefix.quote.is_empty()
    {
        let range = ls + list.start..ls + list.end;
        let new_caret = range.start;
        return Some(SmartEdit {
            op: EditOp::delete(range),
            selection: Selection::collapsed(new_caret),
        });
    }
    Some(SmartEdit {
        op: EditOp::delete(ls..prefix_end),
        selection: Selection::collapsed(ls),
    })
}

/// Auto-pair a typed opening symbol: wrap the selection, insert an empty pair
/// with the caret between, or skip over an already-present closing symbol.
pub fn auto_pair_char(text: &str, sel: Selection, ch: char) -> Option<SmartEdit> {
    if !sel.is_collapsed() {
        let close = pair_for_open(ch)?;
        let range = sel.range();
        let selected = &text[range.clone()];
        let mut inserted = String::with_capacity(selected.len() + ch.len_utf8() + close.len_utf8());
        inserted.push(ch);
        inserted.push_str(selected);
        inserted.push(close);
        let inner_start = range.start + ch.len_utf8();
        let inner_end = inner_start + selected.len();
        let selection = if sel.anchor <= sel.head {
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

    let caret = sel.head.min(text.len());
    let next = text[caret..].chars().next();
    if is_pair_closer(ch) && next == Some(ch) {
        return Some(SmartEdit {
            op: EditOp::insert(caret, ""),
            selection: Selection::collapsed(caret + ch.len_utf8()),
        });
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
