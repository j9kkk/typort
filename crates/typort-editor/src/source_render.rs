//! Source-mode row rendering: raw Markdown with line numbers and syntax
//! coloring driven by `ThemeTokens`.
//!
//! A source row maps one buffer line to one logical [`VisualLine`] and carries
//! its line-number [`RowGutter`]. [`crate::wrapped_text::RowElement`] soft
//! wraps the text against the row width minus gutter, paddings and border;
//! wrapped continuation lines keep the gutter blank and the first visual line
//! shows the original line number.

use std::ops::Range;

use typort_core::{BlockKind, InlineKind, SearchMatch, StyleKind};
use typort_theme::ThemeTokens;

use crate::block_render::{
    RowGutter, RowVisual, SearchHighlights, TextStyle, VisualLine, assemble_spans,
    syntax_class_color,
};
use crate::highlight::highlight_code;
use crate::view::EditorState;

/// Map document search matches into one Source-mode line's local byte space.
pub fn search_highlights_for_source_line(
    line_range: &Range<typort_core::ByteOffset>,
    matches: &[SearchMatch],
    active_index: Option<usize>,
) -> SearchHighlights {
    let mut highlights = SearchHighlights::default();
    for (index, hit) in matches.iter().enumerate() {
        let start = hit.range.start.max(line_range.start);
        let end = hit.range.end.min(line_range.end);
        if end <= start {
            continue;
        }
        let range = start - line_range.start..end - line_range.start;
        if active_index == Some(index) {
            highlights.active = Some(range.clone());
        }
        highlights.matches.push(range);
    }
    highlights
}

/// Build the source-mode visual for one document line.
///
/// The returned line's [`VisualLine::range`] is `0..line_len` in the row's
/// local display space (source rows map one-to-one to buffer lines).
pub fn build_source_row_visual(
    state: &EditorState,
    line_idx: usize,
    theme: &ThemeTokens,
) -> RowVisual {
    let buffer = state.buffer();
    let line_idx = line_idx.min(buffer.len_lines().saturating_sub(1));
    let lr = buffer.line_range(line_idx);
    // Defensive slicing: a stale line range or a non-boundary offset must
    // degrade to empty text rather than panicking inside the render pass.
    let text = state.text().get(lr.clone()).unwrap_or("");
    let line_len = text.len();
    let typo = &theme.typography;

    let base = source_plain_style(theme);
    let mut overlays: Vec<(Range<usize>, TextStyle)> = Vec::new();

    let push_abs = |overlays: &mut Vec<(Range<usize>, TextStyle)>,
                    abs: Range<typort_core::ByteOffset>,
                    style: TextStyle| {
        let start = abs.start.max(lr.start);
        let end = abs.end.min(lr.end);
        if end > start {
            overlays.push((start - lr.start..end - lr.start, style));
        }
    };

    for block in &state.ast().blocks {
        if block.range.start > lr.end || block.range.end < lr.start {
            continue;
        }
        match &block.kind {
            BlockKind::Heading { marker_range, .. } => {
                push_abs(&mut overlays, marker_range.clone(), marker_style(theme));
            }
            BlockKind::BlockQuote { marker_range, .. } => {
                push_abs(&mut overlays, marker_range.clone(), marker_style(theme));
            }
            BlockKind::ListItem { marker_range, .. } => {
                push_abs(&mut overlays, marker_range.clone(), marker_style(theme));
            }
            BlockKind::CodeFence {
                language,
                open_fence_range,
                content_range,
                close_fence_range,
            } => {
                push_abs(&mut overlays, open_fence_range.clone(), marker_style(theme));
                if let Some(close) = close_fence_range {
                    push_abs(&mut overlays, close.clone(), marker_style(theme));
                }
                if content_range.end > content_range.start
                    && lr.end > content_range.start
                    && lr.start < content_range.end
                {
                    let code = state.text().get(content_range.clone()).unwrap_or("");
                    let spans = highlight_code(code, language.as_deref());
                    let line_in_content = lr.start.max(content_range.start) - content_range.start;
                    for span in spans.iter() {
                        let line_end_in_content =
                            lr.end.min(content_range.end) - content_range.start;
                        let start = span.range.start.max(line_in_content);
                        let end = span.range.end.min(line_end_in_content);
                        if end > start {
                            let abs_start = content_range.start + start;
                            let abs_end = content_range.start + end;
                            let mut style = base.clone();
                            style.color = syntax_class_color(span.class, theme);
                            overlays.push((abs_start - lr.start..abs_end - lr.start, style));
                        }
                    }
                }
            }
            BlockKind::ThematicBreak => {
                push_abs(&mut overlays, block.range.clone(), marker_style(theme));
            }
            BlockKind::Paragraph | BlockKind::Blank => {}
        }

        for span in &block.inlines {
            if span.range.end <= lr.start || span.range.start >= lr.end {
                continue;
            }
            let marker = marker_style(theme);
            push_abs(
                &mut overlays,
                span.range.start..span.content_range.start,
                marker.clone(),
            );
            push_abs(
                &mut overlays,
                span.content_range.end..span.range.end,
                marker,
            );
            let content_style = inline_style(&span.kind, theme);
            push_abs(&mut overlays, span.content_range.clone(), content_style);
        }
    }

    let spans = assemble_spans(line_len, &base, &overlays, true);
    let line = VisualLine {
        text: text.to_owned(),
        range: 0..line_len,
        font_size: typo.font_size_code,
        line_height: typo.line_height_code,
        spans,
    };

    let total_lines = buffer.len_lines().max(1);
    let digits = total_lines.to_string().len().max(1);
    let gutter = RowGutter {
        label: (line_idx + 1).to_string(),
        width: source_gutter_width(digits, theme),
        padding_right: theme.spacing.sm,
        font_size: typo.font_size_code,
        line_height: typo.font_size_code * typo.line_height_code,
        color: theme.text_tertiary,
    };

    RowVisual {
        lines: vec![line],
        gutter: Some(gutter),
        ..RowVisual::default()
    }
}

/// Width of the Source-mode line-number gutter for `digits`-digit labels.
///
/// The row's text wrap width is `row_width - gutter.width` (see
/// [`crate::wrapped_text::text_wrap_width`]), so a 1000-line document's text
/// never overlaps its line numbers or clips on the right edge.
pub fn source_gutter_width(digits: usize, theme: &ThemeTokens) -> f32 {
    theme.typography.font_size_code * 0.62 * digits.max(1) as f32 + theme.spacing.sm
}

fn source_plain_style(theme: &ThemeTokens) -> TextStyle {
    crate::block_render::source_text_style(
        theme.text_primary,
        theme.typography.font_weight_regular,
        false,
        false,
        true,
        None,
    )
}

fn marker_style(theme: &ThemeTokens) -> TextStyle {
    TextStyle::from_kind(StyleKind::SyntaxMarker, theme)
}

fn inline_style(kind: &InlineKind, theme: &ThemeTokens) -> TextStyle {
    let style = match kind {
        InlineKind::Bold => StyleKind::Bold,
        InlineKind::Italic => StyleKind::Italic,
        InlineKind::Strikethrough => StyleKind::Strikethrough,
        InlineKind::InlineCode => StyleKind::InlineCode,
        InlineKind::Link { .. } => StyleKind::Link,
    };
    TextStyle::from_kind(style, theme)
}
