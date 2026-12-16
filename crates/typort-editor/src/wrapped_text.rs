//! Soft-wrapped text layout shared by Live Preview and Source mode rows.
//!
//! Every logical [`VisualLine`] is shaped with GPUI's
//! `text_system().shape_text(..., Some(wrap_width), None)` into a
//! [`WrappedLine`]. [`WrappedTextLine`] pairs that shaped layout with the
//! row-local byte range and origin so caret placement
//! (`position_for_index`), mouse hit-testing (`closest_index_for_position`)
//! and selection/search highlight rectangles all map through the same
//! wrapped visual lines. [`RowElement`] is the custom GPUI element that
//! measures, paints and caches the geometry used by [`crate::view::EditorView`].

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    Bounds, FontFallbacks, FontStyle, FontWeight, Pixels, Point, SharedString, StrikethroughStyle,
    TextRun, UnderlineStyle, WrappedLine, font, point, px, size,
};
use typort_core::ByteOffset;
use typort_theme::ThemeTokens;

use crate::block_render::{RowDecorations, RowKind, RowVisual, VisualLine, to_hsla};

/// Smallest wrap width handed to the text shaper. Keeps `shape_text` from
/// receiving a zero/negative width when a row is squeezed below its paddings.
pub const MIN_WRAP_WIDTH: f32 = 1.0;

/// Wrap width available to text inside a row of `row_width` pixels after
/// horizontal paddings, borders and an optional line-number gutter.
pub fn text_wrap_width(
    row_width: f32,
    padding_left: f32,
    padding_right: f32,
    border_width: f32,
    gutter_width: f32,
) -> f32 {
    (row_width - padding_left - padding_right - border_width * 2.0 - gutter_width)
        .max(MIN_WRAP_WIDTH)
}

/// Wrap width available to a Source-mode line given the full editor canvas
/// width, the canvas horizontal padding and the line-number gutter width.
pub fn source_text_width(canvas_width: f32, editor_padding_x: f32, gutter_width: f32) -> f32 {
    text_wrap_width(
        canvas_width - editor_padding_x * 2.0,
        0.0,
        0.0,
        0.0,
        gutter_width,
    )
}

/// Byte ranges (local to the line text) of each visual line produced by
/// soft-wrapping one shaped [`WrappedLine`].
pub fn wrapped_visual_ranges(wrapped: &WrappedLine) -> Vec<Range<usize>> {
    let text_len = wrapped.len();
    let mut starts = vec![0usize];
    for boundary in wrapped.wrap_boundaries() {
        if let Some(run) = wrapped.runs().get(boundary.run_ix)
            && let Some(glyph) = run.glyphs.get(boundary.glyph_ix)
        {
            let index = glyph.index.min(text_len);
            let last = *starts.last().unwrap_or(&0);
            if index > last && index < text_len {
                starts.push(index);
            }
        }
    }
    let mut ranges = Vec::with_capacity(starts.len());
    for window in starts.windows(2) {
        ranges.push(window[0]..window[1]);
    }
    ranges.push(*starts.last().unwrap_or(&0)..text_len);
    ranges
}

pub(crate) fn wrapped_line_count(wrapped: &WrappedLine) -> usize {
    wrapped.wrap_boundaries().len() + 1
}

/// Visual-line index that contains `offset` in a line's local byte space.
/// Offsets at a soft-wrap boundary belong to the following visual line.
pub fn visual_line_for_offset(visual_ranges: &[Range<usize>], offset: usize) -> usize {
    if visual_ranges.is_empty() {
        return 0;
    }
    for (index, range) in visual_ranges.iter().enumerate() {
        if offset < range.end {
            return index;
        }
    }
    visual_ranges.len() - 1
}

/// Split a byte range across visual lines, returning `(visual_index, segment)`
/// pairs for every visual line the range overlaps.
pub fn visual_segments(
    visual_ranges: &[Range<usize>],
    range: Range<usize>,
) -> Vec<(usize, Range<usize>)> {
    let mut segments = Vec::new();
    if range.end <= range.start {
        return segments;
    }
    for (index, visual) in visual_ranges.iter().enumerate() {
        let start = range.start.max(visual.start);
        let end = range.end.min(visual.end);
        if end > start {
            segments.push((index, start..end));
        }
    }
    segments
}

/// One shaped logical line together with its soft-wrapped layout.
#[derive(Clone)]
pub struct WrappedTextLine {
    /// Top-left corner of this logical line's wrapped block in window space.
    pub origin: Point<Pixels>,
    /// Height of one visual line (`font_size * line_height`).
    pub line_height: Pixels,
    /// Byte range of this logical line in the row's display text.
    pub display_range: Range<usize>,
    /// Shaped layout containing the soft-wrap boundaries.
    pub wrapped: Rc<WrappedLine>,
}

impl WrappedTextLine {
    /// Byte ranges of each visual line, local to this logical line's text.
    pub fn visual_ranges(&self) -> Vec<Range<usize>> {
        wrapped_visual_ranges(&self.wrapped)
    }

    /// Number of visual lines this logical line occupies.
    pub fn visual_line_count(&self) -> usize {
        wrapped_line_count(&self.wrapped)
    }

    /// Total pixel height of the wrapped logical line.
    pub fn height(&self) -> Pixels {
        px(self.line_height.as_f32() * self.visual_line_count() as f32)
    }

    fn position_on_visual(&self, index: usize, visual_ix: usize, line_start: usize) -> Pixels {
        if visual_ix > 0 && index == line_start {
            return px(0.0);
        }
        self.wrapped
            .position_for_index(index, self.line_height)
            .map(|pos| pos.x.max(px(0.0)))
            .unwrap_or(px(0.0))
    }

    /// Caret position for a local byte `index`, relative to `origin`.
    pub fn position_for_local_index(&self, index: usize) -> Point<Pixels> {
        let local = index.min(self.wrapped.len());
        let ranges = self.visual_ranges();
        let visual_ix = visual_line_for_offset(&ranges, local);
        let y = px(self.line_height.as_f32() * visual_ix as f32);
        let line_start = ranges.get(visual_ix).map_or(0, |range| range.start);
        if visual_ix > 0 && local == line_start {
            return point(px(0.0), y);
        }
        match self.wrapped.position_for_index(local, self.line_height) {
            Some(pos) => point(pos.x.max(px(0.0)), y),
            None => point(px(0.0), y),
        }
    }

    /// Closest local byte index for a point relative to `origin`.
    pub fn closest_local_index(&self, position: Point<Pixels>) -> usize {
        let max_y = (self.height().as_f32() - 1.0).max(0.0);
        let y = px(position.y.as_f32().clamp(0.0, max_y));
        match self
            .wrapped
            .closest_index_for_position(point(position.x, y), self.line_height)
        {
            Ok(index) | Err(index) => index.min(self.wrapped.len()),
        }
    }

    /// Highlight rectangles covering a display-space byte range, in window
    /// coordinates. Ranges that span soft-wrap boundaries produce one clipped
    /// rectangle per visual line.
    pub fn rects_for_range(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let line_len = self.display_range.len();
        let local_start = range
            .start
            .saturating_sub(self.display_range.start)
            .min(line_len);
        let local_end = range
            .end
            .saturating_sub(self.display_range.start)
            .min(line_len);
        if local_end <= local_start {
            return Vec::new();
        }
        let ranges = self.visual_ranges();
        let mut rects = Vec::new();
        for (visual_ix, segment) in visual_segments(&ranges, local_start..local_end) {
            let line_start = ranges.get(visual_ix).map_or(0, |range| range.start);
            let x_start = self.position_on_visual(segment.start, visual_ix, line_start);
            let x_end = self.position_on_visual(segment.end, visual_ix, line_start);
            let width = x_end - x_start;
            if width <= px(0.0) {
                continue;
            }
            let y = px(self.origin.y.as_f32() + self.line_height.as_f32() * visual_ix as f32);
            rects.push(Bounds::new(
                point(px(self.origin.x.as_f32() + x_start.as_f32()), y),
                size(width, self.line_height),
            ));
        }
        rects
    }
}

/// Cached geometry of one visible row.
pub struct RowGeometry {
    pub kind: RowKind,
    pub bounds: Bounds<Pixels>,
    pub lines: Vec<WrappedTextLine>,
    pub task_toggle: Option<Bounds<Pixels>>,
    pub fallback_offset: ByteOffset,
    pub stamp: u64,
}

impl RowGeometry {
    /// Logical line containing `display` (or the nearest one at row boundaries).
    pub fn line_for_display(&self, display: usize) -> Option<&WrappedTextLine> {
        self.lines
            .iter()
            .find(|line| display >= line.display_range.start && display <= line.display_range.end)
            .or_else(|| {
                self.lines.iter().min_by_key(|line| {
                    if display < line.display_range.start {
                        line.display_range.start - display
                    } else {
                        display.saturating_sub(line.display_range.end)
                    }
                })
            })
    }

    /// Display byte offset under `point` (window coordinates), accounting for
    /// soft-wrapped visual lines inside each logical line.
    pub fn display_offset_for_point(&self, point: Point<Pixels>) -> Option<usize> {
        let first = self.lines.first()?;
        let mut chosen = first;
        let mut chosen_distance = f32::MAX;
        for line in &self.lines {
            let top = line.origin.y.as_f32();
            let bottom = top + line.height().as_f32();
            let distance = if point.y.as_f32() < top {
                top - point.y.as_f32()
            } else if point.y.as_f32() > bottom {
                point.y.as_f32() - bottom
            } else {
                0.0
            };
            if distance < chosen_distance {
                chosen_distance = distance;
                chosen = line;
            }
        }
        let local = gpui::point(
            px(point.x.as_f32() - chosen.origin.x.as_f32()),
            px(point.y.as_f32() - chosen.origin.y.as_f32()),
        );
        let index = chosen.closest_local_index(local);
        Some(chosen.display_range.start + index)
    }

    /// Caret rectangle in window coordinates for a display byte offset,
    /// including wrapped visual-line coordinates.
    pub fn caret_bounds_for_display(&self, display: usize) -> Option<Bounds<Pixels>> {
        let line = self.line_for_display(display)?;
        let local = display
            .saturating_sub(line.display_range.start)
            .min(line.display_range.len());
        let pos = line.position_for_local_index(local);
        Some(Bounds::new(
            point(
                px(line.origin.x.as_f32() + pos.x.as_f32()),
                px(line.origin.y.as_f32() + pos.y.as_f32()),
            ),
            size(px(1.0), line.line_height),
        ))
    }
}

// ---- Shaping ---------------------------------------------------------------

pub(crate) struct MeasuredLine {
    pub(crate) display_range: Range<usize>,
    pub(crate) line_height: Pixels,
    pub(crate) wrapped: Rc<WrappedLine>,
}

pub(crate) struct MeasuredRow {
    pub(crate) wrap_width: Option<f32>,
    pub(crate) lines: Vec<MeasuredLine>,
}

impl MeasuredRow {
    pub(crate) fn natural_width(&self) -> f32 {
        self.lines
            .iter()
            .map(|line| line.wrapped.width().as_f32())
            .fold(0.0, f32::max)
    }
}

pub(crate) fn shape_row(
    visual: &RowVisual,
    decorations: &RowDecorations,
    theme: &ThemeTokens,
    wrap_width: Option<f32>,
    text_system: &gpui::WindowTextSystem,
) -> MeasuredRow {
    let mut lines = Vec::with_capacity(visual.lines.len());
    for line_visual in &visual.lines {
        let runs = build_text_runs(line_visual, decorations, theme);
        let font_size = px(line_visual.font_size);
        let wrapped = text_system
            .shape_text(
                SharedString::from(line_visual.text.clone()),
                font_size,
                &runs,
                wrap_width.map(px),
                None,
            )
            .ok()
            .and_then(|mut shaped| shaped.drain(..).next());
        if let Some(wrapped) = wrapped {
            lines.push(MeasuredLine {
                display_range: line_visual.range.clone(),
                line_height: px(line_visual.font_size * line_visual.line_height),
                wrapped: Rc::new(wrapped),
            });
        }
    }
    MeasuredRow { wrap_width, lines }
}

/// Wrap width for a row visual given its final row width in pixels.
///
/// Subtracts the row's paddings, borders and optional Source-mode gutter.
pub fn row_wrap_width(visual: &RowVisual, row_width: f32) -> f32 {
    let gutter_width = visual.gutter.as_ref().map_or(0.0, |gutter| gutter.width);
    text_wrap_width(
        row_width,
        visual.padding_left,
        visual.padding_right,
        visual.border_width,
        gutter_width,
    )
}

/// Horizontal offset of shaped text from the row's left edge. Left bars are
/// already part of `padding_left`, so the bar width is never added twice.
/// The source-mode gutter is added separately by the element.
pub fn text_origin_offset_x(visual: &RowVisual) -> f32 {
    visual.padding_left + visual.border_width
}

pub(crate) fn header_height(visual: &RowVisual) -> f32 {
    visual
        .code_header
        .as_ref()
        .map_or(0.0, |header| header.height)
}

/// Total row height for a row visual given how many visual lines each logical
/// line wraps into: vertical paddings + borders + code-block header band +
/// every wrapped line's pixel height, floored by `min_height`.
pub fn wrapped_row_height(visual: &RowVisual, visual_line_counts: &[usize]) -> f32 {
    let content: f32 = visual
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let count = visual_line_counts.get(index).copied().unwrap_or(1);
            line.font_size * line.line_height * count as f32
        })
        .sum();
    (visual.padding_top
        + visual.padding_bottom
        + visual.border_width * 2.0
        + header_height(visual)
        + content)
        .max(visual.min_height)
}

/// Total row height for a shaped/wrapped row visual.
pub(crate) fn row_height(visual: &RowVisual, measured: &MeasuredRow) -> f32 {
    let counts: Vec<usize> = measured
        .lines
        .iter()
        .map(|line| wrapped_line_count(&line.wrapped))
        .collect();
    wrapped_row_height(visual, &counts)
}

// ---- Text runs -------------------------------------------------------------

pub(crate) fn font_for(theme: &ThemeTokens, mono: bool, weight: u16, italic: bool) -> gpui::Font {
    let typo = &theme.typography;
    let (family, fallback) = if mono {
        (typo.mono_font, typo.mono_fallback_font)
    } else {
        (typo.ui_font, typo.ui_fallback_font)
    };
    let mut font = font(family);
    font.weight = FontWeight(f32::from(weight));
    font.style = if italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![fallback.to_owned()]));
    font
}

/// Build GPUI [`TextRun`]s covering a visual line: visual spans plus IME
/// marked-range underline and theme-driven decoration thickness.
pub fn build_text_runs(
    visual: &VisualLine,
    decorations: &RowDecorations,
    theme: &ThemeTokens,
) -> Vec<TextRun> {
    let text = &visual.text;
    let line_len = text.len();
    let marked_local = decorations.marked.as_ref().and_then(|marked| {
        let raw_start = marked.start.max(visual.range.start);
        let raw_end = marked.end.min(visual.range.end);
        if raw_end <= raw_start {
            return None;
        }
        let start = raw_start - visual.range.start;
        let end = raw_end - visual.range.start;
        let start = snap_char_boundary(text, start.min(line_len));
        let end = snap_char_boundary(text, end.min(line_len));
        (end > start).then_some(start..end)
    });

    let mut runs = Vec::with_capacity(visual.spans.len());
    let mut covered = 0usize;
    for span in &visual.spans {
        // Defensive: span boundaries are byte offsets; if projection ever
        // produces an offset inside a multi-byte character, snap it back to a
        // char boundary so GPUI never slices text mid-character.
        let span_start = snap_char_boundary(text, span.range.start.min(line_len));
        let span_end = snap_char_boundary(text, span.range.end.min(line_len));
        if span_end <= span_start {
            continue;
        }
        let mut cuts = vec![span_start, span_end];
        if let Some(marked) = &marked_local {
            for cut in [marked.start, marked.end] {
                if cut > span_start && cut < span_end {
                    cuts.push(cut);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();

        for window in cuts.windows(2) {
            let start = window[0];
            let end = window[1];
            if end <= start {
                continue;
            }
            let marked = marked_local
                .as_ref()
                .is_some_and(|marked| start >= marked.start && end <= marked.end);
            let underline = if marked {
                Some(UnderlineStyle {
                    thickness: px(theme.border_width),
                    color: Some(to_hsla(theme.caret)),
                    wavy: false,
                })
            } else if span.underline {
                Some(UnderlineStyle {
                    thickness: px(theme.border_width),
                    color: Some(to_hsla(span.color)),
                    wavy: false,
                })
            } else {
                None
            };
            let strikethrough = span.strikethrough.then(|| StrikethroughStyle {
                thickness: px(theme.border_width),
                color: Some(to_hsla(span.color)),
            });
            runs.push(TextRun {
                len: end - start,
                font: font_for(theme, span.mono, span.weight, span.italic),
                color: to_hsla(span.color),
                background_color: span.background.map(to_hsla),
                underline,
                strikethrough,
            });
            covered += end - start;
        }
    }
    if !visual.text.is_empty() && covered != line_len {
        // Defensive fallback: never hand GPUI runs that do not cover the whole
        // line (stale/mid-UTF-8 span ranges would shift or drop text). Draw
        // the line with one plain run covering every byte instead.
        return vec![TextRun {
            len: line_len,
            font: font_for(theme, false, theme.typography.font_weight_regular, false),
            color: to_hsla(theme.text_primary),
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }
    runs
}

fn snap_char_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

// The custom element lives in `wrapped_row` to keep each module single-purpose;
// it is re-exported here so callers only need `wrapped_text`.
pub use crate::wrapped_row::{LayoutCache, RowElement};
