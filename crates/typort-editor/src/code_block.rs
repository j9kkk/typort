//! Fenced code block rendering for Live Preview mode.
//!
//! A fenced code block is rendered as a soft-wrapped code body under its own
//! independent top info bar ([`CodeBlockHeader`]). The language label lives in
//! that bar instead of floating over the first code line, so long code lines
//! (commands, URLs) wrap inside the body and can never overlap the label.
//! Body lines keep the same `OffsetMap` display-space byte ranges as the rest
//! of the editor, so caret, selection and search mapping stay exact.

use std::ops::Range;

use gpui::{App, Bounds, Corners, Pixels, ShapedLine, TextAlign, Window, fill, point, px, size};
use typort_core::{BlockKind, BlockNode, ProjectedBlock};
use typort_theme::{Color, ThemeTokens};

use crate::block_render::{
    RowVisual, TextStyle, VisualLine, assemble_spans, split_display_lines, syntax_class_color,
    to_hsla,
};
use crate::highlight::{HighlightSpan, highlight_code};

/// Independent top info bar of an inactive fenced code block.
///
/// The bar is a separate vertical band above the code body. `height` includes
/// the top padding, one caption line, the bottom padding and the divider line,
/// so the body always starts at or below `border_width + height`.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlockHeader {
    /// Trimmed language label (never empty for a rendered header).
    pub language: String,
    /// Total bar height: `padding_top * 2 + line_height + divider_width`.
    pub height: f32,
    pub padding_left: f32,
    pub padding_right: f32,
    pub padding_top: f32,
    pub font_size: f32,
    /// Pixel height of one caption line.
    pub line_height: f32,
    pub color: Color,
    /// Intended band color. It defaults to the same token as the rounded row
    /// frame (`syntax_code_block_bg`), so [`CodeBlockHeader::band_fill`]
    /// normally emits no fill at all.
    pub background: Color,
    pub divider: Color,
    pub divider_width: f32,
}

/// A header-band fill emitted only when the band owns a color distinct from
/// the rounded row frame behind it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaderBandFill {
    pub color: Color,
    /// Inner top corner radius matching the rounded row frame
    /// (`radius - border_width`, clamped at zero).
    pub top_radius: f32,
    /// The band always sits flush on the body below, so bottom corners stay
    /// square and the fill never leaks above the top border.
    pub bottom_radius: f32,
}

impl CodeBlockHeader {
    pub fn new(language: impl Into<String>, theme: &ThemeTokens) -> Self {
        let font_size = theme.typography.font_size_caption;
        let line_height = font_size * theme.typography.line_height_ui;
        let padding_top = theme.spacing.xs;
        let divider_width = theme.border_width;
        Self {
            language: language.into(),
            height: padding_top * 2.0 + line_height + divider_width,
            padding_left: theme.spacing.code_block_padding_x,
            padding_right: theme.spacing.code_block_padding_x,
            padding_top,
            font_size,
            line_height,
            color: theme.syntax_code_block_border,
            background: theme.syntax_code_block_bg,
            divider: theme.syntax_code_block_border,
            divider_width,
        }
    }

    /// Bottom edge of the divider relative to the row top (before paddings).
    pub fn bottom(&self, border_width: f32) -> f32 {
        border_width + self.height
    }

    /// Decide whether the header band paints its own background fill.
    ///
    /// The code block's rounded row frame already fills the whole row,
    /// header band included, with `row_background`. When the header shares
    /// that color (the default: both use `syntax_code_block_bg`) the band must
    /// not repaint it: a second fill would square off the frame's rounded top
    /// corners and, because focus mode dims every color token including this
    /// one, alpha-blend translucent band pixels twice over the body. A
    /// distinct header color is only painted on the frame's inner top corners.
    pub fn band_fill(
        &self,
        row_background: Option<Color>,
        radius: f32,
        border_width: f32,
    ) -> Option<HeaderBandFill> {
        if row_background == Some(self.background) {
            return None;
        }
        Some(HeaderBandFill {
            color: self.background,
            top_radius: (radius - border_width).max(0.0),
            bottom_radius: 0.0,
        })
    }

    /// Paint the independent info bar: optional band background (only when
    /// [`Self::band_fill`] says the band differs from the row frame), divider
    /// line and the right-aligned language label. The band occupies
    /// `[row.y + border_width, row.y + border_width + height]`, above the code
    /// body, so code lines can never overlap the label.
    pub fn paint(
        &self,
        row_bounds: Bounds<Pixels>,
        visual: &RowVisual,
        label: Option<&ShapedLine>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let border_width = visual.border_width;
        let inner_left = px(row_bounds.origin.x.as_f32() + border_width);
        let inner_right =
            px(row_bounds.origin.x.as_f32() + row_bounds.size.width.as_f32() - border_width);
        let inner_width = (inner_right.as_f32() - inner_left.as_f32()).max(0.0);
        let top = px(row_bounds.origin.y.as_f32() + border_width);
        let divider_width = px(self.divider_width);
        let bar_height = (self.height - self.divider_width).max(0.0);
        if let Some(band) = self.band_fill(visual.background, visual.radius, border_width) {
            let top_radius = px(band.top_radius);
            let bottom_radius = px(band.bottom_radius);
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(inner_left, top),
                        size(px(inner_width), px(bar_height)),
                    ),
                    to_hsla(band.color),
                )
                .corner_radii(Corners {
                    top_left: top_radius,
                    top_right: top_radius,
                    bottom_left: bottom_radius,
                    bottom_right: bottom_radius,
                }),
            );
        }
        if self.divider_width > 0.0 {
            window.paint_quad(fill(
                Bounds::new(
                    point(inner_left, px(top.as_f32() + bar_height)),
                    size(px(inner_width), divider_width),
                ),
                to_hsla(self.divider),
            ));
        }
        if let Some(label) = label {
            let x = px(
                (inner_right.as_f32() - self.padding_right - label.width().as_f32())
                    .max(inner_left.as_f32()),
            );
            let y = px(top.as_f32() + self.padding_top);
            let _ = label.paint(
                point(x, y),
                px(self.line_height),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

/// Build the live-preview visual for a fenced code block.
///
/// The code body is a list of ordinary [`VisualLine`]s; soft wrapping happens
/// in [`crate::wrapped_text::RowElement`] using the available row width minus
/// paddings and border, exactly like paragraphs. The language label is moved
/// into [`CodeBlockHeader`] so it never shares pixels with body text.
pub fn build_code_block_visual(
    projected: &ProjectedBlock,
    block: &BlockNode,
    theme: &ThemeTokens,
) -> RowVisual {
    let typo = &theme.typography;
    let font_size = typo.font_size_code;
    let line_height = typo.line_height_code;
    let base_style = TextStyle::for_code(theme);

    let mut visual = RowVisual {
        background: Some(theme.syntax_code_block_bg),
        border: Some(theme.syntax_code_block_border),
        border_width: theme.border_width,
        radius: theme.radius_control,
        padding_left: theme.spacing.code_block_padding_x,
        padding_right: theme.spacing.code_block_padding_x,
        padding_bottom: theme.spacing.code_block_padding_y,
        hr_thickness: theme.border_width,
        ..RowVisual::default()
    };

    let (language, code_highlights): (Option<&str>, Option<(usize, Vec<HighlightSpan>)>) =
        match &block.kind {
            BlockKind::CodeFence {
                language,
                content_range,
                ..
            } => {
                let offset_map = &projected.offset_map;
                let content_start = offset_map.buffer_to_display(content_range.start);
                let code = projected
                    .display_text
                    .get(content_start..content_start + content_range.len())
                    .unwrap_or("");
                let spans = highlight_code(code, language.as_deref());
                (
                    language.as_deref(),
                    Some((content_start, spans.as_ref().clone())),
                )
            }
            _ => (None, None),
        };

    // The info bar only exists for inactive blocks with a non-empty language,
    // mirroring the old label visibility rule; active blocks reveal the fence
    // lines themselves and need no header.
    let header = if !projected.reveal_syntax {
        language
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(|label| CodeBlockHeader::new(label, theme))
    } else {
        None
    };
    visual.padding_top = if header.is_some() {
        theme.spacing.xs
    } else {
        theme.spacing.code_block_padding_y
    };
    visual.code_header = header;

    let display = &projected.display_text;
    let raw_lines = split_display_lines(display);
    let mut lines = Vec::with_capacity(raw_lines.len());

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

        let spans = assemble_spans(line_len, &base_style, &overlays, true);
        lines.push(VisualLine {
            text,
            range: line_range,
            font_size,
            line_height,
            spans,
        });
    }

    visual.lines = lines;
    visual
}

#[cfg(test)]
mod tests {
    use super::*;
    use typort_core::{DocumentAst, ProjectedBlock, Selection, parse_document, project_document};
    use typort_theme::ThemeMode;

    fn theme() -> ThemeTokens {
        ThemeTokens::for_mode(ThemeMode::Light)
    }

    fn project(text: &str, selection: Selection) -> (DocumentAst, Vec<ProjectedBlock>) {
        let ast = parse_document(text, 1);
        let projected = project_document(&ast, text, &selection);
        (ast, projected)
    }

    #[test]
    fn code_fence_uses_syntect_colors_and_block_tokens() {
        let theme = theme();
        let text = "```rust\nfn main() { let x = 1; }\n```";
        let (ast, projected) = project(text, Selection::collapsed(1000));
        let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.background, Some(theme.syntax_code_block_bg));
        assert_eq!(visual.border, Some(theme.syntax_code_block_border));
        assert_eq!(visual.border_width, theme.border_width);
        assert_eq!(visual.radius, theme.radius_control);
        // Inactive fence hides the fence lines and shows the language label in
        // its own top info bar.
        let header = visual.code_header.as_ref().expect("language header");
        assert_eq!(header.language, "rust");
        assert!(header.height > 0.0);
        assert_eq!(
            header.height,
            header.padding_top * 2.0 + header.line_height + header.divider_width
        );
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
    fn active_code_fence_reveals_fences_and_has_no_header() {
        let theme = theme();
        let text = "```rust\nfn main() { let x = 1; }\n```";
        // Caret inside the code content activates the block.
        let (ast, projected) = project(text, Selection::collapsed(9));
        assert!(projected[0].reveal_syntax);
        let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
        assert_eq!(visual.lines.len(), 3);
        assert!(visual.code_header.is_none());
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
    fn fence_without_language_has_no_header() {
        let theme = theme();
        let text = "```\nplain code\n```";
        let (ast, projected) = project(text, Selection::collapsed(1000));
        let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
        assert!(visual.code_header.is_none());
        assert_eq!(visual.lines.len(), 1);
        assert_eq!(visual.lines[0].text, "plain code");
    }

    #[test]
    fn code_body_starts_below_header_band() {
        let theme = theme();
        let text = "```bash\ncurl -fsSL https://example.com/very/long/install/script/that/keeps/going/and/going.sh | sh\n```";
        let (ast, projected) = project(text, Selection::collapsed(1000));
        let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
        let header = visual.code_header.as_ref().unwrap();
        let header_bottom = header.bottom(visual.border_width);
        // The body starts after the header's bottom edge plus its own padding.
        let body_top = visual.border_width + header.height + visual.padding_top;
        assert!(
            body_top >= header_bottom,
            "body top {body_top} overlaps header bottom {header_bottom}"
        );
        assert!(visual.padding_top > 0.0);
        // The long command stays one logical code line; wrapping happens in
        // the shared wrapped-text element against the row's available width.
        assert_eq!(visual.lines.len(), 1);
        assert!(
            visual.lines[0]
                .text
                .contains("https://example.com/very/long")
        );
    }

    #[test]
    fn header_band_never_repaints_background_shared_with_rounded_frame() {
        let theme = theme();
        let text = "```rust\nfn main() {}\n```";
        let (ast, projected) = project(text, Selection::collapsed(1000));
        let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
        let header = visual.code_header.as_ref().expect("language header");
        // The rounded row frame already fills the whole row, header band
        // included, with the exact same token the header carries.
        assert_eq!(visual.background, Some(theme.syntax_code_block_bg));
        assert_eq!(header.background, theme.syntax_code_block_bg);
        assert_eq!(visual.radius, theme.radius_control);
        assert_eq!(
            header.band_fill(visual.background, visual.radius, visual.border_width),
            None,
            "same-color band must not repaint over the rounded frame corners"
        );
    }

    #[test]
    fn header_band_stays_fill_free_under_focus_mode_dimming() {
        let theme = theme();
        let text = "```rust\nfn main() {}\n```";
        let (ast, projected) = project(text, Selection::collapsed(1000));
        let mut visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
        // Focus mode scales both the row background and the header background
        // by the same dim factor; a band fill would double-blend the alpha.
        assert!(theme.focus_dim_opacity < 1.0);
        crate::block_render::apply_focus_dim(&mut visual, theme.focus_dim_opacity);
        let header = visual.code_header.as_ref().expect("language header");
        assert_eq!(visual.background, Some(header.background));
        assert!(
            header
                .band_fill(visual.background, visual.radius, visual.border_width)
                .is_none(),
            "dimmed focus-mode band must not be painted a second time"
        );
    }

    #[test]
    fn distinct_header_color_fills_only_inner_top_corners() {
        let theme = theme();
        let mut header = CodeBlockHeader::new("rust", &theme);
        header.background = theme.syntax_keyword;
        assert_ne!(header.background, theme.syntax_code_block_bg);
        let band = header
            .band_fill(
                Some(theme.syntax_code_block_bg),
                theme.radius_control,
                theme.border_width,
            )
            .expect("distinct header color owns a band fill");
        assert_eq!(band.color, theme.syntax_keyword);
        assert_eq!(band.top_radius, theme.radius_control - theme.border_width);
        assert_eq!(band.bottom_radius, 0.0);
        // A frame without a background cannot absorb the band color either.
        assert!(
            header
                .band_fill(None, theme.radius_control, theme.border_width)
                .is_some()
        );
        // Squeezed radii clamp to zero instead of going negative.
        let squeezed = header
            .band_fill(Some(theme.bg), 0.5, theme.border_width)
            .expect("band fill");
        assert_eq!(squeezed.top_radius, 0.0);
    }
}
