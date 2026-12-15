//! Active-Token Concealment projection and bidirectional offset mapping.
//!
//! Each parsed [`BlockNode`] is projected into the text actually handed to the
//! renderer (`display_text`), semantic `style_runs` and an [`OffsetMap`] that
//! maps byte offsets between the Rope buffer and the display string in both
//! directions. Syntax tokens fold when the selection is outside them and
//! expand when the caret/selection touches them (boundaries inclusive).

use std::ops::Range;

use crate::buffer::{ByteOffset, Selection};
use crate::parser::{BlockKind, BlockNode, DocumentAst, InlineKind, InlineSpan};

/// Semantic style attached to a display byte run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleKind {
    Plain,
    /// Exposed Markdown syntax token (`# `, `**`, `[`, `](url)` ...).
    SyntaxMarker,
    Heading(u8),
    Quote,
    ListMarker,
    Bold,
    Italic,
    Strikethrough,
    InlineCode,
    Link,
    Code,
    Language,
    ThematicBreak,
}

/// A styled byte range relative to `ProjectedBlock::display_text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledRun {
    pub range: Range<usize>,
    pub style: StyleKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MapPoint {
    buffer: usize,
    display: usize,
}

/// Bidirectional mapping between buffer byte offsets (absolute in document)
/// and display byte offsets (relative to one block's `display_text`).
///
/// All mapped offsets land on UTF-8 character boundaries in both directions:
/// offsets inside a multi-byte character snap down to that character's start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffsetMap {
    block_range: Range<ByteOffset>,
    display_len: usize,
    points: Vec<MapPoint>,
}

impl OffsetMap {
    fn new(block_range: Range<ByteOffset>, display_len: usize, points: Vec<MapPoint>) -> Self {
        Self {
            block_range,
            display_len,
            points,
        }
    }

    /// Buffer range covered by this map.
    pub fn block_range(&self) -> Range<ByteOffset> {
        self.block_range.clone()
    }

    /// Length in bytes of the block's display text.
    pub fn display_len(&self) -> usize {
        self.display_len
    }

    /// Map an absolute buffer byte offset to a display byte offset.
    pub fn buffer_to_display(&self, offset: ByteOffset) -> usize {
        if offset <= self.block_range.start {
            return 0;
        }
        if offset >= self.block_range.end {
            return self.display_len;
        }
        let idx = self.points.partition_point(|p| p.buffer <= offset);
        if idx == 0 {
            0
        } else {
            self.points[idx - 1].display.min(self.display_len)
        }
    }

    /// Map a display byte offset back to an absolute buffer byte offset.
    ///
    /// Offsets inside a UTF-8 character or a collapsed token snap to a safe
    /// character boundary (never inside a multi-byte sequence).
    pub fn display_to_buffer(&self, offset: usize) -> ByteOffset {
        let clamped = offset.min(self.display_len);
        let idx = self.points.partition_point(|p| p.display <= clamped);
        if idx == 0 {
            self.block_range.start
        } else {
            self.points[idx - 1]
                .buffer
                .clamp(self.block_range.start, self.block_range.end)
        }
    }
}

/// Result of projecting one block for the current selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedBlock {
    pub block_id: u64,
    pub block_range: Range<ByteOffset>,
    pub display_text: String,
    pub style_runs: Vec<StyledRun>,
    pub offset_map: OffsetMap,
    /// True when block-level syntax (heading/quote/list/code fence) is exposed.
    pub reveal_syntax: bool,
}

struct Builder<'a> {
    text: &'a str,
    block_range: Range<ByteOffset>,
    display: String,
    runs: Vec<StyledRun>,
    points: Vec<MapPoint>,
}

impl<'a> Builder<'a> {
    fn new(text: &'a str, block_range: Range<ByteOffset>) -> Self {
        let points = vec![MapPoint {
            buffer: block_range.start,
            display: 0,
        }];
        Self {
            text,
            block_range,
            display: String::new(),
            runs: Vec::new(),
            points,
        }
    }

    fn add_point(&mut self, buffer: usize, display: usize) {
        if let Some(last) = self.points.last()
            && buffer <= last.buffer
        {
            return;
        }
        self.points.push(MapPoint { buffer, display });
    }

    fn push_run(&mut self, range: Range<usize>, style: StyleKind) {
        if range.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.style == style
            && last.range.end == range.start
        {
            last.range.end = range.end;
            return;
        }
        self.runs.push(StyledRun { range, style });
    }

    fn append_visible(&mut self, range: Range<ByteOffset>, style: StyleKind) {
        if range.start >= range.end {
            self.add_point(range.start.min(self.block_range.end), self.display.len());
            return;
        }
        let slice = &self.text[range.clone()];
        let display_start = self.display.len();
        self.add_point(range.start, display_start);
        self.display.push_str(slice);
        let mut buffer_pos = range.start;
        let mut display_pos = display_start;
        for ch in slice.chars() {
            buffer_pos += ch.len_utf8();
            display_pos += ch.len_utf8();
            self.add_point(buffer_pos, display_pos);
        }
        let end = self.display.len();
        self.push_run(display_start..end, style);
    }

    fn append_replacement(
        &mut self,
        buffer_range: Range<ByteOffset>,
        replacement: &str,
        style: StyleKind,
    ) {
        if replacement.is_empty() || buffer_range.start >= buffer_range.end {
            return;
        }
        let display_start = self.display.len();
        self.add_point(buffer_range.start, display_start);
        self.display.push_str(replacement);
        let display_end = self.display.len();
        self.add_point(buffer_range.end, display_end);
        self.push_run(display_start..display_end, style);
    }

    fn add_hidden(&mut self, range: Range<ByteOffset>) {
        if range.start >= range.end {
            return;
        }
        let display = self.display.len();
        self.add_point(range.start, display);
        self.add_point(range.end, display);
    }

    fn finish(self, block_id: u64, reveal_syntax: bool) -> ProjectedBlock {
        let mut points = self.points;
        let display_len = self.display.len();
        match points.last_mut() {
            Some(last) if last.buffer >= self.block_range.end => {
                last.buffer = last.buffer.min(self.block_range.end);
                last.display = display_len;
            }
            _ => points.push(MapPoint {
                buffer: self.block_range.end,
                display: display_len,
            }),
        }
        let offset_map = OffsetMap::new(self.block_range.clone(), display_len, points);
        ProjectedBlock {
            block_id,
            block_range: self.block_range,
            display_text: self.display,
            style_runs: self.runs,
            offset_map,
            reveal_syntax,
        }
    }
}

fn block_is_active(block: &BlockNode, selection: &Selection) -> bool {
    let sel = selection.range();
    sel.end >= block.range.start && sel.start <= block.range.end
}

fn span_is_active(selection: &Selection, range: &Range<ByteOffset>) -> bool {
    let sel = selection.range();
    sel.end >= range.start && sel.start <= range.end
}

fn inline_style(kind: &InlineKind) -> StyleKind {
    match kind {
        InlineKind::Bold => StyleKind::Bold,
        InlineKind::Italic => StyleKind::Italic,
        InlineKind::Strikethrough => StyleKind::Strikethrough,
        InlineKind::InlineCode => StyleKind::InlineCode,
        InlineKind::Link { .. } => StyleKind::Link,
    }
}

fn render_inlines(
    builder: &mut Builder<'_>,
    start: ByteOffset,
    end: ByteOffset,
    spans: &[InlineSpan],
    selection: &Selection,
    default_style: StyleKind,
) {
    let mut pos = start;
    for span in spans {
        let s_start = span.range.start.max(start).min(end);
        let s_end = span.range.end.max(s_start).min(end);
        if s_end <= pos {
            continue;
        }
        if s_start > pos {
            builder.append_visible(pos..s_start, default_style);
        }
        let content_start = span.content_range.start.clamp(s_start, s_end).max(s_start);
        let content_end = span.content_range.end.clamp(content_start, s_end);
        let active = span_is_active(selection, &(s_start..s_end));
        if active {
            if content_start > s_start {
                builder.append_visible(s_start..content_start, StyleKind::SyntaxMarker);
            }
            if content_end > content_start {
                builder.append_visible(content_start..content_end, inline_style(&span.kind));
            }
            if s_end > content_end {
                builder.append_visible(content_end..s_end, StyleKind::SyntaxMarker);
            }
        } else {
            if content_start > s_start {
                builder.add_hidden(s_start..content_start);
            }
            if content_end > content_start {
                builder.append_visible(content_start..content_end, inline_style(&span.kind));
            }
            if s_end > content_end {
                builder.add_hidden(content_end..s_end);
            }
        }
        pos = s_end;
    }
    if end > pos {
        builder.append_visible(pos..end, default_style);
    }
}

/// Project a single parsed block for the current selection.
pub fn project_block(block: &BlockNode, text: &str, selection: &Selection) -> ProjectedBlock {
    let active = block_is_active(block, selection);
    let mut builder = Builder::new(text, block.range.clone());

    match &block.kind {
        BlockKind::Heading {
            level,
            marker_range,
        } => {
            if active {
                builder.append_visible(marker_range.clone(), StyleKind::SyntaxMarker);
            } else {
                builder.add_hidden(marker_range.clone());
            }
            let content_start = marker_range.end.min(block.range.end);
            render_inlines(
                &mut builder,
                content_start,
                block.range.end,
                &block.inlines,
                selection,
                StyleKind::Heading(*level),
            );
        }
        BlockKind::BlockQuote { marker_range, .. } => {
            if active {
                builder.append_visible(marker_range.clone(), StyleKind::SyntaxMarker);
            } else {
                builder.add_hidden(marker_range.clone());
            }
            let content_start = marker_range.end.min(block.range.end);
            render_inlines(
                &mut builder,
                content_start,
                block.range.end,
                &block.inlines,
                selection,
                StyleKind::Quote,
            );
        }
        BlockKind::ListItem {
            ordered,
            number,
            task,
            indent,
            marker_range,
        } => {
            let content_start = marker_range.end.min(block.range.end);
            if active {
                builder.append_visible(marker_range.clone(), StyleKind::SyntaxMarker);
            } else {
                let pad = " ".repeat(*indent);
                let replacement = if let Some(checked) = task {
                    format!("{pad}{} ", if *checked { "☑" } else { "☐" })
                } else if *ordered {
                    format!("{pad}{}. ", number.unwrap_or(1))
                } else {
                    format!("{pad}• ")
                };
                builder.append_replacement(
                    marker_range.clone(),
                    &replacement,
                    StyleKind::ListMarker,
                );
            }
            render_inlines(
                &mut builder,
                content_start,
                block.range.end,
                &block.inlines,
                selection,
                StyleKind::Plain,
            );
        }
        BlockKind::CodeFence {
            open_fence_range,
            content_range,
            close_fence_range,
            ..
        } => {
            if active {
                builder.append_visible(open_fence_range.clone(), StyleKind::Language);
                let mut pos = open_fence_range.end;
                if let Some(close) = close_fence_range {
                    if close.start > pos {
                        builder.append_visible(pos..close.start, StyleKind::Code);
                    }
                    builder.append_visible(close.clone(), StyleKind::Language);
                    pos = close.end;
                }
                if block.range.end > pos {
                    builder.append_visible(pos..block.range.end, StyleKind::Code);
                }
            } else {
                builder.add_hidden(block.range.start..content_range.start);
                builder.append_visible(content_range.clone(), StyleKind::Code);
                builder.add_hidden(content_range.end..block.range.end);
            }
        }
        BlockKind::ThematicBreak => {
            builder.append_visible(block.range.clone(), StyleKind::ThematicBreak);
        }
        BlockKind::Blank => {
            builder.append_visible(block.range.clone(), StyleKind::Plain);
        }
        BlockKind::Paragraph => {
            render_inlines(
                &mut builder,
                block.range.start,
                block.range.end,
                &block.inlines,
                selection,
                StyleKind::Plain,
            );
        }
    }

    builder.finish(block.id, active)
}

/// Project every block of a document.
pub fn project_document(
    ast: &DocumentAst,
    text: &str,
    selection: &Selection,
) -> Vec<ProjectedBlock> {
    ast.blocks
        .iter()
        .map(|block| project_block(block, text, selection))
        .collect()
}
