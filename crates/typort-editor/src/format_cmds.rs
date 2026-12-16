//! Plan Markdown edits from the buffer and AST, without depending on GPUI.

use std::{borrow::Cow, ops::Range};

use typort_core::{
    BlockKind, DocumentAst, EditOp, InlineKind, InlineSpan, Selection, SmartEdit, TextBuffer,
};

use crate::view::EditorState;

struct MarkerEdit<'a> {
    range: Range<usize>,
    replacement: Cow<'a, str>,
    // A caret at an inserted opener moves inside; at a closer it stays inside.
    advance_at_start: bool,
}

impl<'a> MarkerEdit<'a> {
    fn new(range: Range<usize>, replacement: impl Into<Cow<'a, str>>) -> Self {
        Self {
            range,
            replacement: replacement.into(),
            advance_at_start: true,
        }
    }

    fn remove_span(span: &InlineSpan) -> [Self; 2] {
        [
            Self::new(span.range.start..span.content_range.start, ""),
            Self::new(span.content_range.end..span.range.end, ""),
        ]
    }
}

fn replacement(range: Range<usize>, text: impl Into<String>, selection: Selection) -> SmartEdit {
    SmartEdit {
        op: EditOp::replace(range, text),
        selection,
    }
}

/// Combine sorted, disjoint marker edits into one undoable replacement.
/// Copy the gaps verbatim (including line endings) and remap both endpoints.
fn rewrite(text: &str, selection: Selection, edits: &[MarkerEdit<'_>]) -> Option<SmartEdit> {
    let start = edits.first()?.range.start;
    let end = edits.last()?.range.end;
    let mut inserted = String::new();
    let mut cursor = start;
    for edit in edits {
        inserted.push_str(&text[cursor..edit.range.start]);
        inserted.push_str(&edit.replacement);
        cursor = edit.range.end;
    }
    let map = |offset| {
        let (mut old_end, mut new_end) = (0, 0);
        for edit in edits {
            let new_start = new_end + edit.range.start - old_end;
            if offset < edit.range.start || (offset == edit.range.start && !edit.advance_at_start) {
                break;
            }
            new_end = new_start + edit.replacement.len();
            old_end = edit.range.end;
            if offset < old_end {
                return new_end;
            }
        }
        new_end + offset - old_end
    };
    Some(replacement(
        start..end,
        inserted,
        Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        },
    ))
}

fn selected_lines(
    buffer: &TextBuffer,
    selection: Selection,
) -> impl Iterator<Item = Range<usize>> + '_ {
    let range = selection.range();
    let start = buffer.byte_to_line(range.start);
    let mut end = buffer.byte_to_line(range.end);
    // The upper endpoint is exclusive when it lands at the next line start.
    if end > start && buffer.line_range(end).start == range.end {
        end -= 1;
    }
    (start..=end).map(|line| buffer.line_range(line))
}

fn inlines(ast: &DocumentAst) -> impl Iterator<Item = &InlineSpan> {
    ast.blocks.iter().flat_map(|block| &block.inlines)
}

fn enclosing_span<'a>(
    ast: &'a DocumentAst,
    range: &Range<usize>,
    matches: impl Fn(&InlineKind) -> bool,
) -> Option<&'a InlineSpan> {
    inlines(ast).find(|span| {
        matches(&span.kind) && span.range.start <= range.start && range.end <= span.range.end
    })
}

fn toggle_inline(
    text: &str,
    buffer: &TextBuffer,
    ast: &DocumentAst,
    kind: InlineKind,
    marker: &str,
) -> Option<SmartEdit> {
    let selection = buffer.selection();
    let range = selection.range();
    if range.is_empty() {
        if let Some(span) = enclosing_span(ast, &range, |existing| *existing == kind) {
            return rewrite(text, selection, &MarkerEdit::remove_span(span));
        }
        let head = range.start;
        let (before, after) = text.split_at(head);
        let ambiguous_italic =
            kind == InlineKind::Italic && (before.ends_with("**") || after.starts_with("**"));
        if before.ends_with(marker) && after.starts_with(marker) && !ambiguous_italic {
            let start = head - marker.len();
            return Some(replacement(
                start..head + marker.len(),
                "",
                Selection::collapsed(start),
            ));
        }
        return Some(replacement(
            range,
            marker.repeat(2),
            Selection::collapsed(head + marker.len()),
        ));
    }

    // Typort parses inline syntax per line: wrap each selected fragment, not
    // the line endings. For a mixed selection, keep spans already formatted.
    let fragments: Vec<_> = selected_lines(buffer, selection)
        .map(|line| line.start.max(range.start)..line.end.min(range.end))
        .filter(|part| !part.is_empty())
        .map(|part| {
            let span = enclosing_span(ast, &part, |existing| *existing == kind);
            (part, span)
        })
        .collect();
    let remove = fragments.iter().all(|(_, span)| span.is_some());
    let mut edits = Vec::new();
    for (part, span) in fragments {
        if let Some(span) = span {
            if remove {
                edits.extend(MarkerEdit::remove_span(span));
            }
        } else {
            let selected = &text[part.clone()];
            let delimiter = if kind == InlineKind::InlineCode && selected.contains('`') {
                Cow::Owned("`".repeat(longest_backtick_run(selected) + 1))
            } else {
                Cow::Borrowed(marker)
            };
            edits.push(MarkerEdit::new(part.start..part.start, delimiter.clone()));
            edits.push(MarkerEdit {
                range: part.end..part.end,
                replacement: delimiter,
                advance_at_start: false,
            });
        }
    }
    rewrite(text, selection, &edits)
}

fn longest_backtick_run(text: &str) -> usize {
    text.split(|ch: char| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
}

fn insert_link(text: &str, selection: Selection) -> SmartEdit {
    let range = selection.range();
    let label = &text[range.clone()];
    let url = "https://";
    let start = range.start + label.len() + 3;
    replacement(
        range,
        format!("[{label}]({url})"),
        Selection {
            anchor: start,
            head: start + url.len(),
        },
    )
}

fn word_at(text: &str, caret: usize) -> Range<usize> {
    let word_char = |ch: char| ch.is_alphanumeric() || ch == '_';
    let left: usize = text[..caret]
        .chars()
        .rev()
        .take_while(|&ch| word_char(ch))
        .map(char::len_utf8)
        .sum();
    let right: usize = text[caret..]
        .chars()
        .take_while(|&ch| word_char(ch))
        .map(char::len_utf8)
        .sum();
    caret - left..caret + right
}

fn clear_format(text: &str, ast: &DocumentAst, selection: Selection) -> Option<SmartEdit> {
    let range = if selection.is_collapsed() {
        word_at(text, selection.head)
    } else {
        selection.range()
    };
    let edits: Vec<_> = inlines(ast)
        .filter(|span| {
            if range.is_empty() {
                span.content_range.start <= range.start && range.end <= span.content_range.end
            } else if selection.is_collapsed() {
                span.content_range.start < range.end && range.start < span.content_range.end
            } else {
                span.range.start < range.end && range.start < span.range.end
            }
        })
        .flat_map(MarkerEdit::remove_span)
        .collect();
    rewrite(text, selection, &edits)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LinePrefix {
    Quote,
    Bullet,
    Ordered,
    Task,
}

impl LinePrefix {
    fn marker(self) -> &'static str {
        match self {
            Self::Quote => "> ",
            Self::Bullet => "- ",
            Self::Ordered => "1. ",
            Self::Task => "- [ ] ",
        }
    }
}

fn block_at_line(ast: &DocumentAst, line_start: usize) -> Option<&BlockKind> {
    let index = ast
        .blocks
        .binary_search_by_key(&line_start, |block| block.range.start)
        .ok()?;
    Some(&ast.blocks[index].kind)
}

fn prefix_at_line(ast: &DocumentAst, line_start: usize) -> Option<(LinePrefix, usize)> {
    match block_at_line(ast, line_start)? {
        BlockKind::BlockQuote { marker_range, .. } => Some((LinePrefix::Quote, marker_range.end)),
        BlockKind::ListItem {
            task,
            ordered,
            marker_range,
            ..
        } => {
            let kind = if task.is_some() {
                LinePrefix::Task
            } else if *ordered {
                LinePrefix::Ordered
            } else {
                LinePrefix::Bullet
            };
            Some((kind, marker_range.end))
        }
        _ => None,
    }
}

fn toggle_prefix(
    text: &str,
    buffer: &TextBuffer,
    ast: &DocumentAst,
    kind: LinePrefix,
) -> Option<SmartEdit> {
    let selection = buffer.selection();
    let lines: Vec<_> = selected_lines(buffer, selection)
        .map(|line| {
            let prefix = prefix_at_line(ast, line.start);
            let content = &text[line.clone()];
            let marker_start = line.end - content.trim_start_matches([' ', '\t']).len();
            (line.start, marker_start, prefix)
        })
        .collect();
    let remove = lines
        .iter()
        .all(|(_, _, prefix)| prefix.is_some_and(|(existing, _)| existing == kind));
    let edits: Vec<_> = lines
        .into_iter()
        .filter_map(|(line_start, start, prefix)| {
            let (same_kind, end) =
                prefix.map_or((false, start), |(existing, end)| (existing == kind, end));
            if remove {
                Some(MarkerEdit::new(start..end, ""))
            } else if same_kind {
                None
            } else if kind == LinePrefix::Quote
                && (start - line_start > 3 || text[line_start..start].contains('\t'))
            {
                // A quote only parses after up to three spaces, so keep
                // deeper indentation as part of its body instead.
                Some(MarkerEdit::new(
                    line_start..end,
                    format!("{}{}", kind.marker(), &text[line_start..start]),
                ))
            } else {
                Some(MarkerEdit::new(start..end, kind.marker()))
            }
        })
        .collect();
    rewrite(text, selection, &edits)
}

fn change_heading(
    text: &str,
    buffer: &TextBuffer,
    ast: &DocumentAst,
    level: Option<u8>,
) -> Option<SmartEdit> {
    let selection = buffer.selection();
    let start = buffer.line_range(buffer.byte_to_line(selection.head)).start;
    let range = match block_at_line(ast, start) {
        Some(BlockKind::Heading { marker_range, .. }) => marker_range.clone(),
        _ if level.is_some() => start..start,
        _ => return None,
    };
    let marker = level.map_or_else(String::new, |level| {
        format!("{} ", "#".repeat(usize::from(level.clamp(1, 6))))
    });
    rewrite(text, selection, &[MarkerEdit::new(range, &marker)])
}

fn line_ending(text: &str, buffer: &TextBuffer, line: usize) -> &'static str {
    let range = buffer.line_range(line);
    match text.as_bytes().get(range.end..) {
        Some([b'\r', b'\n', ..]) => "\r\n",
        Some([b'\n', ..]) => "\n",
        Some([b'\r', ..]) => "\r",
        _ => match text
            .find(['\r', '\n'])
            .map(|start| &text.as_bytes()[start..])
        {
            Some([b'\r', b'\n', ..]) => "\r\n",
            Some([b'\r', ..]) => "\r",
            _ => "\n",
        },
    }
}

fn insert_code_block(text: &str, buffer: &TextBuffer) -> SmartEdit {
    let selection = buffer.selection();
    let mut range = selection.range();
    let line = buffer.byte_to_line(range.start);
    let line_range = buffer.line_range(line);
    let nl = line_ending(text, buffer, line);
    if range.is_empty() {
        range = line_range.clone();
    } else {
        // Keep an already-selected trailing line ending after the closing
        // fence. Never split a CRLF, even with a caret between its bytes.
        let bytes = text.as_bytes();
        if range.start > 0 && bytes.get(range.start - 1..range.start + 1) == Some(b"\r\n") {
            range.start -= 1;
        }
        if range.end > 0 && bytes.get(range.end - 1..range.end + 1) == Some(b"\r\n") {
            range.end += 1;
        }
        let selected = &text[range.clone()];
        let trimmed = selected
            .strip_suffix("\r\n")
            .or_else(|| selected.strip_suffix(['\r', '\n']));
        if let Some(trimmed) = trimmed {
            range.end = range.start + trimmed.len();
        }
    }
    let body = &text[range.clone()];
    let longest_run = body
        .split(['\r', '\n'])
        .map(|line| {
            line.trim_start_matches(' ')
                .bytes()
                .take_while(|&byte| byte == b'`')
                .count()
        })
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(3.max(longest_run + 1));
    let leading = if range.start > line_range.start {
        nl
    } else {
        ""
    };
    let trailing = if range.end < text.len() && !text[range.end..].starts_with(['\r', '\n']) {
        nl
    } else {
        ""
    };
    let caret = range.start + leading.len() + fence.len() + nl.len();
    replacement(
        range,
        format!("{leading}{fence}{nl}{body}{nl}{fence}{trailing}"),
        Selection::collapsed(caret),
    )
}

fn insert_hr(text: &str, buffer: &TextBuffer) -> SmartEdit {
    let line = buffer.byte_to_line(buffer.selection().head);
    let range = buffer.line_range(line);
    let nl = line_ending(text, buffer, line);
    let (range, leading) = if text[range.clone()].trim().is_empty() {
        (range, "")
    } else {
        (range.end..range.end, nl)
    };
    let (trailing, existing) = if range.end < text.len() {
        ("", nl.len())
    } else {
        (nl, 0)
    };
    let inserted = format!("{leading}---{trailing}");
    let caret = range.start + inserted.len() + existing;
    replacement(range, inserted, Selection::collapsed(caret))
}

impl EditorState {
    fn format_inline(&mut self, kind: InlineKind, marker: &str) {
        if let Some(edit) = toggle_inline(self.text(), self.buffer(), self.ast(), kind, marker) {
            self.apply_smart_edit(edit);
        }
    }

    pub fn toggle_bold(&mut self) {
        self.format_inline(InlineKind::Bold, "**");
    }
    pub fn toggle_italic(&mut self) {
        self.format_inline(InlineKind::Italic, "*");
    }
    pub fn toggle_strikethrough(&mut self) {
        self.format_inline(InlineKind::Strikethrough, "~~");
    }
    pub fn toggle_inline_code(&mut self) {
        self.format_inline(InlineKind::InlineCode, "`");
    }

    pub fn insert_link(&mut self) {
        let selection = self.selection();
        let text = self.text();
        let edit = if let Some(span) = enclosing_span(self.ast(), &selection.range(), |kind| {
            matches!(kind, InlineKind::Link { .. })
        }) {
            rewrite(text, selection, &MarkerEdit::remove_span(span)).expect("link has delimiters")
        } else {
            insert_link(text, selection)
        };
        self.apply_smart_edit(edit);
    }

    pub fn clear_format(&mut self) {
        if let Some(edit) = clear_format(self.text(), self.ast(), self.selection()) {
            self.apply_smart_edit(edit);
        }
    }

    fn format_heading(&mut self, level: Option<u8>) {
        if let Some(edit) = change_heading(self.text(), self.buffer(), self.ast(), level) {
            self.apply_smart_edit(edit);
        }
    }

    pub fn set_heading(&mut self, level: u8) {
        self.format_heading(Some(level));
    }
    pub fn set_paragraph(&mut self) {
        self.format_heading(None);
    }

    fn format_line(&mut self, kind: LinePrefix) {
        if let Some(edit) = toggle_prefix(self.text(), self.buffer(), self.ast(), kind) {
            self.apply_smart_edit(edit);
        }
    }

    pub fn insert_quote(&mut self) {
        self.format_line(LinePrefix::Quote);
    }
    pub fn insert_bullet_list(&mut self) {
        self.format_line(LinePrefix::Bullet);
    }
    pub fn insert_ordered_list(&mut self) {
        self.format_line(LinePrefix::Ordered);
    }
    pub fn insert_task_list(&mut self) {
        self.format_line(LinePrefix::Task);
    }

    pub fn insert_code_block(&mut self) {
        self.apply_smart_edit(insert_code_block(self.text(), self.buffer()));
    }

    pub fn insert_hr(&mut self) {
        self.apply_smart_edit(insert_hr(self.text(), self.buffer()));
    }
}
