//! Live-preview block rendering for [`crate::EditorView`].
//!
//! The module has two halves:
//! * Pure functions (`build_block_row_visual`, `assemble_spans`, ...) that turn
//!   a [`ProjectedBlock`] plus its [`BlockKind`] into theme-driven line/span
//!   geometry. They are deterministic and unit-tested without GPUI.
//! * [`RowElement`], a custom GPUI element that shapes the visual lines with
//!   `Window::text_system`, paints backgrounds/selection/IME underline/caret
//!   and records its geometry in the shared layout cache for mouse hit-testing.

use std::ops::Range;

use gpui::{Hsla, Rgba};
use typort_core::{BlockKind, BlockNode, ProjectedBlock, StyleKind};
use typort_theme::{Color, ThemeTokens};

use crate::highlight::SyntaxClass;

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

    pub(crate) fn for_code(theme: &ThemeTokens) -> Self {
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
    /// Independent top info bar of an inactive fenced code block (language
    /// label). Painted above the code body so no code line can overlap it.
    pub code_header: Option<crate::code_block::CodeBlockHeader>,
    /// Line-number gutter painted inside a Source-mode row. The gutter width
    /// is subtracted from the wrap width so wrapped continuation lines stay
    /// blank on the left and text never overflows the row.
    pub gutter: Option<RowGutter>,
    /// Opacity multiplier applied to the row in focus mode (`1.0` = fully
    /// opaque; non-active blocks use `ThemeTokens::focus_dim_opacity`).
    pub dim_opacity: f32,
}

/// Source-mode line-number gutter owned by a row.
#[derive(Debug, Clone, PartialEq)]
pub struct RowGutter {
    pub label: String,
    pub width: f32,
    pub padding_right: f32,
    pub font_size: f32,
    /// Pixel height of the gutter line (one visual line).
    pub line_height: f32,
    pub color: Color,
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
            code_header: None,
            gutter: None,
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

// ---- Pure visual builders --------------------------------------------------

/// Build the live-preview visual for a projected block.
pub fn build_block_row_visual(
    projected: &ProjectedBlock,
    block: &BlockNode,
    theme: &ThemeTokens,
) -> RowVisual {
    if matches!(block.kind, BlockKind::CodeFence { .. }) {
        return crate::code_block::build_code_block_visual(projected, block, theme);
    }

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
        _ => (typo.font_size_body, typo.line_height_body),
    };
    let base_style = match &block.kind {
        BlockKind::Heading { level, .. } => TextStyle::from_kind(StyleKind::Heading(*level), theme),
        BlockKind::BlockQuote { .. } => TextStyle::from_kind(StyleKind::Quote, theme),
        BlockKind::ThematicBreak => TextStyle::from_kind(StyleKind::ThematicBreak, theme),
        _ => TextStyle::from_kind(StyleKind::Plain, theme),
    };

    let display = &projected.display_text;
    let raw_lines = split_display_lines(display);
    let mut lines = Vec::with_capacity(raw_lines.len());
    let offset_map = &projected.offset_map;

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

        let spans = assemble_spans(line_len, &base_style, &overlays, false);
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
        BlockKind::Blank => {
            visual.min_height = theme.spacing.paragraph_gap;
        }
        BlockKind::CodeFence { .. } => unreachable!("code fences are built by code_block"),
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
    if let Some(header) = &mut visual.code_header {
        header.color = scale_alpha(header.color, opacity);
        header.background = scale_alpha(header.background, opacity);
        header.divider = scale_alpha(header.divider, opacity);
    }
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
    use typort_core::{InlineKind, Selection, parse_document, project_document};
    use typort_theme::ThemeMode;

    fn theme() -> ThemeTokens {
        ThemeTokens::for_mode(ThemeMode::Light)
    }

    fn project(
        text: &str,
        selection: Selection,
    ) -> (typort_core::DocumentAst, Vec<ProjectedBlock>) {
        let ast = parse_document(text, 1);
        let projected = project_document(&ast, text, &selection);
        (ast, projected)
    }

    #[test]
    fn heading_visual_uses_heading_tokens_and_hides_markers_when_inactive() {
        let theme = theme();
        let text = "# Title";
        let (ast, projected) = project(text, Selection::collapsed(1000));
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
        let (ast, projected) = project(text, Selection::collapsed(1000));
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
        let (ast, projected) = project(text, Selection::collapsed(2));
        assert!(projected[0].reveal_syntax);
        let visual = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.lines[0].text, "**bold**");
        let spans = &visual.lines[0].spans;
        assert!(spans.iter().any(|s| s.color == theme.syntax_marker));
    }

    #[test]
    fn task_list_marker_has_toggle_and_theme_color() {
        let theme = theme();
        let text = "- [ ] todo\n- [x] done\n";
        let (ast, projected) = project(text, Selection::collapsed(1000));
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
        let (ast, projected) = project(text, Selection::collapsed(caret));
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
        let (ast, projected) = project(text, Selection::collapsed(1000));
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
            crate::wrapped_text::text_origin_offset_x(&quote),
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
    fn inline_kind_is_visible_through_projected_text() {
        // Sanity check that projection + visual agree on concealed markers.
        let text = "hello `code` world";
        let (ast, projected) = project(text, Selection::collapsed(1000));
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
}
