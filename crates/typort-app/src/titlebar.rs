//! Minimal custom titlebar shared by macOS and Windows.
//!
//! macOS keeps the native traffic lights inside a transparent full-size
//! titlebar: a symmetric `76px` left/right inset reserves space for them and
//! keeps the filename truly centered. Windows renders its own caption area:
//! left-aligned filename + dirty dot, right-aligned standard
//! minimize/maximize/close controls backed by [`WindowControlArea`] hit tests
//! (`HTCAPTION`/`HTMINBUTTON`/`HTMAXBUTTON`/`HTCLOSE`). The native hit areas
//! are the single source of truth on Windows: caption buttons carry no GPUI
//! `on_click` handler, so `WM_NCLBUTTONUP` cannot both run a click callback
//! and the native `SW_MINIMIZE`/`SW_MAXIMIZE`/`WM_CLOSE` transition.
//! Interactive titlebar elements (mode chip, caption buttons) call
//! [`InteractiveElement::occlude`] so the full-width drag layer painted
//! underneath never enters the hit-test list at their coordinates — on macOS
//! this keeps clicks from falling through to `start_window_move`, and on
//! Windows it keeps `WM_NCHITTEST` from classifying them as `HTCAPTION`.
//! Linux uses native server-side decorations, so only the document title
//! group is drawn.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Div, FocusHandle, FontFallbacks, FontWeight, Hsla, IntoElement, MouseButton,
    Rgba, Stateful, Window, WindowControlArea, div, font, px,
};
use typort_theme::{Color, ThemeTokens};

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

/// Host window chrome convention this build targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlebarPlatform {
    /// Native traffic lights, centered filename.
    MacOs,
    /// Owner-drawn caption buttons, left-aligned filename.
    Windows,
    /// Native server-side decorations (Linux CI/dev).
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
            centered_title: true,
        },
        TitlebarPlatform::Windows => TitlebarLayout {
            platform,
            left_inset: 0.0,
            right_inset: 0.0,
            show_window_controls: true,
            centered_title: false,
        },
        TitlebarPlatform::Linux => TitlebarLayout {
            platform,
            left_inset: 0.0,
            right_inset: 0.0,
            show_window_controls: false,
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

/// Renders the minimal titlebar: file name + dirty dot + optional
/// `Source Code ×` chip, plus platform window controls where applicable.
pub fn render_titlebar<F>(
    theme: &ThemeTokens,
    model: TitlebarModel<'_>,
    platform: TitlebarPlatform,
    on_exit_source_mode: F,
    chip_focus: &FocusHandle,
) -> impl IntoElement + use<F>
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let layout = layout_for(platform);
    let spacing = &theme.spacing;
    let typo = &theme.typography;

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

    let drag_layer = div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_full()
        .bg(drag_bg)
        .when(platform == TitlebarPlatform::MacOs, |layer| {
            layer.on_mouse_down(MouseButton::Left, |_event, window, _cx| {
                window.start_window_move();
            })
        })
        .when(platform == TitlebarPlatform::Windows, |layer| {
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
            "─",
            WindowControlArea::Min,
        ))
        .child(window_control(
            theme,
            "window-control-maximize",
            "□",
            WindowControlArea::Max,
        ))
        .child(window_control(
            theme,
            "window-control-close",
            "✕",
            WindowControlArea::Close,
        ));

    let content = div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        // Painted first: sits behind the title group and controls so their
        // hitboxes win, while non-interactive title text lets drags fall here.
        .child(drag_layer)
        .when(layout.centered_title, |row| {
            row.child(div().w(px(layout.left_inset)).flex_shrink_0())
        })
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
/// native transition runs exactly once. `.occlude()` keeps the drag layer
/// beneath this button out of the hit-test list.
fn window_control(
    theme: &ThemeTokens,
    id: &'static str,
    glyph: &'static str,
    area: WindowControlArea,
) -> Stateful<Div> {
    let hover_bg = hsla(theme.bg_hover);
    let idle_text = hsla(theme.text_secondary);
    let hover_text = hsla(theme.text_primary);
    let font = ui_font(theme, theme.typography.font_weight_medium);
    let font_size = px(theme.typography.font_size_ui);

    div()
        .id(id)
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .w(px(WINDOW_CONTROL_WIDTH))
        .h_full()
        .window_control_area(area)
        .text_size(font_size)
        .font(font)
        .text_color(idle_text)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .child(glyph)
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
        assert!(layout.centered_title);
    }

    #[test]
    fn windows_layout_draws_own_controls_and_left_title() {
        let layout = layout_for(TitlebarPlatform::Windows);
        assert_eq!(layout.left_inset, 0.0);
        assert_eq!(layout.right_inset, 0.0);
        assert!(layout.show_window_controls);
        assert!(!layout.centered_title);
        assert_eq!(WINDOW_CONTROLS_WIDTH, 138.0);
    }

    #[test]
    fn linux_layout_keeps_native_decorations() {
        let layout = layout_for(TitlebarPlatform::Linux);
        assert_eq!(layout.left_inset, 0.0);
        assert!(!layout.show_window_controls);
        assert!(!layout.centered_title);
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
        };
        assert_eq!(model, model.clone());
        assert_eq!(model.file_name, "todo.md");
        assert!(model.dirty);
        assert_eq!(mode_chip_label(model.source_mode), Some(MODE_CHIP_LABEL));
    }
}
