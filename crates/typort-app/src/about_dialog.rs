//! "帮助 → 关于 Typort" modal dialog.
//!
//! A concise centered card that surfaces the running version, the GitHub
//! repository, a one-click "打开日志目录" entry (`OpenLogDir`) and a
//! "检查更新" button (`CheckForUpdates`). The header leads with the embedded
//! 48×48 brand mark ([`crate::app_icon::render_brand_icon`]); every surface
//! uses the global 1px [`ThemeTokens::border_width`] border,
//! [`ThemeTokens::radius_panel`] radius and shared focus-ring tokens — no
//! component-specific border/radius values.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Div, Entity, FocusHandle, FontFallbacks, FontWeight, Hsla,
    IntoElement, MouseButton, MouseDownEvent, Rgba, SharedString, Stateful, Window, div, font, px,
};
use typort_theme::{Color, ThemeTokens};

use crate::app_icon::{self, ABOUT_DIALOG_ICON_SIZE};
use crate::crash_log::log_path;
use crate::workspace::{OVERLAY_CONTEXT, WorkspaceView};

/// Dialog heading.
pub const ABOUT_DIALOG_TITLE: &str = "关于 Typort";
/// Dialog subtitle (product tagline).
pub const ABOUT_TAGLINE: &str = "极简 Markdown 编辑器";
/// Dialog fixed width in logical pixels.
pub const ABOUT_DIALOG_WIDTH: f32 = 420.0;
/// Public repository URL shown in the dialog.
pub const GITHUB_REPO_URL: &str = "https://github.com/j9kkk/typort";
/// Label for the version row.
pub const LABEL_VERSION: &str = "版本";
/// Label for the repository row.
pub const LABEL_REPO: &str = "GitHub 仓库";
/// Label for the crash-log row.
pub const LABEL_LOG: &str = "崩溃日志";
/// Open-repository button label.
pub const OPEN_REPO_LABEL: &str = "打开仓库";
/// Open-log-folder button label.
pub const OPEN_LOG_DIR_LABEL: &str = "打开日志目录";
/// Check-for-updates button label.
pub const CHECK_UPDATES_LABEL: &str = "检查更新";
/// Close button label.
pub const CLOSE_LABEL: &str = "关闭";

/// Static facts rendered inside the about dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutInfo {
    /// Running version prefixed with `v` (e.g. `v0.1.0`).
    pub version: String,
    /// GitHub repository URL.
    pub repo_url: String,
    /// Platform crash-log file path (its parent directory is opened by
    /// "打开日志目录").
    pub log_path: String,
}

impl AboutInfo {
    /// Collects the running binary's version, repository and log path.
    pub fn current() -> Self {
        Self {
            version: format!("v{}", env!("CARGO_PKG_VERSION")),
            repo_url: GITHUB_REPO_URL.to_owned(),
            log_path: log_path().display().to_string(),
        }
    }
}

/// Focus handles for the modal's interactive controls.
#[derive(Debug, Clone)]
pub struct AboutDialogFocusHandles {
    /// "打开仓库" button.
    pub open_repo: FocusHandle,
    /// "打开日志目录" button.
    pub open_log_dir: FocusHandle,
    /// "检查更新" button.
    pub check_updates: FocusHandle,
    /// Close button.
    pub close: FocusHandle,
}

impl AboutDialogFocusHandles {
    /// Allocates all four focus handles for the workspace view.
    pub fn new(cx: &mut App) -> Self {
        Self {
            open_repo: cx.focus_handle(),
            open_log_dir: cx.focus_handle(),
            check_updates: cx.focus_handle(),
            close: cx.focus_handle(),
        }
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

fn view_handler<E, F>(
    view: &Entity<WorkspaceView>,
    callback: F,
) -> impl Fn(&E, &mut Window, &mut App) + 'static
where
    E: 'static,
    F: Fn(&mut WorkspaceView, &E, &mut Window, &mut Context<WorkspaceView>) + 'static,
{
    let view = view.clone();
    move |event, window, cx| {
        view.update(cx, |this, cx| callback(this, event, window, cx));
    }
}

fn dialog_button(
    theme: &ThemeTokens,
    id: &'static str,
    label: SharedString,
    focus: &FocusHandle,
    highlighted: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let idle_bg = hsla(if highlighted {
        theme.accent_subtle
    } else {
        theme.bg_secondary
    });
    let hover_bg = hsla(theme.bg_hover);
    let active_bg = hsla(theme.bg_active);
    let idle_text = hsla(if highlighted {
        theme.accent
    } else {
        theme.text_primary
    });
    let border = hsla(if highlighted {
        theme.accent
    } else {
        theme.border
    });

    div()
        .id(id)
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(spacing.xl))
        .px(px(spacing.sm))
        .border(px(theme.border_width))
        .border_color(border)
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_medium))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hsla(theme.text_primary)))
        .active(move |style| style.bg(active_bg))
        .on_click(on_click)
        .child(label)
}

/// Renders the modal "关于 Typort" dialog (backdrop + centered card).
pub fn render_about_dialog(
    theme: &ThemeTokens,
    info: &AboutInfo,
    focus: &AboutDialogFocusHandles,
    view: &Entity<WorkspaceView>,
) -> impl IntoElement + use<> {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let muted = hsla(theme.text_secondary);
    let primary = hsla(theme.text_primary);

    let identity = div()
        .flex()
        .items_center()
        .gap(px(spacing.sm))
        .min_w(px(0.0))
        .child(app_icon::render_brand_icon(px(ABOUT_DIALOG_ICON_SIZE)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(spacing.xxs))
                .min_w(px(0.0))
                .child(
                    div()
                        .text_size(px(typo.font_size_body))
                        .font(ui_font(theme, typo.font_weight_semibold))
                        .text_color(primary)
                        .child(ABOUT_DIALOG_TITLE),
                )
                .child(
                    div()
                        .text_size(px(typo.font_size_caption))
                        .text_color(muted)
                        .child(format!("{ABOUT_TAGLINE} · {}", info.version)),
                ),
        );

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(spacing.md))
        .child(identity)
        .child(dialog_button(
            theme,
            "about-close",
            SharedString::from(CLOSE_LABEL),
            &focus.close,
            false,
            view_handler(view, |this, _: &ClickEvent, window, cx| {
                this.on_about_close_clicked(window, cx);
            }),
        ));

    let version_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(spacing.md))
        .child(
            div()
                .text_size(px(typo.font_size_caption))
                .text_color(muted)
                .child(LABEL_VERSION),
        )
        .child(
            div()
                .text_size(px(typo.font_size_ui))
                .font(ui_font(theme, typo.font_weight_medium))
                .text_color(primary)
                .child(info.version.clone()),
        );

    let repo_row = div()
        .flex()
        .flex_col()
        .gap(px(spacing.xs))
        .child(
            div()
                .text_size(px(typo.font_size_caption))
                .text_color(muted)
                .child(LABEL_REPO),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(spacing.sm))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(typo.font_size_caption))
                        .text_color(primary)
                        .child(info.repo_url.clone()),
                )
                .child(dialog_button(
                    theme,
                    "about-open-repo",
                    SharedString::from(OPEN_REPO_LABEL),
                    &focus.open_repo,
                    false,
                    view_handler(view, |this, _: &ClickEvent, window, cx| {
                        this.on_about_open_repo_clicked(window, cx);
                    }),
                )),
        );

    let log_row = div()
        .flex()
        .flex_col()
        .gap(px(spacing.xs))
        .child(
            div()
                .text_size(px(typo.font_size_caption))
                .text_color(muted)
                .child(LABEL_LOG),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(spacing.sm))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(typo.font_size_caption))
                        .text_color(muted)
                        .child(info.log_path.clone()),
                )
                .child(dialog_button(
                    theme,
                    "about-open-log-dir",
                    SharedString::from(OPEN_LOG_DIR_LABEL),
                    &focus.open_log_dir,
                    false,
                    view_handler(view, |this, _: &ClickEvent, window, cx| {
                        this.on_about_open_log_dir_clicked(window, cx);
                    }),
                )),
        );

    let footer = div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(spacing.sm))
        .child(dialog_button(
            theme,
            "about-check-updates",
            SharedString::from(CHECK_UPDATES_LABEL),
            &focus.check_updates,
            true,
            view_handler(view, |this, _: &ClickEvent, window, cx| {
                this.on_about_check_updates_clicked(window, cx);
            }),
        ));

    let panel = div()
        .id("about-dialog-panel")
        .occlude()
        .relative()
        .w(px(ABOUT_DIALOG_WIDTH))
        .flex()
        .flex_col()
        .gap(px(spacing.md))
        .p(px(spacing.lg))
        .rounded(px(theme.radius_panel))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .bg(hsla(theme.bg_elevated))
        .text_color(primary)
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, typo.font_weight_regular))
        .on_any_mouse_down(|_event, window, _cx| {
            window.prevent_default();
        })
        .child(header)
        .child(version_row)
        .child(repo_row)
        .child(log_row)
        .child(footer);

    div()
        .id("typort-about")
        .key_context(OVERLAY_CONTEXT)
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .left_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("about-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .left_0()
                .bg(hsla(theme.overlay))
                .on_any_mouse_down(view_handler(
                    view,
                    |this, _: &MouseDownEvent, window, cx| {
                        this.on_about_backdrop_clicked(window, cx);
                    },
                )),
        )
        .child(div().relative().mx(px(spacing.lg)).child(panel))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_info_exposes_version_repo_and_log_path() {
        let info = AboutInfo::current();
        assert_eq!(info.version, format!("v{}", env!("CARGO_PKG_VERSION")));
        assert!(info.version.starts_with('v'));
        assert_eq!(info.repo_url, GITHUB_REPO_URL);
        assert!(info.repo_url.contains("github.com"));
        assert!(info.log_path.ends_with("crash.log"));
    }

    #[test]
    fn about_labels_match_chinese_contract() {
        assert_eq!(ABOUT_DIALOG_TITLE, "关于 Typort");
        assert_eq!(LABEL_VERSION, "版本");
        assert_eq!(LABEL_REPO, "GitHub 仓库");
        assert_eq!(LABEL_LOG, "崩溃日志");
        assert_eq!(OPEN_LOG_DIR_LABEL, "打开日志目录");
        assert_eq!(CHECK_UPDATES_LABEL, "检查更新");
        assert_eq!(CLOSE_LABEL, "关闭");
    }

    #[test]
    fn about_header_leads_with_embedded_48px_brand_icon() {
        use gpui::px;

        assert_eq!(ABOUT_DIALOG_ICON_SIZE, 48.0);
        // 48px resolves to the embedded 256×256 PNG, never a runtime file.
        let image = app_icon::brand_icon_image(px(ABOUT_DIALOG_ICON_SIZE));
        assert_eq!(image.format, gpui::ImageFormat::Png);
        assert_eq!(image.bytes, app_icon::BRAND_ICON_LARGE_PNG);

        // Structural canary: the icon sits inside the header identity group
        // (left of the title/tagline column, before the 关闭 button).
        let source = include_str!("about_dialog.rs");
        let identity = source.find("let identity = div()").expect("identity row");
        let icon = source
            .find("app_icon::render_brand_icon(px(ABOUT_DIALOG_ICON_SIZE))")
            .expect("about dialog must render the embedded brand icon");
        let header = source.find("let header = div()").expect("header row");
        let close = source
            .find("\"about-close\"")
            .expect("close button missing from header");
        assert!(identity < icon && icon < header && header < close);
    }
}
