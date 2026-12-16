//! Custom GPUI element for soft-wrapped editor rows.
//!
//! [`RowElement`] measures each logical line with
//! `window.text_system().shape_text(..., Some(wrap_width), None)`, records the
//! wrapped visual geometry in [`LayoutCache`] for caret/hit-testing and paints
//! backgrounds, selection/search highlights, code-block headers, gutters,
//! wrapped text and caret. [`crate::wrapped_text`] owns the pure layout math.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, BorderStyle, Bounds, Corners, Edges, Element, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, PaintQuad, Pixels, ShapedLine, SharedString, Style, TextAlign,
    TextRun, Window, fill, point, px, relative, size,
};
use typort_core::ByteOffset;

use crate::block_render::{RowKind, RowVisual, search_highlight_runs, to_hsla};
use crate::wrapped_text::{
    MeasuredRow, RowGeometry, WrappedTextLine, font_for, header_height, row_height, row_wrap_width,
    shape_row, text_origin_offset_x, wrapped_line_count,
};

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

/// A visible row (live-preview block or source line) rendered as soft-wrapped
/// text with decorations, gutter and code-block header.
pub struct RowElement {
    pub view: gpui::Entity<crate::view::EditorView>,
    pub kind: RowKind,
    pub cache: Rc<LayoutCache>,
}

/// Prepaint output consumed by `paint`.
pub struct RenderedRow {
    pub lines: Vec<WrappedTextLine>,
    pub task_toggle: Option<Bounds<Pixels>>,
    pub header_label: Option<ShapedLine>,
    pub gutter_label: Option<ShapedLine>,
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

pub struct RowLayoutState {
    visual: Option<RowVisual>,
    measured: Rc<RefCell<Option<MeasuredRow>>>,
}

impl Element for RowElement {
    type RequestLayoutState = RowLayoutState;
    type PrepaintState = Option<(RowVisual, RenderedRow)>;

    fn id(&self) -> Option<gpui::ElementId> {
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
        let (visual, decorations, theme) = {
            let view = self.view.read(cx);
            (
                view.row_visual(self.kind),
                view.row_decorations(self.kind),
                view.theme.clone(),
            )
        };
        let measured = Rc::new(RefCell::new(None));
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let Some(visual_for_measure) = visual.clone() else {
            style.size.height = px(0.0).into();
            let layout_id = window.request_layout(style, [], cx);
            return (layout_id, RowLayoutState { visual, measured });
        };

        let slot = measured.clone();
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let row_width = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
                });
                let wrap_width =
                    row_width.map(|width| row_wrap_width(&visual_for_measure, width.as_f32()));
                let measured_row = shape_row(
                    &visual_for_measure,
                    &decorations,
                    &theme,
                    wrap_width,
                    window.text_system(),
                );
                let height = row_height(&visual_for_measure, &measured_row);
                let width = row_width.unwrap_or_else(|| px(measured_row.natural_width().ceil()));
                *slot.borrow_mut() = Some(measured_row);
                size(width, px(height))
            },
        );
        (layout_id, RowLayoutState { visual, measured })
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
        let visual = request_layout.visual.take()?;
        let (theme, decorations, fallback_offset) = {
            let view = self.view.read(cx);
            (
                view.theme.clone(),
                view.row_decorations(self.kind),
                view.fallback_offset(self.kind),
            )
        };

        let expected_wrap = row_wrap_width(&visual, bounds.size.width.as_f32());
        let measured = request_layout.measured.borrow_mut().take();
        let measured = match measured {
            Some(measured)
                if measured
                    .wrap_width
                    .is_some_and(|width| (width - expected_wrap).abs() < 0.5) =>
            {
                measured
            }
            _ => shape_row(
                &visual,
                &decorations,
                &theme,
                Some(expected_wrap),
                window.text_system(),
            ),
        };

        let gutter_width = visual.gutter.as_ref().map_or(0.0, |gutter| gutter.width);
        let text_x = px(bounds.origin.x.as_f32() + text_origin_offset_x(&visual) + gutter_width);
        let mut y = px(bounds.origin.y.as_f32()
            + visual.border_width
            + header_height(&visual)
            + visual.padding_top);
        let mut lines = Vec::with_capacity(measured.lines.len());
        for line in &measured.lines {
            let line_height_px = line.line_height;
            lines.push(WrappedTextLine {
                origin: point(text_x, y),
                line_height: line_height_px,
                display_range: line.display_range.clone(),
                wrapped: line.wrapped.clone(),
            });
            let count = wrapped_line_count(&line.wrapped) as f32;
            y = px(y.as_f32() + line_height_px.as_f32() * count);
        }

        let header_label = visual.code_header.as_ref().map(|header| {
            let run = TextRun {
                len: header.language.len(),
                font: font_for(&theme, true, theme.typography.font_weight_medium, false),
                color: to_hsla(header.color),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window.text_system().shape_line(
                SharedString::from(header.language.clone()),
                px(header.font_size),
                &[run],
                None,
            )
        });

        let gutter_label = visual.gutter.as_ref().map(|gutter| {
            let run = TextRun {
                len: gutter.label.len(),
                font: font_for(&theme, true, theme.typography.font_weight_regular, false),
                color: to_hsla(gutter.color),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window.text_system().shape_line(
                SharedString::from(gutter.label.clone()),
                px(gutter.font_size),
                &[run],
                None,
            )
        });

        let task_toggle = visual.task_toggle.as_ref().and_then(|toggle| {
            lines.iter().find_map(|line| {
                let start = toggle.marker_range.start.max(line.display_range.start);
                let end = toggle.marker_range.end.min(line.display_range.end);
                if end <= start {
                    return None;
                }
                let local_start = start - line.display_range.start;
                let local_end = end - line.display_range.start;
                let start_pos = line.position_for_local_index(local_start);
                let end_pos = line.position_for_local_index(local_end);
                let x1 = px(line.origin.x.as_f32() + start_pos.x.as_f32());
                let x2 = px(line.origin.x.as_f32() + end_pos.x.as_f32());
                Some(Bounds::new(
                    point(x1, px(line.origin.y.as_f32() + start_pos.y.as_f32())),
                    size((x2 - x1).max(px(4.0)), line.line_height),
                ))
            })
        });

        self.cache.insert(RowGeometry {
            kind: self.kind,
            bounds,
            lines: lines.clone(),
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
            header_label,
            gutter_label,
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
                    px(bounds.origin.x.as_f32() + visual.border_width),
                    px(bounds.origin.y.as_f32() + visual.border_width),
                ),
                size(
                    px(visual.left_bar_width),
                    px((bounds.size.height.as_f32() - visual.border_width * 2.0).max(0.0)),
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
                        px(bounds.origin.y.as_f32()
                            + (bounds.size.height.as_f32() - thickness.as_f32()) / 2.0),
                    ),
                    size(bounds.size.width, thickness),
                );
                window.paint_quad(fill(line_bounds, to_hsla(color)));
            }
            return;
        }

        // Independent top info bar of a fenced code block. Painted above the
        // code body by code_block so long code lines never touch the label.
        if let Some(header) = &visual.code_header {
            header.paint(
                bounds,
                visual.border_width,
                rendered.header_label.as_ref(),
                window,
                cx,
            );
        }

        // Source-mode line number gutter. Painted once at the row top so soft
        // wrapped continuation lines keep the gutter blank.
        if let (Some(gutter), Some(label)) = (&visual.gutter, &rendered.gutter_label) {
            let x = px((bounds.origin.x.as_f32() + gutter.width
                - gutter.padding_right
                - label.width().as_f32())
            .max(bounds.origin.x.as_f32()));
            let _ = label.paint(
                point(x, bounds.origin.y),
                px(gutter.line_height),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        // Search match backgrounds sit behind selection and text.
        for (range, color) in &rendered.search_highlights {
            for line in &rendered.lines {
                for rect in line.rects_for_range(range.clone()) {
                    window.paint_quad(fill(rect, *color));
                }
            }
        }

        // Selection backgrounds behind the text.
        if let Some(selection) = &rendered.selection {
            for line in &rendered.lines {
                for rect in line.rects_for_range(selection.clone()) {
                    window.paint_quad(fill(rect, rendered.selection_bg));
                }
            }
        }

        // Text and inline backgrounds / underlines.
        for line in &rendered.lines {
            let _ = line.wrapped.paint_background(
                line.origin,
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            let _ = line.wrapped.paint(
                line.origin,
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        // Caret in wrapped visual coordinates.
        if let Some(caret) = rendered.caret
            && let Some(line) = rendered
                .lines
                .iter()
                .find(|line| caret >= line.display_range.start && caret <= line.display_range.end)
        {
            let local = caret
                .saturating_sub(line.display_range.start)
                .min(line.display_range.len());
            let pos = line.position_for_local_index(local);
            let x = px(line.origin.x.as_f32() + pos.x.as_f32());
            let y = px(line.origin.y.as_f32() + pos.y.as_f32());
            let rect = Bounds::new(point(x, y), size(rendered.caret_width, line.line_height));
            window.paint_quad(fill(rect, rendered.caret_color));
        }
    }
}
