//! Minimal bottom status bar and the word-count detail popover.
//!
//! Left: sidebar toggle (`☰`), source-mode toggle (`</> 源码模式`) and
//! light/dark theme toggle. Right: a compact writing-mode badge (focus /
//! typewriter, only while active) followed by the live word / selection count
//! that opens a details popover showing words, characters, characters without
//! spaces, lines and reading time.
//! Every color, border, radius, spacing and type size comes from
//! [`typort_theme::ThemeTokens`].

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Div, FocusHandle, FontFallbacks, FontWeight, Hsla, IntoElement, MouseButton,
    Rgba, SharedString, Stateful, Window, div, font, px,
};
use typort_core::{DocumentStats, document_stats};
use typort_theme::{Color, ThemeMode, ThemeTokens};

use crate::updater::UpdatePhase;

/// Label of the sidebar toggle on the left of the status bar.
pub const SIDEBAR_TOGGLE_LABEL: &str = "☰";

/// Label of the source-mode toggle on the left of the status bar.
pub const SOURCE_TOGGLE_LABEL: &str = "</> 源码模式";

/// Compact writing-mode marker labels shown on the right while active.
pub const FOCUS_MODE_BADGE_LABEL: &str = "专注";
pub const TYPEWRITER_MODE_BADGE_LABEL: &str = "打字机";
pub const WRITING_MODES_BADGE_LABEL: &str = "专注 · 打字机";

/// Fixed popover width; the layout budget of the five detail rows.
pub const STATS_POPOVER_WIDTH: f32 = 220.0;

/// Live document + selection statistics mirrored from the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatsSummary {
    /// Whole-document counters.
    pub document: DocumentStats,
    /// Non-empty selection counters, when a range is selected.
    pub selection: Option<DocumentStats>,
}

impl Default for StatsSummary {
    fn default() -> Self {
        Self {
            document: zero_stats(),
            selection: None,
        }
    }
}

fn zero_stats() -> DocumentStats {
    document_stats("")
}

impl StatsSummary {
    /// Computes live stats from the current text and optional selected text.
    pub fn compute(text: &str, selected_text: Option<&str>) -> Self {
        let selection = selected_text
            .filter(|selection| !selection.is_empty())
            .map(document_stats);
        Self {
            document: document_stats(text),
            selection,
        }
    }

    /// Compact label for the status bar: `N 字` or `N 字 · 选区 M 字`.
    pub fn summary_text(&self) -> String {
        match self.selection {
            Some(selection) => format!("{} 字 · 选区 {} 字", self.document.words, selection.words),
            None => format!("{} 字", self.document.words),
        }
    }

    /// Rows shown inside the details popover, in display order.
    pub fn detail_rows(&self) -> Vec<(&'static str, String)> {
        let doc = &self.document;
        vec![
            ("字数", doc.words.to_string()),
            ("字符数", doc.chars.to_string()),
            ("不含空格", doc.chars_no_spaces.to_string()),
            ("行数", doc.lines.to_string()),
            ("预计阅读时长", format!("{} 分钟", doc.reading_minutes)),
        ]
    }
}

/// Compact status-bar marker for the active writing modes, or `None` when
/// both focus mode and typewriter mode are off.
pub const fn writing_mode_badge(focus_mode: bool, typewriter_mode: bool) -> Option<&'static str> {
    match (focus_mode, typewriter_mode) {
        (true, true) => Some(WRITING_MODES_BADGE_LABEL),
        (true, false) => Some(FOCUS_MODE_BADGE_LABEL),
        (false, true) => Some(TYPEWRITER_MODE_BADGE_LABEL),
        (false, false) => None,
    }
}

/// Label for the theme toggle in the current mode.
pub const fn theme_toggle_label(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Light => "☀ 亮色",
        ThemeMode::Dark => "☾ 暗色",
    }
}

/// Visual category of the persistent status-bar version / update control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateControlKind {
    /// Idle: the chip shows the running version (`v0.1.1`).
    Version,
    /// Checking / downloading / installing in progress.
    Busy,
    /// Up-to-date feedback.
    Info,
    /// A newer release is available for one-click install (highlighted).
    Action,
    /// Update check/install failed; clicking retries.
    Error,
}

/// What clicking the persistent version / update chip does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateControlAction {
    /// Trigger `CheckForUpdates` (idle / up-to-date / retry).
    Check,
    /// Start the one-click download + install + restart.
    Install,
    /// Busy; the notice is not clickable.
    None,
}

/// Pure render model of the always-visible version/update chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateControl {
    /// Visible label text.
    pub label: String,
    /// Visual category (drives colors/highlight).
    pub kind: UpdateControlKind,
    /// Click action.
    pub action: UpdateControlAction,
    /// Whether the chip is highlighted as the primary action.
    pub highlighted: bool,
}

/// Builds the always-visible version/update chip model from the updater phase.
/// Idle renders the current version instead of hiding; available updates are
/// highlighted for one-click install; failures stay clickable as retry.
pub fn update_control(phase: &UpdatePhase, current_version: &str) -> UpdateControl {
    match phase {
        UpdatePhase::Idle => UpdateControl {
            label: format!("v{current_version}"),
            kind: UpdateControlKind::Version,
            action: UpdateControlAction::Check,
            highlighted: false,
        },
        UpdatePhase::Checking => UpdateControl {
            label: "检查更新…".to_owned(),
            kind: UpdateControlKind::Busy,
            action: UpdateControlAction::None,
            highlighted: false,
        },
        UpdatePhase::UpToDate(version) => UpdateControl {
            label: format!("已是最新版本 v{version}"),
            kind: UpdateControlKind::Info,
            action: UpdateControlAction::Check,
            highlighted: false,
        },
        UpdatePhase::Available(candidate) => UpdateControl {
            label: format!("发现新版本 v{} · 立即升级", candidate.version),
            kind: UpdateControlKind::Action,
            action: UpdateControlAction::Install,
            highlighted: true,
        },
        UpdatePhase::Downloading(version) => UpdateControl {
            label: format!("正在下载更新 v{version}…"),
            kind: UpdateControlKind::Busy,
            action: UpdateControlAction::None,
            highlighted: false,
        },
        UpdatePhase::Installing(version) => UpdateControl {
            label: format!("正在安装更新 v{version}…"),
            kind: UpdateControlKind::Busy,
            action: UpdateControlAction::None,
            highlighted: false,
        },
        UpdatePhase::Failed(message) => UpdateControl {
            label: format!("更新失败：{message} · 重试"),
            kind: UpdateControlKind::Error,
            action: UpdateControlAction::Check,
            highlighted: false,
        },
    }
}

/// Focus handles for the status-bar controls so the shared focus-ring
/// tokens apply uniformly.
#[derive(Debug, Clone)]
pub struct StatusbarFocusHandles {
    /// `☰` sidebar toggle button.
    pub sidebar_toggle: FocusHandle,
    /// `</> 源码模式` button.
    pub source_toggle: FocusHandle,
    /// Light/dark theme toggle button.
    pub theme_toggle: FocusHandle,
    /// Word-count button opening the details popover.
    pub stats_toggle: FocusHandle,
    /// Always-visible version / update chip (check / install / retry).
    pub update_action: FocusHandle,
}

/// View-model passed from the workspace to the status-bar renderer.
#[derive(Debug, Clone, Copy)]
pub struct StatusbarModel<'a> {
    /// Whether the left sidebar is expanded.
    pub sidebar_visible: bool,
    /// Whether the editor canvas is currently in Source mode.
    pub source_mode: bool,
    /// Current theme mode.
    pub theme_mode: ThemeMode,
    /// Live stats mirrored from the editor.
    pub stats: &'a StatsSummary,
    /// Whether the word-count details popover is open.
    pub stats_open: bool,
    /// Latest non-fatal file error, shown inline in the middle.
    pub error: Option<&'a str>,
    /// Focus mode is active (mirrored from the editor).
    pub focus_mode: bool,
    /// Typewriter mode is active (mirrored from the editor).
    pub typewriter_mode: bool,
    /// Running app version shown on the idle chip (`0.1.1`, rendered `v0.1.1`).
    pub version: &'a str,
    /// Current online-updater phase (never hidden: idle shows the version).
    pub update: &'a UpdatePhase,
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

fn status_button(
    theme: &ThemeTokens,
    id: &'static str,
    label: SharedString,
    focus: &FocusHandle,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let idle_bg = hsla(if active {
        theme.accent_subtle
    } else {
        theme.statusbar_bg
    });
    let hover_bg = hsla(theme.bg_hover);
    let active_bg = hsla(theme.bg_active);
    let idle_text = hsla(if active {
        theme.accent
    } else {
        theme.text_secondary
    });
    let hover_text = hsla(theme.text_primary);
    let border = hsla(if active { theme.accent } else { theme.border });
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let font = ui_font(theme, theme.typography.font_weight_medium);
    let font_size = px(theme.typography.font_size_caption);

    div()
        .id(id)
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        // Keep keyboard focus on the editor canvas: clicking a status-bar
        // button must not steal focus from `EditorView`, otherwise `Mod+/`,
        // undo and the Edit/Format/View menu actions would stop dispatching.
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .h(px(theme.spacing.statusbar_height - theme.spacing.xs))
        .px(px(theme.spacing.sm))
        .border(px(theme.border_width))
        .border_color(border)
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(font_size)
        .font(font)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .active(move |style| style.bg(active_bg))
        .on_click(on_click)
        .child(label)
}

/// Non-interactive update feedback pill (checking / downloading /
/// installing). Uses the shared status-bar height, border and type tokens so
/// it matches the neighbouring buttons without a new variant.
fn update_notice(theme: &ThemeTokens, control: &UpdateControl) -> Stateful<Div> {
    let typo = &theme.typography;
    div()
        .id("status-update-notice")
        .flex()
        .items_center()
        .h(px(theme.spacing.statusbar_height - theme.spacing.xs))
        .max_w(px(280.0))
        .px(px(theme.spacing.sm))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .rounded(px(theme.radius_control))
        .bg(hsla(theme.statusbar_bg))
        .text_color(hsla(theme.text_secondary))
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_medium))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(control.label.clone())
}

/// Interactive version / update chip: idle version, up-to-date re-check,
/// highlighted one-click install, or error retry.
fn update_control_button(
    theme: &ThemeTokens,
    control: &UpdateControl,
    focus: &FocusHandle,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let (idle_bg, idle_text, border) = match control.kind {
        UpdateControlKind::Action => (
            hsla(theme.accent_subtle),
            hsla(theme.accent),
            hsla(theme.accent),
        ),
        UpdateControlKind::Error => (
            hsla(theme.statusbar_bg),
            hsla(theme.danger),
            hsla(theme.danger),
        ),
        _ => (
            hsla(theme.statusbar_bg),
            hsla(theme.text_secondary),
            hsla(theme.border),
        ),
    };
    let hover_bg = hsla(theme.bg_hover);
    let active_bg = hsla(theme.bg_active);
    let hover_text = hsla(theme.text_primary);
    let font_weight = if control.highlighted {
        typo.font_weight_semibold
    } else {
        typo.font_weight_medium
    };

    div()
        .id("status-update-action")
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .h(px(spacing.statusbar_height - spacing.xs))
        .max_w(px(300.0))
        .px(px(spacing.sm))
        .border(px(theme.border_width))
        .border_color(border)
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, font_weight))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .active(move |style| style.bg(active_bg))
        .on_click(on_click)
        .child(control.label.clone())
}

/// Renders the minimal status bar.
#[allow(clippy::too_many_arguments)]
pub fn render_statusbar<FS, FT, FW, FB, FU>(
    theme: &ThemeTokens,
    model: StatusbarModel<'_>,
    focus: &StatusbarFocusHandles,
    on_toggle_sidebar: FB,
    on_toggle_source: FS,
    on_toggle_theme: FT,
    on_toggle_stats: FW,
    on_update_action: FU,
) -> impl IntoElement + use<FS, FT, FW, FB, FU>
where
    FS: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    FT: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    FW: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    FB: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    FU: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let bar_bg = hsla(theme.statusbar_bg);
    let bar_border = hsla(theme.statusbar_border);
    let text_secondary = hsla(theme.text_secondary);
    let danger = hsla(theme.danger);

    let left = div()
        .flex()
        .items_center()
        .gap(px(spacing.xs))
        .flex_shrink_0()
        .child(status_button(
            theme,
            "status-toggle-sidebar",
            SharedString::from(SIDEBAR_TOGGLE_LABEL),
            &focus.sidebar_toggle,
            model.sidebar_visible,
            on_toggle_sidebar,
        ))
        .child(status_button(
            theme,
            "status-toggle-source",
            SharedString::from(SOURCE_TOGGLE_LABEL),
            &focus.source_toggle,
            model.source_mode,
            on_toggle_source,
        ))
        .child(status_button(
            theme,
            "status-toggle-theme",
            SharedString::from(theme_toggle_label(model.theme_mode)),
            &focus.theme_toggle,
            false,
            on_toggle_theme,
        ));

    let writing_badge = writing_mode_badge(model.focus_mode, model.typewriter_mode).map(|label| {
        div()
            .px(px(spacing.xs))
            .text_size(px(typo.font_size_caption))
            .font(ui_font(theme, typo.font_weight_medium))
            .text_color(text_secondary)
            .child(label)
    });

    let control = update_control(model.update, model.version);
    let update_chip = match control.action {
        UpdateControlAction::None => update_notice(theme, &control).into_any_element(),
        UpdateControlAction::Check | UpdateControlAction::Install => {
            update_control_button(theme, &control, &focus.update_action, on_update_action)
                .into_any_element()
        }
    };

    let right = div()
        .flex()
        .items_center()
        .gap(px(spacing.xs))
        .flex_shrink_0()
        .when_some(writing_badge, |row, badge| row.child(badge))
        .child(update_chip)
        .child(status_button(
            theme,
            "status-toggle-stats",
            SharedString::from(model.stats.summary_text()),
            &focus.stats_toggle,
            model.stats_open,
            on_toggle_stats,
        ));

    let error = model.error.map(|message| {
        div()
            .flex_1()
            .min_w(px(0.0))
            .px(px(spacing.sm))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(danger)
            .child(message.to_owned())
    });

    div()
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(spacing.statusbar_height))
        .px(px(spacing.sm))
        .bg(bar_bg)
        .border_t(px(theme.border_width))
        .border_color(bar_border)
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_regular))
        .text_color(text_secondary)
        .child(left)
        .when_some(error, |row, error| row.child(error))
        .child(right)
}

/// Renders the word-count detail popover anchored above the status bar.
pub fn render_stats_popover(theme: &ThemeTokens, stats: &StatsSummary) -> impl IntoElement + use<> {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let rows = stats.detail_rows();

    div()
        .id("stats-popover")
        .occlude()
        .absolute()
        .right(px(spacing.md))
        .bottom(px(spacing.statusbar_height + spacing.xs))
        .w(px(STATS_POPOVER_WIDTH))
        .flex()
        .flex_col()
        .gap(px(spacing.xs))
        .p(px(spacing.md))
        .rounded(px(theme.radius_panel))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .bg(hsla(theme.bg_elevated))
        .text_color(hsla(theme.text_primary))
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_regular))
        .child(
            div()
                .pb(px(spacing.xxs))
                .font(ui_font(theme, typo.font_weight_semibold))
                .text_color(hsla(theme.text_primary))
                .child("文档统计"),
        )
        .children(rows.into_iter().map(|(label, value)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(spacing.md))
                .child(div().text_color(hsla(theme.text_secondary)).child(label))
                .child(
                    div()
                        .font(ui_font(theme, typo.font_weight_medium))
                        .text_color(hsla(theme.text_primary))
                        .child(value),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_computes_document_and_selection_counts() {
        let summary = StatsSummary::compute("hello world 你好\n", Some("hello"));
        assert_eq!(summary.document.words, 4);
        assert_eq!(summary.document.chars, 15);
        assert_eq!(summary.document.chars_no_spaces, 12);
        assert_eq!(summary.document.lines, 1);
        assert_eq!(summary.document.reading_minutes, 1);
        let selection = summary.selection.expect("selection counters");
        assert_eq!(selection.words, 1);
        assert_eq!(selection.chars, 5);
        assert_eq!(summary.summary_text(), "4 字 · 选区 1 字");
    }

    #[test]
    fn collapsed_or_empty_selection_uses_plain_word_count() {
        let none = StatsSummary::compute("alpha beta", None);
        assert_eq!(none.selection, None);
        assert_eq!(none.summary_text(), "2 字");
        let empty = StatsSummary::compute("alpha beta", Some(""));
        assert_eq!(empty.selection, None);
        assert_eq!(empty.summary_text(), "2 字");
    }

    #[test]
    fn empty_document_summary_and_detail_rows() {
        let summary = StatsSummary::default();
        assert_eq!(summary.summary_text(), "0 字");
        assert_eq!(
            summary.detail_rows(),
            vec![
                ("字数", "0".to_string()),
                ("字符数", "0".to_string()),
                ("不含空格", "0".to_string()),
                ("行数", "0".to_string()),
                ("预计阅读时长", "0 分钟".to_string()),
            ]
        );
    }

    #[test]
    fn detail_rows_cover_all_five_acceptance_metrics() {
        let summary = StatsSummary::compute("one two three\nfour\n", None);
        let rows = summary.detail_rows();
        let labels: Vec<&str> = rows.iter().map(|(label, _)| *label).collect();
        assert_eq!(
            labels,
            vec!["字数", "字符数", "不含空格", "行数", "预计阅读时长"]
        );
        assert_eq!(rows[0].1, "4");
        assert_eq!(rows[3].1, "2");
        assert_eq!(rows[4].1, "1 分钟");
    }

    #[test]
    fn writing_mode_badge_is_compact_and_only_shown_while_active() {
        assert_eq!(writing_mode_badge(false, false), None);
        assert_eq!(writing_mode_badge(true, false), Some("专注"));
        assert_eq!(writing_mode_badge(false, true), Some("打字机"));
        assert_eq!(writing_mode_badge(true, true), Some("专注 · 打字机"));
    }

    #[test]
    fn statusbar_labels_match_contract() {
        assert_eq!(SIDEBAR_TOGGLE_LABEL, "☰");
        assert_eq!(SOURCE_TOGGLE_LABEL, "</> 源码模式");
        assert!(theme_toggle_label(ThemeMode::Light).contains('亮'));
        assert!(theme_toggle_label(ThemeMode::Dark).contains('暗'));
        assert_ne!(
            theme_toggle_label(ThemeMode::Light),
            theme_toggle_label(ThemeMode::Dark)
        );
    }

    #[test]
    fn idle_statusbar_chip_shows_current_version_and_checks_on_click() {
        let control = update_control(&UpdatePhase::Idle, "0.1.1");
        assert_eq!(control.label, "v0.1.1");
        assert_eq!(control.kind, UpdateControlKind::Version);
        assert_eq!(control.action, UpdateControlAction::Check);
        assert!(!control.highlighted);
    }

    #[test]
    fn available_update_chip_is_highlighted_one_click_install() {
        use crate::updater::UpdateCandidate;

        let candidate = UpdateCandidate {
            version: semver::Version::new(0, 2, 0),
            tag: "v0.2.0".to_owned(),
            asset_name: "typort-linux-x64.tar.gz".to_owned(),
            asset_url: "https://example.test/typort-linux-x64.tar.gz".to_owned(),
            checksums_url: None,
        };
        let control = update_control(&UpdatePhase::Available(candidate), "0.1.1");
        assert_eq!(control.kind, UpdateControlKind::Action);
        assert_eq!(control.action, UpdateControlAction::Install);
        assert!(control.highlighted);
        assert!(control.label.contains("发现新版本 v0.2.0"));
        assert!(control.label.contains("立即升级"));
    }

    #[test]
    fn busy_up_to_date_and_failed_chips_are_visible_with_expected_actions() {
        let checking = update_control(&UpdatePhase::Checking, "0.1.1");
        assert_eq!(checking.label, "检查更新…");
        assert_eq!(checking.kind, UpdateControlKind::Busy);
        assert_eq!(checking.action, UpdateControlAction::None);

        let downloading = update_control(
            &UpdatePhase::Downloading(semver::Version::new(0, 2, 0)),
            "0.1.1",
        );
        assert!(downloading.label.contains("正在下载更新 v0.2.0"));
        assert_eq!(downloading.action, UpdateControlAction::None);

        let installing = update_control(
            &UpdatePhase::Installing(semver::Version::new(0, 2, 0)),
            "0.1.1",
        );
        assert!(installing.label.contains("正在安装更新 v0.2.0"));
        assert_eq!(installing.action, UpdateControlAction::None);

        let up_to_date = update_control(
            &UpdatePhase::UpToDate(semver::Version::new(0, 1, 1)),
            "0.1.1",
        );
        assert_eq!(up_to_date.label, "已是最新版本 v0.1.1");
        assert_eq!(up_to_date.kind, UpdateControlKind::Info);
        assert_eq!(up_to_date.action, UpdateControlAction::Check);

        let failed = update_control(&UpdatePhase::Failed("超时".to_owned()), "0.1.1");
        assert!(failed.label.contains("更新失败：超时"));
        assert!(failed.label.contains("重试"));
        assert_eq!(failed.kind, UpdateControlKind::Error);
        assert_eq!(failed.action, UpdateControlAction::Check);
        assert!(!failed.highlighted);
    }
}
