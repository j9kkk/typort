//! Typora "Night" inspired dark theme palette.

use crate::{
    BORDER_WIDTH, Color, FOCUS_DIM_OPACITY, FOCUS_RING_WIDTH, FontPlatform, RADIUS_CONTROL,
    RADIUS_PANEL, SpacingTokens, ThemeMode, ThemeTokens, TypographyTokens,
};

/// Typora "Night" inspired dark theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NightDark;

impl NightDark {
    /// Theme mode represented by this palette.
    pub const MODE: ThemeMode = ThemeMode::Dark;
    /// Display name shown in theme pickers.
    pub const NAME: &'static str = "Night Dark";

    /// Builds the palette using the current platform's font stack.
    pub fn tokens() -> ThemeTokens {
        Self::tokens_for(FontPlatform::current())
    }

    /// Builds the palette with an explicit font stack.
    pub fn tokens_for(platform: FontPlatform) -> ThemeTokens {
        ThemeTokens {
            mode: Self::MODE,
            name: Self::NAME,

            // Canvas & surfaces
            bg: Color::rgb(0x363b40),
            bg_secondary: Color::rgb(0x2e3235),
            bg_elevated: Color::rgb(0x3e444b),
            bg_inset: Color::rgb(0x2b2f34),
            bg_hover: Color::rgb(0x424850),
            bg_active: Color::rgb(0x4a515a),
            bg_selected: Color::rgb(0x1f3a52),
            overlay: Color::rgba(0, 0, 0, 140), // 55% scrim over the dark canvas

            // Text & selection
            text_primary: Color::rgb(0xe1e5ea),
            text_secondary: Color::rgb(0xaab4bf),
            text_tertiary: Color::rgb(0xa3adb9),
            text_disabled: Color::rgb(0x6e7681),
            text_on_accent: Color::rgb(0x0d1117),
            caret: Color::rgb(0xe1e5ea),
            selection_bg: Color::rgb(0x264f78),
            selection_text: Color::rgb(0xe6edf3),

            // Accent & links
            accent: Color::rgb(0x6cb6ff),
            accent_hover: Color::rgb(0x8cc8ff),
            accent_subtle: Color::rgb(0x1b3a57),
            link: Color::rgb(0x6cb6ff),
            link_hover: Color::rgb(0x8cc8ff),

            // Window chrome
            titlebar_bg: Color::rgb(0x2e3235),
            titlebar_border: Color::rgb(0x4a5159),
            statusbar_bg: Color::rgb(0x2e3235),
            statusbar_border: Color::rgb(0x4a5159),
            dirty_indicator: Color::rgb(0xe3b341),
            mode_chip_bg: Color::rgb(0x1b3a57),
            mode_chip_text: Color::rgb(0x8cc8ff),

            // Borders, focus & scrollbars
            border: Color::rgb(0x4a5159),
            border_subtle: Color::rgb(0x3f454c),
            border_strong: Color::rgb(0x5c6570),
            focus_ring: Color::rgb(0x6cb6ff),
            scrollbar_track: Color::rgb(0x2e3235),
            scrollbar_thumb: Color::rgb(0x555c66),
            scrollbar_thumb_hover: Color::rgb(0x7a828d),

            // Markdown syntax & blocks
            syntax_marker: Color::rgb(0xa3adb9),
            syntax_heading: Color::rgb(0xe6edf3),
            syntax_strong: Color::rgb(0xe6edf3),
            syntax_emphasis: Color::rgb(0xe1e5ea),
            syntax_strikethrough: Color::rgb(0xa3adb9),
            syntax_link: Color::rgb(0x6cb6ff),
            syntax_link_url: Color::rgb(0xa3adb9),
            syntax_code: Color::rgb(0xffa657),
            syntax_code_bg: Color::rgb(0x2b2f34),
            syntax_code_block_bg: Color::rgb(0x262a2f),
            syntax_code_block_border: Color::rgb(0x444c56),
            syntax_quote: Color::rgb(0xaab4bf),
            syntax_quote_border: Color::rgb(0x5c6570),
            syntax_quote_bg: Color::rgb(0x31363b),
            syntax_list_marker: Color::rgb(0xa3adb9),
            syntax_task_done: Color::rgb(0x56d364),
            syntax_task_todo: Color::rgb(0xa3adb9),
            syntax_hr: Color::rgb(0x4a5159),
            syntax_comment: Color::rgb(0xa3adb9),
            syntax_keyword: Color::rgb(0xff7b72),
            syntax_string: Color::rgb(0xa5d6ff),
            syntax_number: Color::rgb(0x79c0ff),
            syntax_function: Color::rgb(0xd2a8ff),
            syntax_type: Color::rgb(0x7ee787),
            syntax_variable: Color::rgb(0xffa657),
            syntax_operator: Color::rgb(0xff7b72),
            syntax_punctuation: Color::rgb(0xb1bac4),
            syntax_error: Color::rgb(0xff7b72),
            table_border: Color::rgb(0x444c56),
            table_header_bg: Color::rgb(0x2e3235),
            table_stripe_bg: Color::rgb(0x31363b),
            search_match_bg: Color::rgb(0x5a4a16),
            search_match_active_bg: Color::rgb(0x6b4f10),

            // Semantic status
            success: Color::rgb(0x56d364),
            warning: Color::rgb(0xe3b341),
            danger: Color::rgb(0xff8a80),
            info: Color::rgb(0x6cb6ff),

            // Global visual invariants
            border_width: BORDER_WIDTH,
            focus_ring_width: FOCUS_RING_WIDTH,
            radius_control: RADIUS_CONTROL,
            radius_panel: RADIUS_PANEL,
            focus_dim_opacity: FOCUS_DIM_OPACITY,

            typography: TypographyTokens::for_platform(platform),
            spacing: SpacingTokens::new(),
        }
    }
}
