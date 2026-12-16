//! Live-preview block rendering for [`crate::EditorView`].
//!
//! The module has two halves:
//! * Pure functions (`build_block_row_visual`, `assemble_spans`, ...) that turn
//!   a [`ProjectedBlock`] plus its [`BlockKind`] into theme-driven line/span
//!   geometry. They are deterministic and unit-tested without GPUI.
//! * [`RowElement`], a custom GPUI element that shapes the visual lines with
//!   `Window::text_system`, paints backgrounds/selection/IME underline/caret
//!   and records its geometry in the shared layout cache for mouse hit-testing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Element, ElementId, FontFallbacks, FontStyle,
    FontWeight, GlobalElementId, Hsla, InspectorElementId, LayoutId, PaintQuad, Pixels, Point,
    Rgba, ShapedLine, SharedString, StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle,
    Window, fill, font, point, px, relative, size,
};
use typort_core::{BlockKind, BlockNode, ByteOffset, ProjectedBlock, StyleKind};
use typort_theme::{Color, ThemeTokens};

use crate::highlight::{HighlightSpan, SyntaxClass, highlight_code};

// ---- Public geometry / visual data ----------------------------------------

/// Which document row a [`RowElement`] renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowKind {
    /// Index into `DocumentAst::blocks` (Live Preview mode).
    LiveBlock(usize),
    /// Zero-based line index into the Rope buffer (Source mode).
    SourceLine(usize),
}

/// Flat text style used while assembling [`VisualSpan`] runs.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub weight: u16,
    pub italic: bool,
    pub strikethrough: bool,
    pub underline: bool,
    pub background: Option<Color>,
    pub mono: bool,
}

impl TextStyle {
    pub(crate) fn from_kind(kind: StyleKind, theme: &ThemeTokens) -> Self {
        let typo = &theme.typography;
        let mut style = Self {
            color: theme.text_primary,
            weight: typo.font_weight_regular,
            italic: false,
            strikethrough: false,
            underline: false,
            background: None,
            mono: false,
        };
        match kind {
            StyleKind::Plain => {}
            StyleKind::SyntaxMarker => style.color = theme.syntax_marker,
            StyleKind::Heading(_) => {
                style.color = theme.syntax_heading;
                style.weight = typo.font_weight_semibold;
            }
            StyleKind::Quote => style.color = theme.syntax_quote,
            StyleKind::ListMarker => style.color = theme.syntax_list_marker,
            StyleKind::Bold => {
                style.color = theme.syntax_strong;
                style.weight = typo.font_weight_bold;
            }
            StyleKind::Italic => {
                style.color = theme.syntax_emphasis;
                style.italic = true;
            }
            StyleKind::Strikethrough => {
                style.color = theme.syntax_strikethrough;
                style.strikethrough = true;
            }
            StyleKind::InlineCode => {
                style.color = theme.syntax_code;
                style.background = Some(theme.syntax_code_bg);
                style.mono = true;
            }
            StyleKind::Link => style.color = theme.syntax_link,
            StyleKind::Code => style.color = theme.text_primary,
            StyleKind::Language => {
                style.color = theme.syntax_code_block_border;
                style.mono = true;
            }
            StyleKind::ThematicBreak => style.color = theme.syntax_hr,
        }
        style
    }

    fn for_code(theme: &ThemeTokens) -> Self {
        Self {
            color: theme.text_primary,
            weight: theme.typography.font_weight_regular,
            italic: false,
            strikethrough: false,
            underline: false,
            background: None,
            mono: true,
        }
    }
}

/// A styled span, with a byte range relative to its [`VisualLine::text`].
#[derive(Debug, Clone, PartialEq)]
pub struct VisualSpan {
    pub range: Range<usize>,
    pub color: Color,
    pub weight: u16,
    pub italic: bool,
    pub strikethrough: bool,
    pub underline: bool,
    pub background: Option<Color>,
    pub mono: bool,
}

/// One shaped line inside a row.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualLine {
    /// Line contents without the trailing newline.
    pub text: String,
    /// Byte range of this line inside the row's display text.
    pub range: Range<usize>,
    pub font_size: f32,
    /// Line-height multiplier (see `TypographyTokens::line_height_*`).
    pub line_height: f32,
    pub spans: Vec<VisualSpan>,
}

/// Clickable task-list checkbox area inside a row's display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskToggle {
    /// Display byte range of the list marker / checkbox.
    pub marker_range: Range<usize>,
}

/// Pure, theme-driven description of a row that the element turns into pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct RowVisual {
    pub lines: Vec<VisualLine>,
    pub padding_top: f32,
    pub padding_bottom: f32,
    pub padding_left: f32,
    pub padding_right: f32,
    pub background: Option<Color>,
    pub left_bar: Option<Color>,
    pub left_bar_width: f32,
    pub border: Option<Color>,
    pub border_width: f32,
    pub radius: f32,
    pub hr: bool,
    pub hr_color: Option<Color>,
    pub hr_thickness: f32,
    pub min_height: f32,
    pub task_toggle: Option<TaskToggle>,
    /// Language label painted at the top-right corner of an inactive fenced
    /// code block (hidden while the caret is inside the block so the fence
    /// line itself is editable).
    pub language_label: Option<String>,
    /// Opacity multiplier applied to the row in focus mode (`1.0` = fully
    /// opaque; non-active blocks use `ThemeTokens::focus_dim_opacity`).
    pub dim_opacity: f32,
}

impl Default for RowVisual {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            padding_top: 0.0,
            padding_bottom: 0.0,
            padding_left: 0.0,
            padding_right: 0.0,
            background: None,
            left_bar: None,
            left_bar_width: 0.0,
            border: None,
            border_width: 0.0,
            radius: 0.0,
            hr: false,
            hr_color: None,
            hr_thickness: 1.0,
            min_height: 0.0,
            task_toggle: None,
            language_label: None,
            dim_opacity: 1.0,
        }
    }
}

/// Search-match highlight ranges in a row's local display byte space.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchHighlights {
    /// Every match intersecting the row (including the active one).
    pub matches: Vec<Range<usize>>,
    /// The currently active match, when it intersects this row.
    pub active: Option<Range<usize>>,
}

/// View-dependent decorations applied while shaping a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowDecorations {
    /// Selection range in the row's display byte space.
    pub selection: Option<Range<usize>>,
    /// Caret position in the row's display byte space.
    pub caret: Option<usize>,
    /// IME pre-edit range in the row's display byte space.
    pub marked: Option<Range<usize>>,
    /// In-document search match backgrounds in display byte space.
    pub search_matches: Vec<Range<usize>>,
    /// Active search match background in display byte space.
    pub search_active: Option<Range<usize>>,
}

/// Cached geometry for a shaped line, used by mouse hit-testing.
#[derive(Clone)]
pub struct LineGeometry {
    pub origin: Point<Pixels>,
    pub line_height: Pixels,
    pub display_range: Range<usize>,
    pub shaped: ShapedLine,
}

/// Cached geometry of one visible row.
pub struct RowGeometry {
    pub kind: RowKind,
    pub bounds: Bounds<Pixels>,
    pub lines: Vec<LineGeometry>,
    pub task_toggle: Option<Bounds<Pixels>>,
    pub fallback_offset: ByteOffset,
    pub stamp: u64,
}

/// Shared cache populated during prepaint of the visible rows.
///
/// Entries are keyed by [`RowKind`] so a row recycled by the virtual list
/// replaces its previous geometry, and each prepaint gets a monotonically
/// increasing stamp so stale off-screen entries that still overlap the current
/// viewport can never win a hit test over freshly painted rows.
pub struct LayoutCache {
    rows: RefCell<HashMap<RowKind, RowGeometry>>,
    stamp: Cell<u64>,
}

impl Default for LayoutCache {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutCache {
    pub fn new() -> Self {
        Self {
            rows: RefCell::new(HashMap::new()),
            stamp: Cell::new(0),
        }
    }

    pub fn clear(&self) {
        self.rows.borrow_mut().clear();
    }

    pub fn insert(&self, mut row: RowGeometry) {
        let next = self.stamp.get().wrapping_add(1);
        self.stamp.set(next);
        row.stamp = next;
        self.rows.borrow_mut().insert(row.kind, row);
    }

    pub(crate) fn with_rows<R>(&self, f: impl FnOnce(&HashMap<RowKind, RowGeometry>) -> R) -> R {
        f(&self.rows.borrow())
    }
}

// ---- Pure visual builders --------------------------------------------------

/// Build the live-preview visual for a projected block.
pub fn build_block_row_visual(
    projected: &ProjectedBlock,
    block: &BlockNode,
    theme: &ThemeTokens,
) -> RowVisual {
    let mut visual = RowVisual {
        hr_thickness: theme.border_width,
        ..RowVisual::default()
    };

    if matches!(block.kind, BlockKind::ThematicBreak) && !projected.reveal_syntax {
        visual.hr = true;
        visual.hr_color = Some(theme.syntax_hr);
        visual.min_height = theme.spacing.lg;
        visual.padding_top = theme.spacing.xs;
        visual.padding_bottom = theme.spacing.xs;
        return visual;
    }

    let typo = &theme.typography;
    let (font_size, line_height) = match &block.kind {
        BlockKind::Heading { level, .. } => {
            (heading_font_size(*level, theme), typo.line_height_heading)
        }
        BlockKind::CodeFence { .. } => (typo.font_size_code, typo.line_height_code),
        _ => (typo.font_size_body, typo.line_height_body),
    };
    let base_style = match &block.kind {
        BlockKind::Heading { level, .. } => TextStyle::from_kind(StyleKind::Heading(*level), theme),
        BlockKind::BlockQuote { .. } => TextStyle::from_kind(StyleKind::Quote, theme),
        BlockKind::CodeFence { .. } => TextStyle::for_code(theme),
        BlockKind::ThematicBreak => TextStyle::from_kind(StyleKind::ThematicBreak, theme),
        _ => TextStyle::from_kind(StyleKind::Plain, theme),
    };
    let force_mono = matches!(block.kind, BlockKind::CodeFence { .. });

    let display = &projected.display_text;
    let raw_lines = split_display_lines(display);
    let mut lines = Vec::with_capacity(raw_lines.len());
    let offset_map = &projected.offset_map;

    // Precompute code highlighting and task checkbox overlays in display space.
    let code_highlights: Option<(usize, Vec<HighlightSpan>)> = match &block.kind {
        BlockKind::CodeFence {
            language,
            content_range,
            ..
        } => {
            let content_start = offset_map.buffer_to_display(content_range.start);
            let code = display
                .get(content_start..content_start + content_range.len())
                .unwrap_or("");
            let spans = highlight_code(code, language.as_deref());
            Some((content_start, spans.as_ref().clone()))
        }
        _ => None,
    };
    let task_marker = match &block.kind {
        BlockKind::ListItem {
            task: Some(checked),
            marker_range,
            ..
        } if !projected.reveal_syntax => {
            let display_range = offset_map.buffer_to_display(marker_range.start)
                ..offset_map
                    .buffer_to_display(marker_range.end)
                    .max(offset_map.buffer_to_display(marker_range.start));
            let color = if *checked {
                theme.syntax_task_done
            } else {
                theme.syntax_task_todo
            };
            visual.task_toggle = Some(TaskToggle {
                marker_range: display_range.clone(),
            });
            Some((display_range, color))
        }
        _ => None,
    };

    for (line_range, text) in raw_lines {
        let line_len = text.len();
        let mut overlays: Vec<(Range<usize>, TextStyle)> = Vec::new();

        for run in &projected.style_runs {
            let start = run.range.start.max(line_range.start);
            let end = run.range.end.min(line_range.end);
            if end > start {
                overlays.push((
                    start - line_range.start..end - line_range.start,
                    TextStyle::from_kind(run.style, theme),
                ));
            }
        }

        if let Some((content_start, spans)) = &code_highlights {
            for span in spans {
                let start = (content_start + span.range.start).max(line_range.start);
                let end = (content_start + span.range.end).min(line_range.end);
                if end > start {
                    let mut style = TextStyle::for_code(theme);
                    style.color = syntax_class_color(span.class, theme);
                    overlays.push((start - line_range.start..end - line_range.start, style));
                }
            }
        }

        if let Some((marker, color)) = &task_marker {
            let start = marker.start.max(line_range.start);
            let end = marker.end.min(line_range.end);
            if end > start {
                let mut style = base_style.clone();
                style.color = *color;
                style.weight = typo.font_weight_semibold;
                overlays.push((start - line_range.start..end - line_range.start, style));
            }
        }

        let spans = assemble_spans(line_len, &base_style, &overlays, force_mono);
        lines.push(VisualLine {
            text,
            range: line_range,
            font_size,
            line_height,
            spans,
        });
    }

    match &block.kind {
        BlockKind::Heading { .. } => {
            visual.padding_top = theme.spacing.heading_gap_top;
            visual.padding_bottom = theme.spacing.heading_gap_bottom;
        }
        BlockKind::Paragraph | BlockKind::ThematicBreak => {
            visual.padding_top = theme.spacing.paragraph_gap / 2.0;
            visual.padding_bottom = theme.spacing.paragraph_gap / 2.0;
        }
        BlockKind::ListItem { .. } => {
            visual.padding_top = theme.spacing.list_item_gap / 2.0;
            visual.padding_bottom = theme.spacing.list_item_gap / 2.0;
        }
        BlockKind::BlockQuote { .. } => {
            visual.background = Some(theme.syntax_quote_bg);
            visual.left_bar = Some(theme.syntax_quote_border);
            visual.left_bar_width = theme.border_width * 3.0;
            visual.padding_left = theme.spacing.blockquote_padding_x + visual.left_bar_width;
            visual.padding_right = theme.spacing.blockquote_padding_x;
            visual.padding_top = theme.spacing.blockquote_padding_y;
            visual.padding_bottom = theme.spacing.blockquote_padding_y;
            visual.radius = theme.radius_control;
            visual.border_width = theme.border_width;
            visual.border = Some(theme.border_subtle);
        }
        BlockKind::CodeFence { .. } => {
            visual.background = Some(theme.syntax_code_block_bg);
            visual.border = Some(theme.syntax_code_block_border);
            visual.border_width = theme.border_width;
            visual.radius = theme.radius_control;
            visual.padding_left = theme.spacing.code_block_padding_x;
            visual.padding_right = theme.spacing.code_block_padding_x;
            visual.padding_top = theme.spacing.code_block_padding_y;
            visual.padding_bottom = theme.spacing.code_block_padding_y;
            if !projected.reveal_syntax
                && let BlockKind::CodeFence {
                    language: Some(language),
                    ..
                } = &block.kind
            {
                let label = language.trim();
                if !label.is_empty() {
                    visual.language_label = Some(label.to_owned());
                }
            }
        }
        BlockKind::Blank => {
            visual.min_height = theme.spacing.paragraph_gap;
        }
    }

    visual.lines = lines;
    visual
}

fn heading_font_size(level: u8, theme: &ThemeTokens) -> f32 {
    let typo = &theme.typography;
    match level.clamp(1, 6) {
        1 => typo.font_size_h1,
        2 => typo.font_size_h2,
        3 => typo.font_size_h3,
        4 => typo.font_size_h4,
        5 => typo.font_size_h5,
        _ => typo.font_size_h6,
    }
}

pub(crate) fn syntax_class_color(class: SyntaxClass, theme: &ThemeTokens) -> Color {
    match class {
        SyntaxClass::Plain => theme.text_primary,
        SyntaxClass::Comment => theme.syntax_comment,
        SyntaxClass::Keyword => theme.syntax_keyword,
        SyntaxClass::String => theme.syntax_string,
        SyntaxClass::Number => theme.syntax_number,
        SyntaxClass::Function => theme.syntax_function,
        SyntaxClass::Type => theme.syntax_type,
        SyntaxClass::Variable => theme.syntax_variable,
        SyntaxClass::Operator => theme.syntax_operator,
        SyntaxClass::Punctuation => theme.syntax_punctuation,
        SyntaxClass::Error => theme.syntax_error,
    }
}

/// Split display text into `(byte_range, line_text)` pairs without the `\n`
/// separators. Empty text still yields one empty line.
pub fn split_display_lines(display: &str) -> Vec<(Range<usize>, String)> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (idx, _) in display.match_indices('\n') {
        lines.push((start..idx, display[start..idx].to_owned()));
        start = idx + 1;
    }
    lines.push((start..display.len(), display[start..].to_owned()));
    lines
}

/// Intersect (and fill gaps between) style overlays over a line, producing
/// contiguous [`VisualSpan`] runs covering `0..line_len`.
pub fn assemble_spans(
    line_len: usize,
    base: &TextStyle,
    overlays: &[(Range<usize>, TextStyle)],
    force_mono: bool,
) -> Vec<VisualSpan> {
    let mut boundaries: Vec<usize> = Vec::with_capacity(overlays.len() * 2 + 2);
    boundaries.push(0);
    boundaries.push(line_len);
    for (range, _) in overlays {
        boundaries.push(range.start.min(line_len));
        boundaries.push(range.end.min(line_len));
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    let mut spans: Vec<VisualSpan> = Vec::new();
    for window in boundaries.windows(2) {
        let start = window[0];
        let end = window[1];
        if end <= start {
            continue;
        }
        let style = overlays
            .iter()
            .rev()
            .find(|(range, _)| range.start <= start && range.end >= end)
            .map(|(_, style)| style)
            .unwrap_or(base);
        spans.push(VisualSpan {
            range: start..end,
            color: style.color,
            weight: style.weight,
            italic: style.italic,
            strikethrough: style.strikethrough,
            underline: style.underline,
            background: style.background,
            mono: style.mono || force_mono,
        });
    }
    spans
}

/// Scale the alpha of a theme color by `opacity` (`0.0..=1.0`).
fn scale_alpha(color: Color, opacity: f32) -> Color {
    let factor = opacity.clamp(0.0, 1.0);
    let alpha = (f32::from(color.a) * factor).round().clamp(0.0, 255.0) as u8;
    color.with_alpha(alpha)
}

/// Apply focus-mode dimming to a fully built row visual.
///
/// Non-active blocks in focus mode render at `ThemeTokens::focus_dim_opacity`;
/// the active block stays at `1.0`. Every color token (text spans, inline
/// backgrounds, row background, bars, borders, rules) is scaled by the same
/// factor so no component-private color is introduced.
pub fn apply_focus_dim(visual: &mut RowVisual, opacity: f32) {
    let opacity = opacity.clamp(0.0, 1.0);
    visual.dim_opacity = opacity;
    if opacity >= 1.0 {
        return;
    }
    for line in &mut visual.lines {
        for span in &mut line.spans {
            span.color = scale_alpha(span.color, opacity);
            span.background = span.background.map(|color| scale_alpha(color, opacity));
        }
    }
    visual.background = visual.background.map(|color| scale_alpha(color, opacity));
    visual.left_bar = visual.left_bar.map(|color| scale_alpha(color, opacity));
    visual.border = visual.border.map(|color| scale_alpha(color, opacity));
    visual.hr_color = visual.hr_color.map(|color| scale_alpha(color, opacity));
}

/// Theme color used for search match backgrounds (active vs regular).
pub fn search_highlight_color(active: bool, theme: &ThemeTokens) -> Color {
    if active {
        theme.search_match_active_bg
    } else {
        theme.search_match_bg
    }
}

fn ranges_overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Resolve decoration search ranges into paint runs, emitting each region
/// exactly once.
///
/// `search_matches` already contains the active match, so painting both the
/// regular run and the active run for the same range would alpha-blend two
/// translucent `ThemeTokens` colors and drift away from the token palette.
/// Any regular range overlapping `search_active` is skipped; the active range
/// is emitted once with `search_match_active_bg`.
pub fn search_highlight_runs(
    search_matches: &[Range<usize>],
    search_active: Option<Range<usize>>,
    theme: &ThemeTokens,
) -> Vec<(Range<usize>, Color)> {
    let mut runs = Vec::with_capacity(search_matches.len() + usize::from(search_active.is_some()));
    for range in search_matches {
        if search_active
            .as_ref()
            .is_some_and(|active| ranges_overlap(range, active))
        {
            continue;
        }
        runs.push((range.clone(), search_highlight_color(false, theme)));
    }
    if let Some(active) = search_active {
        runs.push((active, search_highlight_color(true, theme)));
    }
    runs
}

/// Map document search matches into one Live-preview block's display byte
/// space, so concealed syntax markers do not shift the highlight.
pub fn search_highlights_for_block(
    projected: &ProjectedBlock,
    matches: &[typort_core::SearchMatch],
    active_index: Option<usize>,
) -> SearchHighlights {
    let mut highlights = SearchHighlights::default();
    let block_range = &projected.block_range;
    for (index, hit) in matches.iter().enumerate() {
        let start = hit.range.start.max(block_range.start);
        let end = hit.range.end.min(block_range.end);
        if end <= start {
            continue;
        }
        let display_start = projected.offset_map.buffer_to_display(start);
        let display_end = projected.offset_map.buffer_to_display(end);
        if display_end <= display_start {
            continue;
        }
        let range = display_start..display_end;
        if active_index == Some(index) {
            highlights.active = Some(range.clone());
        }
        highlights.matches.push(range);
    }
    highlights
}
pub fn to_rgba(color: Color) -> Rgba {
    let [r, g, b, a] = color.to_rgba_f32();
    Rgba { r, g, b, a }
}

/// Convert a theme color to GPUI's HSlA color.
pub fn to_hsla(color: Color) -> Hsla {
    to_rgba(color).into()
}

fn font_for(theme: &ThemeTokens, mono: bool, weight: u16, italic: bool) -> gpui::Font {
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

fn build_text_runs(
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

// ---- Custom element --------------------------------------------------------

/// A visible row (live-preview block or source line) rendered as text.
pub struct RowElement {
    pub view: gpui::Entity<crate::view::EditorView>,
    pub kind: RowKind,
    pub cache: Rc<LayoutCache>,
}

/// Prepaint output consumed by `paint`.
pub struct RenderedRow {
    pub lines: Vec<LineGeometry>,
    pub task_toggle: Option<Bounds<Pixels>>,
    pub language_label: Option<ShapedLine>,
    pub language_label_height: Pixels,
    pub fallback_offset: ByteOffset,
    pub selection: Option<Range<usize>>,
    pub caret: Option<usize>,
    pub search_highlights: Vec<(Range<usize>, Hsla)>,
    pub selection_bg: Hsla,
    pub caret_color: Hsla,
    pub caret_width: Pixels,
    pub fallback_bg: Hsla,
    pub fallback_border: Hsla,
}

impl Element for RowElement {
    type RequestLayoutState = Option<RowVisual>;
    type PrepaintState = Option<(RowVisual, RenderedRow)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let visual = self.view.read(cx).row_visual(self.kind);
        let is_source = matches!(self.kind, RowKind::SourceLine(_));
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        if is_source {
            style.flex_grow = 1.0;
            style.flex_shrink = 1.0;
        }
        let height = match &visual {
            Some(visual) => row_height(visual),
            None => 0.0,
        };
        style.size.height = px(height).into();
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, visual)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let visual = request_layout.take()?;
        let (theme, decorations, fallback_offset) = {
            let view = self.view.read(cx);
            (
                view.theme.clone(),
                view.row_decorations(self.kind),
                view.fallback_offset(self.kind),
            )
        };

        let text_x = bounds.origin.x + px(text_origin_offset_x(&visual));
        let mut y = bounds.origin.y + px(visual.padding_top + visual.border_width);
        let mut lines = Vec::with_capacity(visual.lines.len());

        for line_visual in &visual.lines {
            let runs = build_text_runs(line_visual, &decorations, &theme);
            let font_size = px(line_visual.font_size);
            let shaped = window.text_system().shape_line(
                SharedString::from(line_visual.text.clone()),
                font_size,
                &runs,
                None,
            );
            let line_height = px(line_visual.font_size * line_visual.line_height);
            lines.push(LineGeometry {
                origin: point(text_x, y),
                line_height,
                display_range: line_visual.range.clone(),
                shaped,
            });
            y += line_height;
        }

        let language_label = visual.language_label.as_ref().map(|label| {
            let font_size = px(theme.typography.font_size_caption);
            let run = TextRun {
                len: label.len(),
                font: font_for(&theme, true, theme.typography.font_weight_medium, false),
                color: to_hsla(scale_alpha(
                    theme.syntax_code_block_border,
                    visual.dim_opacity,
                )),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window.text_system().shape_line(
                SharedString::from(label.clone()),
                font_size,
                &[run],
                None,
            )
        });
        let language_label_height =
            px(theme.typography.font_size_caption * theme.typography.line_height_ui);

        let task_toggle = visual.task_toggle.as_ref().and_then(|toggle| {
            lines.iter().find_map(|line| {
                let start = toggle.marker_range.start.max(line.display_range.start);
                let end = toggle.marker_range.end.min(line.display_range.end);
                if end <= start {
                    return None;
                }
                let local_start = start - line.display_range.start;
                let local_end = end - line.display_range.start;
                let x1 = line.origin.x + line.shaped.x_for_index(local_start);
                let x2 = line.origin.x + line.shaped.x_for_index(local_end);
                Some(Bounds::new(
                    point(x1, line.origin.y),
                    size((x2 - x1).max(px(4.0)), line.line_height),
                ))
            })
        });

        let geometry_lines = lines.clone();
        self.cache.insert(RowGeometry {
            kind: self.kind,
            bounds,
            lines: geometry_lines,
            task_toggle,
            fallback_offset,
            stamp: 0,
        });

        let search_highlights: Vec<(Range<usize>, Hsla)> = search_highlight_runs(
            &decorations.search_matches,
            decorations.search_active.clone(),
            &theme,
        )
        .into_iter()
        .map(|(range, color)| (range, to_hsla(color)))
        .collect();

        let rendered = RenderedRow {
            lines,
            task_toggle,
            language_label,
            language_label_height,
            fallback_offset,
            selection: decorations.selection,
            caret: decorations.caret,
            search_highlights,
            selection_bg: to_hsla(theme.selection_bg),
            caret_color: to_hsla(theme.caret),
            caret_width: px(theme.border_width * 1.5),
            fallback_bg: to_hsla(theme.bg),
            fallback_border: to_hsla(theme.border),
        };
        Some((visual, rendered))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((visual, rendered)) = prepaint.as_ref() else {
            return;
        };

        // Row background / border / rounded corners.
        if visual.background.is_some() || visual.border.is_some() {
            let background = visual
                .background
                .map(to_hsla)
                .unwrap_or(rendered.fallback_bg);
            let border_color = visual
                .border
                .map(to_hsla)
                .unwrap_or(rendered.fallback_border);
            window.paint_quad(PaintQuad {
                bounds,
                corner_radii: Corners::all(px(visual.radius)),
                background: background.into(),
                border_widths: Edges::all(px(visual.border_width)),
                border_color,
                border_style: BorderStyle::Solid,
            });
        }

        if let Some(bar) = visual.left_bar {
            let bar_bounds = Bounds::new(
                point(
                    bounds.origin.x + px(visual.border_width),
                    bounds.origin.y + px(visual.border_width),
                ),
                size(
                    px(visual.left_bar_width),
                    (bounds.size.height - px(visual.border_width * 2.0)).max(px(0.0)),
                ),
            );
            window.paint_quad(fill(bar_bounds, to_hsla(bar)));
        }

        if visual.hr {
            if let Some(color) = visual.hr_color {
                let thickness = px(visual.hr_thickness);
                let line_bounds = Bounds::new(
                    point(
                        bounds.origin.x,
                        bounds.origin.y + (bounds.size.height - thickness) / 2.0,
                    ),
                    size(bounds.size.width, thickness),
                );
                window.paint_quad(fill(line_bounds, to_hsla(color)));
            }
            return;
        }

        // Search match backgrounds sit behind selection and text: regular
        // matches use `search_match_bg`, the active match emphasises with
        // `search_match_active_bg`.
        for (range, color) in &rendered.search_highlights {
            for line in &rendered.lines {
                let start = range.start.max(line.display_range.start);
                let end = range.end.min(line.display_range.end);
                if end <= start {
                    continue;
                }
                let local_start = start - line.display_range.start;
                let local_end = end - line.display_range.start;
                let x1 = line.origin.x + line.shaped.x_for_index(local_start);
                let x2 = line.origin.x + line.shaped.x_for_index(local_end);
                if x2 > x1 {
                    let rect =
                        Bounds::new(point(x1, line.origin.y), size(x2 - x1, line.line_height));
                    window.paint_quad(fill(rect, *color));
                }
            }
        }

        // Selection backgrounds behind the text.
        if let Some(selection) = &rendered.selection {
            for line in &rendered.lines {
                let start = selection.start.max(line.display_range.start);
                let end = selection.end.min(line.display_range.end);
                if end <= start {
                    continue;
                }
                let local_start = start - line.display_range.start;
                let local_end = end - line.display_range.start;
                let x1 = line.origin.x + line.shaped.x_for_index(local_start);
                let x2 = line.origin.x + line.shaped.x_for_index(local_end);
                if x2 > x1 {
                    let rect =
                        Bounds::new(point(x1, line.origin.y), size(x2 - x1, line.line_height));
                    window.paint_quad(fill(rect, rendered.selection_bg));
                }
            }
        }

        // Text and inline backgrounds / underlines.
        for line in &rendered.lines {
            let _ = line.shaped.paint_background(
                line.origin,
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            let _ = line.shaped.paint(
                line.origin,
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        // Inactive fenced code blocks show their language at the top-right
        // corner (`docs/ARCHITECTURE.md` §4.3).
        if let Some(label) = &rendered.language_label {
            let right = bounds.origin.x + bounds.size.width
                - px(visual.padding_right + visual.border_width);
            let x = (right - label.width()).max(bounds.origin.x + px(visual.border_width));
            let y = bounds.origin.y + px(visual.padding_top + visual.border_width);
            let _ = label.paint(
                point(x, y),
                rendered.language_label_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        // Caret.
        if let Some(caret) = rendered.caret
            && let Some(line) = rendered
                .lines
                .iter()
                .find(|line| caret >= line.display_range.start && caret <= line.display_range.end)
        {
            let local = caret
                .saturating_sub(line.display_range.start)
                .min(line.display_range.len());
            let x = line.origin.x + line.shaped.x_for_index(local);
            let rect = Bounds::new(
                point(x, line.origin.y),
                size(rendered.caret_width, line.line_height),
            );
            window.paint_quad(fill(rect, rendered.caret_color));
        }

        // Register IME / keyboard text input for the whole editor.
    }
}

/// Horizontal offset of shaped text from the row's left edge. Left bars are
/// already part of `padding_left`, so the bar width is never added twice.
fn text_origin_offset_x(visual: &RowVisual) -> f32 {
    visual.padding_left + visual.border_width
}

fn row_height(visual: &RowVisual) -> f32 {
    let content: f32 = visual
        .lines
        .iter()
        .map(|line| line.font_size * line.line_height)
        .sum();
    (visual.padding_top + visual.padding_bottom + visual.border_width * 2.0 + content)
        .max(visual.min_height)
}

/// Small helper so `source_render` can share the same visual assembly.
pub(crate) fn source_text_style(
    color: Color,
    weight: u16,
    italic: bool,
    underline: bool,
    mono: bool,
    background: Option<Color>,
) -> TextStyle {
    TextStyle {
        color,
        weight,
        italic,
        strikethrough: false,
        underline,
        background,
        mono,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typort_core::{InlineKind, parse_document, project_document};
    use typort_theme::ThemeMode;

    fn theme() -> ThemeTokens {
        ThemeTokens::for_mode(ThemeMode::Light)
    }

    fn project(
        text: &str,
        selection: typort_core::Selection,
    ) -> (typort_core::DocumentAst, Vec<ProjectedBlock>) {
        let ast = parse_document(text, 1);
        let projected = project_document(&ast, text, &selection);
        (ast, projected)
    }

    #[test]
    fn heading_visual_uses_heading_tokens_and_hides_markers_when_inactive() {
        let theme = theme();
        let text = "# Title";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(1000));
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.lines.len(), 1);
        assert_eq!(visual.lines[0].text, "Title");
        assert_eq!(visual.lines[0].font_size, theme.typography.font_size_h1);
        assert_eq!(visual.padding_top, theme.spacing.heading_gap_top);
        assert!(
            visual.lines[0]
                .spans
                .iter()
                .all(|s| s.color == theme.syntax_heading)
        );
    }

    #[test]
    fn strong_and_italic_styles_use_semantic_colors_from_theme() {
        let theme = theme();
        let text = "a **b** *c*";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(1000));
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        let spans = &visual.lines[0].spans;
        assert!(spans.iter().any(
            |s| s.color == theme.syntax_strong && s.weight == theme.typography.font_weight_bold
        ));
        assert!(
            spans
                .iter()
                .any(|s| s.color == theme.syntax_emphasis && s.italic)
        );
        assert!(
            !visual.lines[0].text.contains('*'),
            "inactive markers are concealed"
        );
    }

    #[test]
    fn active_block_reveals_syntax_markers_with_marker_color() {
        let theme = theme();
        let text = "**bold**";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(2));
        assert!(projected[0].reveal_syntax);
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.lines[0].text, "**bold**");
        let spans = &visual.lines[0].spans;
        assert!(spans.iter().any(|s| s.color == theme.syntax_marker));
    }

    #[test]
    fn code_fence_uses_syntect_colors_and_block_tokens() {
        let theme = theme();
        let text = "```rust\nfn main() { let x = 1; }\n```";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(1000));
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.background, Some(theme.syntax_code_block_bg));
        assert_eq!(visual.border, Some(theme.syntax_code_block_border));
        assert_eq!(visual.border_width, theme.border_width);
        assert_eq!(visual.radius, theme.radius_control);
        // Inactive fence hides the fence lines and shows the language label.
        assert_eq!(visual.language_label.as_deref(), Some("rust"));
        assert_eq!(visual.lines.len(), 1);
        let code_line = &visual.lines[0];
        assert_eq!(code_line.text, "fn main() { let x = 1; }");
        assert!(code_line.spans.iter().all(|s| s.mono));
        assert!(
            code_line
                .spans
                .iter()
                .any(|s| s.color == theme.syntax_keyword)
        );
    }

    #[test]
    fn active_code_fence_reveals_fences_and_highlights_content() {
        let theme = theme();
        let text = "```rust\nfn main() { let x = 1; }\n```";
        // Caret inside the code content activates the block.
        let (ast, projected) = project(text, typort_core::Selection::collapsed(9));
        assert!(projected[0].reveal_syntax);
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.lines.len(), 3);
        assert_eq!(visual.language_label, None);
        assert_eq!(visual.lines[0].text, "```rust");
        assert_eq!(visual.lines[1].text, "fn main() { let x = 1; }");
        assert_eq!(visual.lines[2].text, "```");
        assert!(
            visual.lines[1]
                .spans
                .iter()
                .any(|s| s.color == theme.syntax_keyword)
        );
        assert!(visual.lines[1].spans.iter().all(|s| s.mono));
    }

    #[test]
    fn task_list_marker_has_toggle_and_theme_color() {
        let theme = theme();
        let text = "- [ ] todo\n- [x] done\n";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(1000));
        let first = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert!(first.task_toggle.is_some());
        assert!(
            first.lines[0]
                .spans
                .iter()
                .any(|s| s.color == theme.syntax_task_todo)
        );
        let second = build_block_row_visual(&projected[1], &ast.blocks[1], &theme);
        assert!(
            second.lines[0]
                .spans
                .iter()
                .any(|s| s.color == theme.syntax_task_done)
        );
    }

    #[test]
    fn active_task_list_keeps_syntax_marker_and_disables_click_toggle() {
        let theme = theme();
        let text = "- [ ] todo\n";
        let caret = text.find("todo").unwrap() + 1;
        let (ast, projected) = project(text, typort_core::Selection::collapsed(caret));
        assert!(projected[0].reveal_syntax);
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.lines[0].text, "- [ ] todo");
        assert!(
            visual.task_toggle.is_none(),
            "active task rows must not hijack clicks as toggles"
        );
        let spans = &visual.lines[0].spans;
        assert!(spans.iter().any(|s| s.color == theme.syntax_marker));
        assert!(
            spans.iter().all(|s| {
                s.color != theme.syntax_task_todo && s.color != theme.syntax_task_done
            })
        );
    }

    #[test]
    fn blockquote_and_hr_use_quote_and_hr_tokens() {
        let theme = theme();
        let text = "> quoted\n\n---\n";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(1000));
        let quote = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(quote.background, Some(theme.syntax_quote_bg));
        assert_eq!(quote.left_bar, Some(theme.syntax_quote_border));
        let thematic = ast
            .blocks
            .iter()
            .position(|b| matches!(b.kind, BlockKind::ThematicBreak))
            .unwrap();
        let hr = build_block_row_visual(&projected[thematic], &ast.blocks[thematic], &theme);
        assert!(hr.hr);
        assert_eq!(hr.hr_color, Some(theme.syntax_hr));
        assert_eq!(
            quote.padding_left,
            theme.spacing.blockquote_padding_x + quote.left_bar_width
        );
        assert_eq!(
            text_origin_offset_x(&quote),
            theme.border_width + quote.left_bar_width + theme.spacing.blockquote_padding_x
        );
    }

    #[test]
    fn inline_spans_cover_line_and_respect_overlays() {
        let theme = theme();
        let base = TextStyle::from_kind(StyleKind::Plain, &theme);
        let mut highlight = TextStyle::from_kind(StyleKind::Bold, &theme);
        highlight.italic = true;
        let overlays = vec![(2..4, highlight.clone())];
        let spans = assemble_spans(6, &base, &overlays, false);
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].range, 0..2);
        assert_eq!(spans[1].range, 2..4);
        assert_eq!(spans[1].color, highlight.color);
        assert!(spans[1].italic);
        assert_eq!(spans[2].range, 4..6);
    }

    #[test]
    fn ime_underline_is_split_to_marked_range_on_later_line() {
        let theme = theme();
        let base = TextStyle::from_kind(StyleKind::Plain, &theme);
        let visual = VisualLine {
            text: "abcdef".to_owned(),
            range: 10..16,
            font_size: theme.typography.font_size_body,
            line_height: theme.typography.line_height_body,
            spans: vec![VisualSpan {
                range: 0..6,
                color: base.color,
                weight: base.weight,
                italic: false,
                strikethrough: false,
                underline: false,
                background: None,
                mono: true,
            }],
        };
        // Marked range 12..14 is byte 2..4 of the line ("cd").
        let decorations = RowDecorations {
            marked: Some(12..14),
            ..RowDecorations::default()
        };
        let runs = build_text_runs(&visual, &decorations, &theme);
        assert_eq!(
            runs.iter().map(|run| run.len).sum::<usize>(),
            visual.text.len()
        );
        assert_eq!(runs.len(), 3);
        assert!(runs[0].underline.is_none());
        assert!(runs[1].underline.is_some());
        assert_eq!(runs[1].underline.unwrap().thickness, px(theme.border_width));
        assert!(runs[2].underline.is_none());
        // A marked range on another line does not underline this line.
        let elsewhere = RowDecorations {
            marked: Some(20..22),
            ..RowDecorations::default()
        };
        let plain_runs = build_text_runs(&visual, &elsewhere, &theme);
        assert!(plain_runs.iter().all(|run| run.underline.is_none()));
    }

    #[test]
    fn marked_range_on_earlier_line_does_not_underflow() {
        let theme = theme();
        let base = TextStyle::from_kind(StyleKind::Plain, &theme);
        let visual = VisualLine {
            text: "abcdef".to_owned(),
            range: 10..16,
            font_size: theme.typography.font_size_body,
            line_height: theme.typography.line_height_body,
            spans: vec![VisualSpan {
                range: 0..6,
                color: base.color,
                weight: base.weight,
                italic: false,
                strikethrough: false,
                underline: false,
                background: None,
                mono: true,
            }],
        };
        // Entire marked range sits before this visual line (earlier row).
        let earlier = RowDecorations {
            marked: Some(2..5),
            ..RowDecorations::default()
        };
        let runs = build_text_runs(&visual, &earlier, &theme);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].underline.is_none());
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), 6);

        // Marked range crossing into this line only underlines the overlap.
        let overlap = RowDecorations {
            marked: Some(4..12),
            ..RowDecorations::default()
        };
        let runs = build_text_runs(&visual, &overlap, &theme);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].len, 2);
        assert!(runs[0].underline.is_some());
        assert!(runs[1].underline.is_none());
    }

    #[test]
    fn decoration_thickness_comes_from_theme_border_width() {
        let theme = theme();
        let base = TextStyle::from_kind(StyleKind::Plain, &theme);
        let visual = VisualLine {
            text: "abc".to_owned(),
            range: 0..3,
            font_size: theme.typography.font_size_body,
            line_height: theme.typography.line_height_body,
            spans: vec![VisualSpan {
                range: 0..3,
                color: base.color,
                weight: base.weight,
                italic: false,
                strikethrough: true,
                underline: true,
                background: None,
                mono: false,
            }],
        };
        let runs = build_text_runs(&visual, &RowDecorations::default(), &theme);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].underline.unwrap().thickness, px(theme.border_width));
        assert_eq!(
            runs[0].strikethrough.unwrap().thickness,
            px(theme.border_width)
        );
    }

    #[test]
    fn inline_kind_is_visible_through_projected_text() {
        // Sanity check that projection + visual agree on concealed markers.
        let text = "hello `code` world";
        let (ast, projected) = project(text, typort_core::Selection::collapsed(1000));
        assert_eq!(projected[0].display_text, "hello code world");
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme());
        let colors: Vec<_> = visual.lines[0].spans.iter().map(|s| s.color).collect();
        assert!(colors.contains(&theme().syntax_code));
        assert!(
            ast.blocks[0]
                .inlines
                .iter()
                .any(|s| matches!(s.kind, InlineKind::InlineCode))
        );
    }

    #[test]
    fn build_text_runs_snaps_mid_character_spans_to_boundaries() {
        let theme = theme();
        let base = TextStyle::from_kind(StyleKind::Plain, &theme);
        let bold = TextStyle::from_kind(StyleKind::Bold, &theme);
        let span = |range: Range<usize>, color: Color| VisualSpan {
            range,
            color,
            weight: base.weight,
            italic: false,
            strikethrough: false,
            underline: false,
            background: None,
            mono: false,
        };
        // "中文a": 中 = 0..3, 文 = 3..6, a = 6..7. Spans split inside both CJK
        // characters (0..1 and 1..4) must be snapped back to char boundaries.
        let visual = VisualLine {
            text: "中文a".to_owned(),
            range: 0..7,
            font_size: theme.typography.font_size_body,
            line_height: theme.typography.line_height_body,
            spans: vec![
                span(0..1, bold.color),
                span(1..4, base.color),
                span(4..7, bold.color),
            ],
        };
        let runs = build_text_runs(&visual, &RowDecorations::default(), &theme);
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), 7);
        let mut offset = 0;
        for run in &runs {
            assert!(run.len > 0);
            assert!(visual.text.is_char_boundary(offset));
            offset += run.len;
            assert!(
                visual.text.is_char_boundary(offset),
                "run boundary {offset} splits a UTF-8 character"
            );
        }
        assert_eq!(offset, visual.text.len());
    }

    #[test]
    fn build_text_runs_falls_back_when_spans_leave_gaps() {
        let theme = theme();
        let base = TextStyle::from_kind(StyleKind::Plain, &theme);
        // Spans that collapse after boundary snapping leave the line
        // uncovered; the renderer must fall back to one plain full-line run.
        let visual = VisualLine {
            text: "中文".to_owned(),
            range: 0..6,
            font_size: theme.typography.font_size_body,
            line_height: theme.typography.line_height_body,
            spans: vec![VisualSpan {
                range: 0..1,
                color: base.color,
                weight: base.weight,
                italic: false,
                strikethrough: false,
                underline: false,
                background: None,
                mono: false,
            }],
        };
        let runs = build_text_runs(&visual, &RowDecorations::default(), &theme);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len, 6);
    }
}
