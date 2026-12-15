//! Typora "Github" inspired light theme palette.

use crate::{
    BORDER_WIDTH, Color, FOCUS_DIM_OPACITY, FOCUS_RING_WIDTH, FontPlatform, RADIUS_CONTROL,
    RADIUS_PANEL, SpacingTokens, ThemeMode, ThemeTokens, TypographyTokens,
};

/// Typora "Github" inspired light theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GithubLight;

impl GithubLight {
    /// Theme mode represented by this palette.
    pub const MODE: ThemeMode = ThemeMode::Light;
    /// Display name shown in theme pickers.
    pub const NAME: &'static str = "Github Light";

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
            bg: Color::rgb(0xffffff),
            bg_secondary: Color::rgb(0xf6f8fa),
            bg_elevated: Color::rgb(0xffffff),
            bg_inset: Color::rgb(0xf6f8fa),
            bg_hover: Color::rgb(0xeef1f4),
            bg_active: Color::rgb(0xe4e9ee),
            bg_selected: Color::rgb(0xddf4ff),
            overlay: Color::rgba(31, 35, 40, 82), // 32% scrim over the light canvas

            // Text & selection
            text_primary: Color::rgb(0x1f2328),
            text_secondary: Color::rgb(0x57606a),
            text_tertiary: Color::rgb(0x59636e),
            text_disabled: Color::rgb(0x8c959f),
            text_on_accent: Color::rgb(0xffffff),
            caret: Color::rgb(0x1f2328),
            selection_bg: Color::rgb(0xb6d7ff),
            selection_text: Color::rgb(0x1f2328),

            // Accent & links
            accent: Color::rgb(0x0969da),
            accent_hover: Color::rgb(0x0550ae),
            accent_subtle: Color::rgb(0xddf4ff),
            link: Color::rgb(0x0969da),
            link_hover: Color::rgb(0x0550ae),

            // Window chrome
            titlebar_bg: Color::rgb(0xf6f8fa),
            titlebar_border: Color::rgb(0xd0d7de),
            statusbar_bg: Color::rgb(0xf6f8fa),
            statusbar_border: Color::rgb(0xd0d7de),
            dirty_indicator: Color::rgb(0xb37f00),
            mode_chip_bg: Color::rgb(0xddf4ff),
            mode_chip_text: Color::rgb(0x0550ae),

            // Borders, focus & scrollbars
            border: Color::rgb(0xd0d7de),
            border_subtle: Color::rgb(0xe6eaef),
            border_strong: Color::rgb(0xafb8c1),
            focus_ring: Color::rgb(0x0969da),
            scrollbar_track: Color::rgb(0xf6f8fa),
            scrollbar_thumb: Color::rgb(0xc4ccd4),
            scrollbar_thumb_hover: Color::rgb(0x8c959f),

            // Markdown syntax & blocks
            syntax_marker: Color::rgb(0x59636e),
            syntax_heading: Color::rgb(0x1f2328),
            syntax_strong: Color::rgb(0x1f2328),
            syntax_emphasis: Color::rgb(0x1f2328),
            syntax_strikethrough: Color::rgb(0x59636e),
            syntax_link: Color::rgb(0x0969da),
            syntax_link_url: Color::rgb(0x57606a),
            syntax_code: Color::rgb(0xcf222e),
            syntax_code_bg: Color::rgb(0xf6f8fa),
            syntax_code_block_bg: Color::rgb(0xf6f8fa),
            syntax_code_block_border: Color::rgb(0xd0d7de),
            syntax_quote: Color::rgb(0x57606a),
            syntax_quote_border: Color::rgb(0xafb8c1),
            syntax_quote_bg: Color::rgb(0xf6f8fa),
            syntax_list_marker: Color::rgb(0x57606a),
            syntax_task_done: Color::rgb(0x1a7f37),
            syntax_task_todo: Color::rgb(0x57606a),
            syntax_hr: Color::rgb(0xd0d7de),
            syntax_comment: Color::rgb(0x636c76),
            syntax_keyword: Color::rgb(0xcf222e),
            syntax_string: Color::rgb(0x0a3069),
            syntax_number: Color::rgb(0x0550ae),
            syntax_function: Color::rgb(0x8250df),
            syntax_type: Color::rgb(0x116329),
            syntax_variable: Color::rgb(0x953800),
            syntax_operator: Color::rgb(0xcf222e),
            syntax_punctuation: Color::rgb(0x57606a),
            syntax_error: Color::rgb(0xcf222e),
            table_border: Color::rgb(0xd0d7de),
            table_header_bg: Color::rgb(0xf6f8fa),
            table_stripe_bg: Color::rgb(0xf9fafb),
            search_match_bg: Color::rgb(0xfff8c5),
            search_match_active_bg: Color::rgb(0xffd33d),

            // Semantic status
            success: Color::rgb(0x1a7f37),
            warning: Color::rgb(0x9a6700),
            danger: Color::rgb(0xcf222e),
            info: Color::rgb(0x0969da),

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
