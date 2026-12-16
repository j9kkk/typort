//! Minimal custom titlebar shared by macOS and Windows, plus the menu bar
//! slot consumed on Windows and Linux.
//!
//! macOS keeps the native traffic lights inside a transparent full-size
//! titlebar: a symmetric `76px` left/right inset reserves space for them and
//! keeps the filename truly centered. Windows renders its own caption area:
//! menu bar slot + left-aligned filename + dirty dot, right-aligned standard
//! minimize/maximize/close controls backed by [`WindowControlArea`] hit tests
//! (`HTCAPTION`/`HTMINBUTTON`/`HTMAXBUTTON`/`HTCLOSE`). The native hit areas
//! are the single source of truth on Windows: caption buttons carry no GPUI
//! `on_click` handler, so `WM_NCLBUTTONUP` cannot both run a click callback
//! and the native `SW_MINIMIZE`/`SW_MAXIMIZE`/`SW_CLOSE` transition.
//! Caption glyphs are pure GPUI vector geometry ([`CaptionGlyphGeometry`],
//! 10×10 box, 1px strokes) — never font glyphs — and the maximize/restore
//! glyph follows [`TitlebarModel::maximized`] (`window.is_maximized()`).
//! Interactive titlebar elements (mode chip, menu bar, caption buttons) call
//! [`InteractiveElement::occlude`] so the full-width drag layer painted
//! underneath never enters the hit-test list at their coordinates — on macOS
//! this keeps clicks from falling through to `start_window_move`, and on
//! Windows it keeps `WM_NCHITTEST` from classifying them as `HTCAPTION`.
//! Linux uses native server-side decorations for the window buttons, so it
//! draws the menu bar slot + document title group without caption controls.
//! Windows and Linux also draw the embedded 16×16 brand mark
//! ([`crate::app_icon::render_brand_icon`]) at the very left, before the
//! 「文件」 menu — macOS keeps its native traffic lights there instead.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClickEvent, DispatchPhase, Div, FocusHandle, FontFallbacks, FontWeight, Hitbox,
    HitboxBehavior, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    PathBuilder, Pixels, Rgba, Stateful, Window, WindowControlArea, canvas, div, fill, font, point,
    px,
};
use typort_theme::{Color, ThemeTokens};

use crate::app_icon::{self, TITLEBAR_ICON_SIZE};

/// Status chip shown while the canvas is in Source mode; clicking it exits
/// back to Live Preview.
pub const MODE_CHIP_LABEL: &str = "Source Code ×";

/// Whether the titlebar chrome is part of the visible shell. Zen mode hides
/// the whole titlebar (and its window controls row) in the workspace shell.
pub const fn titlebar_visible(zen_mode: bool) -> bool {
    !zen_mode
}

/// macOS traffic-light inset reserved on both sides of the centered title.
pub const MACOS_TRAFFIC_LIGHT_INSET: f32 = 76.0;

/// Windows standard caption-button width (`46px`) — wide enough to be an
/// easy pointer target on the titlebar.
pub const WINDOW_CONTROL_WIDTH: f32 = 46.0;

/// Three caption buttons (minimize, maximize/restore, close).
pub const WINDOW_CONTROLS_WIDTH: f32 = WINDOW_CONTROL_WIDTH * 3.0;

/// Side of the square vector caption icon in logical pixels.
pub const CAPTION_ICON_SIZE: f32 = 10.0;

/// Stroke width of every vector caption icon line.
pub const CAPTION_ICON_STROKE: f32 = 1.0;

/// Host window chrome convention this build targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlebarPlatform {
    /// Native traffic lights, centered filename.
    MacOs,
    /// Menu bar slot, owner-drawn vector caption buttons, left-aligned title.
    Windows,
    /// Native window buttons, in-titlebar menu bar slot, left-aligned title.
    Linux,
}

impl TitlebarPlatform {
    /// The platform this binary was compiled for.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Resolved layout metrics for one platform's titlebar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitlebarLayout {
    /// Platform the layout was resolved for.
    pub platform: TitlebarPlatform,
    /// Left inset reserving native traffic lights (macOS only).
    pub left_inset: f32,
    /// Right inset mirroring the left one so the title stays centered (macOS).
    pub right_inset: f32,
    /// Whether owner-drawn minimize/maximize/close buttons are shown.
    pub show_window_controls: bool,
    /// Whether the Chinese menu bar slot is rendered at the left.
    pub show_menu_bar: bool,
    /// Whether the 16×16 brand icon is drawn at the left edge, before the
    /// menu bar (Windows/Linux; macOS keeps native traffic lights there).
    pub show_brand_icon: bool,
    /// Whether the title group is centered instead of left-aligned.
    pub centered_title: bool,
}

/// Pure platform-to-layout mapping consumed by both rendering and tests.
pub const fn layout_for(platform: TitlebarPlatform) -> TitlebarLayout {
    match platform {
        TitlebarPlatform::MacOs => TitlebarLayout {
            platform,
            left_inset: MACOS_TRAFFIC_LIGHT_INSET,
            right_inset: MACOS_TRAFFIC_LIGHT_INSET,
            show_window_controls: false,
            show_menu_bar: false,
            show_brand_icon: false,
            centered_title: true,
        },
        TitlebarPlatform::Windows => TitlebarLayout {
            platform,
            left_inset: 0.0,
            right_inset: 0.0,
            show_window_controls: true,
            show_menu_bar: true,
            show_brand_icon: true,
            centered_title: false,
        },
        TitlebarPlatform::Linux => TitlebarLayout {
            platform,
            left_inset: 0.0,
            right_inset: 0.0,
            show_window_controls: false,
            show_menu_bar: true,
            show_brand_icon: true,
            centered_title: false,
        },
    }
}

/// The source-mode chip's label, when it should be visible.
pub const fn mode_chip_label(source_mode: bool) -> Option<&'static str> {
    if source_mode {
        Some(MODE_CHIP_LABEL)
    } else {
        None
    }
}

/// View-model passed from the workspace to the titlebar renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitlebarModel<'a> {
    /// Current document file name (`Untitled.md` before first save).
    pub file_name: &'a str,
    /// Whether the document has unsaved changes.
    pub dirty: bool,
    /// Whether the canvas is in Source mode (shows the mode chip).
    pub source_mode: bool,
    /// Whether the window is currently maximized (`window.is_maximized()`).
    pub maximized: bool,
}

/// Owner-drawn caption button identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionButton {
    /// Minimize.
    Minimize,
    /// Maximize when restored, restore when maximized.
    Maximize,
    /// Close.
    Close,
}

/// Vector glyph painted inside a caption button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionGlyph {
    /// Horizontal 10px line.
    Minimize,
    /// Single 10×10 square frame.
    Maximize,
    /// Two offset 8×8 square frames (front bottom-left, back top-right).
    Restore,
    /// Two 45° diagonals forming an ×.
    Close,
}

/// One polyline of the vector glyph, in glyph-local logical pixels.
pub type GlyphPoint = (f32, f32);
/// A glyph polyline.
pub type GlyphRun = &'static [GlyphPoint];

/// Pure geometry of one caption glyph: 10×10 box, 1px strokes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptionGlyphGeometry {
    /// Square icon box side in pixels.
    pub size: f32,
    /// Stroke width in pixels.
    pub stroke: f32,
    /// Polylines painted with the current icon color.
    pub runs: &'static [GlyphRun],
}

const MINIMIZE_RUNS: &[GlyphRun] = &[&[(0.0, 5.5), (10.0, 5.5)]];

const MAXIMIZE_RUNS: &[GlyphRun] = &[&[(0.5, 0.5), (9.5, 0.5), (9.5, 9.5), (0.5, 9.5), (0.5, 0.5)]];

const RESTORE_BACK_RUN: GlyphRun = &[(2.5, 2.5), (2.5, 0.5), (9.5, 0.5), (9.5, 7.5), (7.5, 7.5)];
const RESTORE_FRONT_RUN: GlyphRun = &[(0.5, 2.5), (7.5, 2.5), (7.5, 9.5), (0.5, 9.5), (0.5, 2.5)];
const RESTORE_RUNS: &[GlyphRun] = &[RESTORE_BACK_RUN, RESTORE_FRONT_RUN];

const CLOSE_RUN_ASC: GlyphRun = &[(0.75, 0.75), (9.25, 9.25)];
const CLOSE_RUN_DESC: GlyphRun = &[(9.25, 0.75), (0.75, 9.25)];
const CLOSE_RUNS: &[GlyphRun] = &[CLOSE_RUN_ASC, CLOSE_RUN_DESC];

/// Picks the glyph for `button`, switching maximize to restore when the
/// window is maximized. Minimize and close are unaffected.
pub const fn caption_glyph(button: CaptionButton, maximized: bool) -> CaptionGlyph {
    match button {
        CaptionButton::Minimize => CaptionGlyph::Minimize,
        CaptionButton::Maximize => {
            if maximized {
                CaptionGlyph::Restore
            } else {
                CaptionGlyph::Maximize
            }
        }
        CaptionButton::Close => CaptionGlyph::Close,
    }
}

/// Pure glyph geometry for rendering and tests.
pub const fn glyph_geometry(glyph: CaptionGlyph) -> CaptionGlyphGeometry {
    let runs = match glyph {
        CaptionGlyph::Minimize => MINIMIZE_RUNS,
        CaptionGlyph::Maximize => MAXIMIZE_RUNS,
        CaptionGlyph::Restore => RESTORE_RUNS,
        CaptionGlyph::Close => CLOSE_RUNS,
    };
    CaptionGlyphGeometry {
        size: CAPTION_ICON_SIZE,
        stroke: CAPTION_ICON_STROKE,
        runs,
    }
}

fn hsla(color: Color) -> Hsla {
    let [r, g, b, a] = color.to_rgba_f32();
    Rgba { r, g, b, a }.into()
}

fn ui_font(theme: &ThemeTokens, weight: u16) -> gpui::Font {
    let typo = &theme.typography;
    let mut font = font(typo.ui_font);
    font.weight = FontWeight(f32::from(weight));
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![
        typo.ui_fallback_font.to_owned(),
    ]));
    font
}

fn paint_caption_glyph(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    geometry: CaptionGlyphGeometry,
    color: Hsla,
) {
    let icon = px(geometry.size);
    let origin_x = bounds.origin.x + (bounds.size.width - icon) * 0.5;
    let origin_y = bounds.origin.y + (bounds.size.height - icon) * 0.5;
    let mut builder = PathBuilder::stroke(px(geometry.stroke));
    for run in geometry.runs {
        if let Some((&(x, y), rest)) = run.split_first() {
            builder.move_to(point(origin_x + px(x), origin_y + px(y)));
            for &(x, y) in rest {
                builder.line_to(point(origin_x + px(x), origin_y + px(y)));
            }
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Whether a caption control renders in its hover state.
///
/// The pointer must be over the platform window (`window.is_window_hovered()`,
/// cleared by Windows `WM_NCMOUSELEAVE`, window deactivation and pointer exit)
/// **and** over this button's own GPUI hitbox (which respects occlusion by
/// dropdown backdrops and overlays). A raw `bounds.contains(mouse_position)`
/// check drifts from the hitbox whenever the pointer leaves the window or an
/// overlay covers the button.
pub const fn caption_control_hovered(window_hovered: bool, hitbox_hovered: bool) -> bool {
    window_hovered && hitbox_hovered
}

/// Resolved paint colors for one caption control in a single frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptionPaintColors {
    /// Hover background fill; `None` in the idle state.
    pub background: Option<Color>,
    /// Vector glyph stroke color.
    pub glyph: Color,
}

/// Background and glyph colors for one caption button, resolved from the same
/// hover state so the close button's red background and white glyph always
/// appear and disappear together (never a stale white glyph on an idle bar).
pub fn caption_paint_colors(
    theme: &ThemeTokens,
    is_close: bool,
    hovered: bool,
) -> CaptionPaintColors {
    if hovered {
        CaptionPaintColors {
            background: Some(if is_close {
                theme.danger
            } else {
                theme.bg_hover
            }),
            glyph: if is_close {
                theme.text_on_accent
            } else {
                theme.text_primary
            },
        }
    } else {
        CaptionPaintColors {
            background: None,
            glyph: theme.text_secondary,
        }
    }
}

/// Full-button canvas that paints the hover background and the vector glyph
/// from one shared hover state ([`caption_control_hovered`]) and repaints when
/// the pointer enters/leaves the button or the window.
fn caption_surface(
    button: CaptionButton,
    glyph: CaptionGlyph,
    theme: &ThemeTokens,
) -> impl IntoElement {
    let geometry = glyph_geometry(glyph);
    let is_close = button == CaptionButton::Close;
    let theme = theme.clone();
    canvas(
        |bounds, window, _cx| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox: Hitbox, window, _cx| {
            let hovered =
                caption_control_hovered(window.is_window_hovered(), hitbox.is_hovered(window));
            let colors = caption_paint_colors(&theme, is_close, hovered);
            if let Some(background) = colors.background {
                window.paint_quad(fill(bounds, hsla(background)));
            }
            paint_caption_glyph(window, bounds, geometry, hsla(colors.glyph));

            let current_view = window.current_view();
            let state = Rc::new(Cell::new(hovered));
            window.on_mouse_event({
                let hitbox = hitbox.clone();
                let state = state.clone();
                move |_: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let next = caption_control_hovered(
                            window.is_window_hovered(),
                            hitbox.is_hovered(window),
                        );
                        if state.replace(next) != next {
                            cx.notify(current_view);
                        }
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble && state.replace(false) {
                    cx.notify(current_view);
                }
            });
        },
    )
    .size_full()
}

/// Renders the minimal titlebar: optional menu bar slot + file name + dirty
/// dot + optional `Source Code ×` chip, plus vector window controls where
/// applicable.
pub fn render_titlebar<F, M, D>(
    theme: &ThemeTokens,
    model: TitlebarModel<'_>,
    platform: TitlebarPlatform,
    menu_bar: Option<M>,
    on_exit_source_mode: F,
    on_drag_start: D,
    chip_focus: &FocusHandle,
) -> impl IntoElement + use<F, M, D>
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    M: IntoElement,
    D: Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
{
    let layout = layout_for(platform);
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    // Leftmost brand mark on Windows/Linux: embedded 16×16 PNG rendered
    // before the 「文件」 menu bar (macOS reserves that edge for traffic lights).
    let brand_icon = layout.show_brand_icon.then(|| {
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .pl(px(spacing.sm))
            .child(app_icon::render_brand_icon(px(TITLEBAR_ICON_SIZE)))
    });
    let menu_bar = layout
        .show_menu_bar
        .then_some(menu_bar)
        .flatten()
        .map(|bar| bar.into_any_element());

    let drag_bg = hsla(theme.titlebar_bg);
    let title_color = hsla(theme.text_primary);
    let chip_bg = hsla(theme.mode_chip_bg);
    let chip_text = hsla(theme.mode_chip_text);
    let chip_hover_bg = hsla(theme.bg_hover);
    let border = hsla(theme.border);
    let border_strong = hsla(theme.border_strong);
    let focus_ring = hsla(theme.focus_ring);
    let titlebar_border = hsla(theme.titlebar_border);
    let dirty_color = hsla(theme.dirty_indicator);

    let dot_size = spacing.xs + spacing.xxs;
    let dirty_dot = div()
        .flex_shrink_0()
        .size(px(dot_size))
        .rounded(px(dot_size / 2.0))
        .bg(dirty_color);

    let file_name = div()
        .min_w(px(0.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(model.file_name.to_owned());

    let mode_chip = mode_chip_label(model.source_mode).map(|label| {
        div()
            .id("titlebar-mode-chip")
            .occlude()
            .track_focus(chip_focus)
            .focus(move |style| {
                style
                    .border(px(theme.focus_ring_width))
                    .border_color(focus_ring)
            })
            .flex()
            .flex_shrink_0()
            .items_center()
            .px(px(spacing.sm))
            .py(px(spacing.xxs))
            .rounded(px(theme.radius_control))
            .border(px(theme.border_width))
            .border_color(border)
            .bg(chip_bg)
            .text_color(chip_text)
            .text_size(px(typo.font_size_caption))
            .font(ui_font(theme, typo.font_weight_medium))
            .cursor_pointer()
            .hover(move |style| style.bg(chip_hover_bg).border_color(border_strong))
            .on_click(move |event, window, cx| on_exit_source_mode(event, window, cx))
            .child(label)
    });

    let title_group = div()
        .flex()
        .items_center()
        .gap(px(spacing.sm))
        .min_w(px(0.0))
        .child(
            div()
                .flex()
                .items_center()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_size(px(typo.font_size_ui))
                .font(ui_font(theme, typo.font_weight_medium))
                .text_color(title_color)
                .child(file_name),
        )
        .when(model.dirty, |row| row.child(dirty_dot))
        .when_some(mode_chip, |row, chip| row.child(chip));

    let is_windows = platform == TitlebarPlatform::Windows;
    let on_drag_start = Rc::new(on_drag_start);
    let drag_layer = div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_full()
        .bg(drag_bg)
        // Blank-titlebar presses dismiss an open dropdown (left starts the
        // window move / native caption drag, right & middle just close). The
        // listener never stops propagation so the Windows `WM_NCLBUTTONDOWN`
        // caption drag/maximize keeps working.
        .on_any_mouse_down({
            let on_drag_start = on_drag_start.clone();
            move |event: &MouseDownEvent, window, cx| {
                if !is_windows && event.button == MouseButton::Left {
                    return;
                }
                on_drag_start(event, window, cx);
            }
        })
        .when(!is_windows, |layer| {
            let on_drag_start = on_drag_start.clone();
            layer.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_drag_start(event, window, cx);
                window.start_window_move();
            })
        })
        .when(is_windows, |layer| {
            layer.window_control_area(WindowControlArea::Drag)
        });

    let controls = div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .w(px(WINDOW_CONTROLS_WIDTH))
        .h_full()
        .child(window_control(
            theme,
            "window-control-minimize",
            CaptionButton::Minimize,
            model.maximized,
            WindowControlArea::Min,
        ))
        .child(window_control(
            theme,
            "window-control-maximize",
            CaptionButton::Maximize,
            model.maximized,
            WindowControlArea::Max,
        ))
        .child(window_control(
            theme,
            "window-control-close",
            CaptionButton::Close,
            model.maximized,
            WindowControlArea::Close,
        ));

    let content = div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        // Painted first: sits behind the menu bar, title group and controls
        // so their hitboxes win, while blank titlebar lets drags fall here.
        .child(drag_layer)
        .when(layout.centered_title, |row| {
            row.child(div().w(px(layout.left_inset)).flex_shrink_0())
        })
        .when_some(brand_icon, |row, brand_icon| row.child(brand_icon))
        .when_some(menu_bar, |row, menu_bar| row.child(menu_bar))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .when(layout.centered_title, |row| row.justify_center())
                .when(!layout.centered_title, |row| row.pl(px(spacing.md)))
                .child(title_group),
        )
        .when(layout.centered_title, |row| {
            row.child(div().w(px(layout.right_inset)).flex_shrink_0())
        })
        .when(layout.show_window_controls, |row| row.child(controls));

    // `drag_layer` is absolutely positioned inside `content`; render it first
    // in painting order so foreground controls and chips win hit testing.
    div()
        .relative()
        .w_full()
        .h(px(spacing.titlebar_height))
        .bg(drag_bg)
        .border_b(px(theme.border_width))
        .border_color(titlebar_border)
        .child(content)
}

/// Standard Windows caption button. The native [`WindowControlArea`] drives
/// minimize / maximize-restore / close through `WM_NCHITTEST` +
/// `WM_NCLBUTTONUP`; there is deliberately no GPUI click handler here so the
/// native transition runs exactly once. The hover background and 10×10 vector
/// glyph are painted by [`caption_surface`] from one shared hover state;
/// `.occlude()` keeps the drag layer beneath this button out of the hit-test
/// list.
fn window_control(
    theme: &ThemeTokens,
    id: &'static str,
    button: CaptionButton,
    maximized: bool,
    area: WindowControlArea,
) -> Stateful<Div> {
    let glyph = caption_glyph(button, maximized);

    div()
        .id(id)
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .w(px(WINDOW_CONTROL_WIDTH))
        .h_full()
        .window_control_area(area)
        .cursor_pointer()
        .child(caption_surface(button, glyph, theme))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_layout_reserves_traffic_lights_and_centers_title() {
        let layout = layout_for(TitlebarPlatform::MacOs);
        assert_eq!(layout.left_inset, MACOS_TRAFFIC_LIGHT_INSET);
        assert_eq!(layout.right_inset, MACOS_TRAFFIC_LIGHT_INSET);
        assert!(!layout.show_window_controls);
        assert!(!layout.show_menu_bar);
        assert!(!layout.show_brand_icon);
        assert!(layout.centered_title);
    }

    #[test]
    fn windows_layout_draws_own_controls_menu_bar_and_left_title() {
        let layout = layout_for(TitlebarPlatform::Windows);
        assert_eq!(layout.left_inset, 0.0);
        assert_eq!(layout.right_inset, 0.0);
        assert!(layout.show_window_controls);
        assert!(layout.show_menu_bar);
        assert!(layout.show_brand_icon);
        assert!(!layout.centered_title);
        assert_eq!(WINDOW_CONTROLS_WIDTH, 138.0);
    }

    #[test]
    fn linux_layout_keeps_native_decorations_but_shows_menu_bar() {
        let layout = layout_for(TitlebarPlatform::Linux);
        assert_eq!(layout.left_inset, 0.0);
        assert!(!layout.show_window_controls);
        assert!(layout.show_menu_bar);
        assert!(layout.show_brand_icon);
        assert!(!layout.centered_title);
    }

    #[test]
    fn brand_icon_is_sixteen_pixels_left_of_the_menu_bar() {
        assert_eq!(TITLEBAR_ICON_SIZE, 16.0);
        assert!(
            layout_for(TitlebarPlatform::Windows).show_brand_icon
                && layout_for(TitlebarPlatform::Linux).show_brand_icon,
            "Windows/Linux titlebars carry the brand mark"
        );
        assert!(
            !layout_for(TitlebarPlatform::MacOs).show_brand_icon,
            "macOS keeps native traffic lights on the left edge"
        );

        // Structural canary: the brand icon is rendered with the embedded
        // 16×16 source and inserted before the menu bar child, so it is the
        // leftmost element of the Windows/Linux titlebar.
        let source = include_str!("titlebar.rs");
        let render_at = source
            .find("app_icon::render_brand_icon(px(TITLEBAR_ICON_SIZE))")
            .expect("titlebar must render the embedded brand icon");
        let brand_child = source
            .find(".when_some(brand_icon, |row, brand_icon| row.child(brand_icon))")
            .expect("brand icon child missing from titlebar row");
        let menu_child = source
            .find(".when_some(menu_bar, |row, menu_bar| row.child(menu_bar))")
            .expect("menu bar child missing from titlebar row");
        assert!(render_at < brand_child);
        assert!(
            brand_child < menu_child,
            "brand icon must be placed before the 「文件」 menu bar"
        );
    }

    #[test]
    fn mode_chip_only_visible_in_source_mode() {
        assert_eq!(mode_chip_label(false), None);
        assert_eq!(mode_chip_label(true), Some("Source Code ×"));
    }

    #[test]
    fn titlebar_hides_in_zen_mode() {
        assert!(titlebar_visible(false));
        assert!(!titlebar_visible(true));
    }

    #[test]
    fn titlebar_model_clones_and_carries_dirty_state() {
        let model = TitlebarModel {
            file_name: "todo.md",
            dirty: true,
            source_mode: true,
            maximized: false,
        };
        assert_eq!(model, model.clone());
        assert_eq!(model.file_name, "todo.md");
        assert!(model.dirty);
        assert!(!model.maximized);
        assert_eq!(mode_chip_label(model.source_mode), Some(MODE_CHIP_LABEL));
    }

    fn all_glyph_geometries() -> Vec<CaptionGlyphGeometry> {
        [
            CaptionGlyph::Minimize,
            CaptionGlyph::Maximize,
            CaptionGlyph::Restore,
            CaptionGlyph::Close,
        ]
        .into_iter()
        .map(glyph_geometry)
        .collect()
    }

    #[test]
    fn caption_glyphs_are_ten_by_ten_with_one_pixel_strokes() {
        for geometry in all_glyph_geometries() {
            assert_eq!(geometry.size, 10.0);
            assert_eq!(geometry.stroke, 1.0);
            assert!(!geometry.runs.is_empty());
            for run in geometry.runs {
                assert!(run.len() >= 2, "each run needs at least one segment");
                for &(x, y) in *run {
                    assert!((0.0..=10.0).contains(&x), "x out of box: {x}");
                    assert!((0.0..=10.0).contains(&y), "y out of box: {y}");
                }
            }
        }
    }

    #[test]
    fn maximize_switches_between_single_frame_and_restore_double_frame() {
        assert_eq!(
            caption_glyph(CaptionButton::Maximize, false),
            CaptionGlyph::Maximize
        );
        assert_eq!(
            caption_glyph(CaptionButton::Maximize, true),
            CaptionGlyph::Restore
        );
        assert_eq!(
            caption_glyph(CaptionButton::Minimize, false),
            CaptionGlyph::Minimize
        );
        assert_eq!(
            caption_glyph(CaptionButton::Minimize, true),
            CaptionGlyph::Minimize
        );
        assert_eq!(
            caption_glyph(CaptionButton::Close, false),
            CaptionGlyph::Close
        );
        assert_eq!(
            caption_glyph(CaptionButton::Close, true),
            CaptionGlyph::Close
        );

        let maximize = glyph_geometry(CaptionGlyph::Maximize);
        assert_eq!(maximize.runs.len(), 1);
        let frame = maximize.runs[0];
        assert_eq!(frame.first(), frame.last(), "maximize frame must be closed");
        assert_eq!(frame.len(), 5);

        let restore = glyph_geometry(CaptionGlyph::Restore);
        assert_eq!(restore.runs.len(), 2, "restore draws front + back frames");
        let back = restore.runs[0];
        let front = restore.runs[1];
        assert_eq!(front.first(), front.last(), "front frame must be closed");
        assert_eq!(front.len(), 5);
        assert_eq!(back.len(), 5, "back frame is an open polyline");
        assert_ne!(back.first(), back.last());
        assert_ne!(restore, maximize);
    }

    #[test]
    fn restore_front_and_back_frames_are_offset_and_within_box() {
        let restore = glyph_geometry(CaptionGlyph::Restore);
        let back = restore.runs[0];
        let front = restore.runs[1];
        let front_min_x = front.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let front_max_x = front.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        let front_min_y = front.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let front_max_y = front.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        assert_eq!((front_min_x, front_max_x), (0.5, 7.5));
        assert_eq!((front_min_y, front_max_y), (2.5, 9.5));

        let back_min_x = back.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let back_max_x = back.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        let back_min_y = back.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let back_max_y = back.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        assert_eq!((back_min_x, back_max_x), (2.5, 9.5));
        assert_eq!((back_min_y, back_max_y), (0.5, 7.5));
        assert!(back_max_x > front_max_x && back_min_y < front_min_y);
    }

    #[test]
    fn minimize_is_single_horizontal_stroke_and_close_is_two_45_degree_diagonals() {
        let minimize = glyph_geometry(CaptionGlyph::Minimize);
        assert_eq!(minimize.runs.len(), 1);
        let line = minimize.runs[0];
        assert_eq!(line.len(), 2);
        assert_eq!(line[0].1, line[1].1, "minimize line must be horizontal");
        assert_eq!((line[1].0 - line[0].0).abs(), CAPTION_ICON_SIZE);

        let close = glyph_geometry(CaptionGlyph::Close);
        assert_eq!(close.runs.len(), 2);
        for run in close.runs {
            assert_eq!(run.len(), 2);
            let dx = (run[1].0 - run[0].0).abs();
            let dy = (run[1].1 - run[0].1).abs();
            assert!((dx - dy).abs() < f32::EPSILON, "close stroke must be 45°");
            assert!(dx > 0.0);
        }
        let first = close.runs[0];
        let second = close.runs[1];
        assert!(first[0].0 < first[1].0 && first[0].1 < first[1].1);
        assert!(second[0].0 > second[1].0 && second[0].1 < second[1].1);
    }

    #[test]
    fn old_unicode_window_glyph_literals_are_gone() {
        let source = include_str!("titlebar.rs");
        for forbidden in [
            '\u{25a1}', // WHITE SQUARE (old maximize glyph)
            '\u{2500}', // BOX DRAWINGS LIGHT HORIZONTAL (old minimize glyph)
            '\u{2715}', // MULTIPLICATION X (old close glyph)
        ] {
            assert!(
                !source.contains(forbidden),
                "titlebar must not contain literal font glyph {forbidden:?}"
            );
        }
    }

    #[test]
    fn caption_hover_requires_window_hover_and_hitbox_hover() {
        // Idle pointer: neither the window nor the hitbox is hovered.
        assert!(!caption_control_hovered(false, false));
        // Pointer left the window / window deactivated (`WM_NCMOUSELEAVE`
        // clears `is_window_hovered` while the stale hitbox still matches).
        assert!(!caption_control_hovered(false, true));
        // An overlay/backdrop occludes the button: hitbox not hovered.
        assert!(!caption_control_hovered(true, false));
        // Only an unoccluded hitbox inside a hovered window paints hover.
        assert!(caption_control_hovered(true, true));
    }

    #[test]
    fn close_hover_paints_red_background_with_white_glyph_in_sync() {
        use typort_theme::ThemeMode;

        let theme = ThemeTokens::for_mode(ThemeMode::Light);
        let hovered = caption_paint_colors(&theme, true, true);
        assert_eq!(hovered.background, Some(theme.danger));
        assert_eq!(hovered.glyph, theme.text_on_accent);
        assert_ne!(hovered.glyph, theme.text_secondary);

        // Mouse leaves window / occluded / idle: both background and glyph
        // fall back together, never white-on-white or red-with-dark-glyph.
        let idle = caption_paint_colors(&theme, true, false);
        assert_eq!(idle.background, None);
        assert_eq!(idle.glyph, theme.text_secondary);

        let control_hovered = caption_paint_colors(&theme, false, true);
        assert_eq!(control_hovered.background, Some(theme.bg_hover));
        assert_eq!(control_hovered.glyph, theme.text_primary);
        let control_idle = caption_paint_colors(&theme, false, false);
        assert_eq!(control_idle.background, None);
        assert_eq!(control_idle.glyph, theme.text_secondary);
    }

    #[test]
    fn caption_glyph_never_reads_raw_mouse_position() {
        let source = include_str!("titlebar.rs");
        // Split so this assertion itself does not contain the forbidden text.
        let forbidden = ["bounds.contains(&window.", "mouse_position())"].concat();
        assert!(
            !source.contains(&forbidden),
            "caption hover must follow hitbox + is_window_hovered(), not raw bounds"
        );
        assert!(source.contains("caption_control_hovered("));
        assert!(source.contains("window.is_window_hovered()"));
        assert!(source.contains("hitbox.is_hovered(window)"));
    }

    #[test]
    fn blank_titlebar_press_dismisses_on_every_platform() {
        let source = include_str!("titlebar.rs");
        assert!(
            source.contains("on_any_mouse_down"),
            "blank titlebar drag area must dismiss open dropdowns on any button"
        );
        for platform in [
            TitlebarPlatform::MacOs,
            TitlebarPlatform::Windows,
            TitlebarPlatform::Linux,
        ] {
            let layout = layout_for(platform);
            // Windows keeps the native caption drag area; Mac/Linux keep the
            // GPUI start_window_move drag listener.
            if layout.show_window_controls {
                assert!(source.contains("WindowControlArea::Drag"));
            }
            assert!(layout.show_menu_bar || platform == TitlebarPlatform::MacOs);
        }
    }
}
