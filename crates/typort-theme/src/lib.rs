//! Global semantic theme tokens for Typort.
//!
//! The crate is intentionally dependency-free (no `gpui` and no rendering
//! context) so every palette and contrast invariant can be tested headlessly
//! and consumed by any layer.
//!
//! Every visual constant that must stay identical across components lives in
//! [`ThemeTokens`]: focus-ring color and width, border width, control/panel
//! radii, the weak Markdown `syntax_marker` color and the focus-mode dimming
//! opacity. Components must read these tokens instead of hard-coding values.

mod github_light;
mod night_dark;

pub use github_light::GithubLight;
pub use night_dark::NightDark;

/// Global border width shared by every bordered surface (`1px`).
pub const BORDER_WIDTH: f32 = 1.0;
/// Global focus-ring width shared by every interactive control (`2px`).
pub const FOCUS_RING_WIDTH: f32 = 2.0;
/// Corner radius for interactive controls such as buttons and inputs (`6px`).
pub const RADIUS_CONTROL: f32 = 6.0;
/// Corner radius for panels, popovers and dialogs (`8px`).
pub const RADIUS_PANEL: f32 = 8.0;
/// Opacity applied to non-active paragraphs in focus mode.
pub const FOCUS_DIM_OPACITY: f32 = 0.35;

/// Theme variant selected by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeMode {
    /// Typora Github-inspired light theme.
    #[default]
    Light,
    /// Typora Night-inspired dark theme.
    Dark,
}

impl ThemeMode {
    /// Every selectable theme, in menu order.
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];

    /// Stable identifier used in configuration files.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Light => "github-light",
            Self::Dark => "night-dark",
        }
    }

    /// Human-readable theme name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Github Light",
            Self::Dark => "Night Dark",
        }
    }

    /// Whether this mode renders on a dark canvas.
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// The opposite mode, used by the theme toggle action.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Platform whose font fallback stack should be selected
/// (see `docs/ARCHITECTURE.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontPlatform {
    /// macOS: `-apple-system` + `PingFang SC`, `SF Mono` + `Menlo`.
    MacOs,
    /// Windows: `Segoe UI` + `Microsoft YaHei UI`, `Consolas` + `Cascadia Mono`.
    Windows,
    /// Linux (CI and secondary): Noto Sans / Noto Sans Mono fallbacks.
    Linux,
}

impl FontPlatform {
    /// The platform this crate was compiled for.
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

/// Straight-alpha sRGB color stored as bytes.
///
/// Lightweight conversion helpers keep this crate independent from `gpui`:
/// consumers build a `gpui::Rgba` from [`Color::to_rgba_f32`] or parse
/// [`Color::to_hex`]. This avoids pulling a rendering context into headless
/// theme tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`, `255` = opaque).
    pub a: u8,
}

impl Color {
    /// Opaque RGB color from `0xRRGGBB`.
    pub const fn rgb(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xff) as u8,
            g: ((hex >> 8) & 0xff) as u8,
            b: (hex & 0xff) as u8,
            a: 0xff,
        }
    }

    /// RGBA color with explicit channels.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Returns a copy with the alpha channel replaced.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// `0xRRGGBB`, ignoring alpha.
    pub const fn hex_rgb(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    /// `#rrggbb` for opaque colors and `#rrggbbaa` when translucent.
    pub fn to_hex(self) -> String {
        let Self { r, g, b, a } = self;
        if a == u8::MAX {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    /// Non-linear sRGB channels normalized to `0.0..=1.0`, matching the
    /// field layout of `gpui::Rgba`.
    pub fn to_rgba_f32(self) -> [f32; 4] {
        [
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
            f32::from(self.a) / 255.0,
        ]
    }

    /// Whether the color is fully opaque.
    pub const fn is_opaque(self) -> bool {
        self.a == u8::MAX
    }

    /// WCAG 2.x relative luminance of the sRGB channels (alpha is ignored).
    pub fn relative_luminance(self) -> f64 {
        fn linearize(channel: u8) -> f64 {
            let c = f64::from(channel) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linearize(self.r) + 0.7152 * linearize(self.g) + 0.0722 * linearize(self.b)
    }

    /// WCAG 2.x contrast ratio against another opaque color (`1.0..=21.0`).
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let a = self.relative_luminance();
        let b = other.relative_luminance();
        let (lighter, darker) = if a >= b { (a, b) } else { (b, a) };
        (lighter + 0.05) / (darker + 0.05)
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Typography scale shared by editor content and window chrome.
///
/// Font sizes and letter spacing are logical pixels (`px`). Line heights are
/// unitless multipliers of the corresponding font size, and weights are
/// OpenType numeric weights.
#[derive(Debug, Clone, PartialEq)]
pub struct TypographyTokens {
    /// Platform these font stacks target.
    pub platform: FontPlatform,
    /// Primary UI/body font family.
    pub ui_font: &'static str,
    /// CJK-capable fallback for body and UI text.
    pub ui_fallback_font: &'static str,
    /// Primary monospace family for code blocks.
    pub mono_font: &'static str,
    /// Monospace fallback for CJK code/comments.
    pub mono_fallback_font: &'static str,

    /// Caption/status-bar text size (`px`).
    pub font_size_caption: f32,
    /// Control, titlebar and menu label size (`px`).
    pub font_size_ui: f32,
    /// Secondary body text (tables, captions) size (`px`).
    pub font_size_body_sm: f32,
    /// Editor body text size (`px`).
    pub font_size_body: f32,
    /// Code block and inline code text size (`px`).
    pub font_size_code: f32,
    /// H1 font size (`px`).
    pub font_size_h1: f32,
    /// H2 font size (`px`).
    pub font_size_h2: f32,
    /// H3 font size (`px`).
    pub font_size_h3: f32,
    /// H4 font size (`px`).
    pub font_size_h4: f32,
    /// H5 font size (`px`).
    pub font_size_h5: f32,
    /// H6 font size (`px`).
    pub font_size_h6: f32,

    /// Line-height multiplier for UI chrome.
    pub line_height_ui: f32,
    /// Line-height multiplier for body paragraphs.
    pub line_height_body: f32,
    /// Line-height multiplier for headings.
    pub line_height_heading: f32,
    /// Line-height multiplier for code blocks.
    pub line_height_code: f32,

    /// Regular body weight.
    pub font_weight_regular: u16,
    /// Medium weight for UI emphasis.
    pub font_weight_medium: u16,
    /// Semibold weight for headings and strong text.
    pub font_weight_semibold: u16,
    /// Bold weight.
    pub font_weight_bold: u16,

    /// Letter spacing for body text (`px`).
    pub letter_spacing_body: f32,
    /// Letter spacing for headings (`px`).
    pub letter_spacing_heading: f32,
}

impl TypographyTokens {
    /// Builds the typography scale for `platform`.
    pub fn for_platform(platform: FontPlatform) -> Self {
        let (ui_font, ui_fallback_font, mono_font, mono_fallback_font) = match platform {
            FontPlatform::MacOs => ("-apple-system", "PingFang SC", "SF Mono", "Menlo"),
            // `Consolas` ships with every Windows 10+ install (including
            // bare Win10 boxes without the optional `Cascadia Mono` font), so
            // it must be the primary code family, with Cascadia Mono only as
            // an optional fallback.
            FontPlatform::Windows => (
                "Segoe UI",
                "Microsoft YaHei UI",
                "Consolas",
                "Cascadia Mono",
            ),
            FontPlatform::Linux => (
                "Noto Sans",
                "Noto Sans CJK SC",
                "Noto Sans Mono",
                "Noto Sans Mono CJK SC",
            ),
        };
        Self {
            platform,
            ui_font,
            ui_fallback_font,
            mono_font,
            mono_fallback_font,
            font_size_caption: 11.0,
            font_size_ui: 13.0,
            font_size_body_sm: 14.0,
            font_size_body: 16.0,
            font_size_code: 14.0,
            font_size_h1: 32.0,
            font_size_h2: 26.0,
            font_size_h3: 22.0,
            font_size_h4: 19.0,
            font_size_h5: 16.0,
            font_size_h6: 14.0,
            line_height_ui: 1.4,
            line_height_body: 1.6,
            line_height_heading: 1.3,
            line_height_code: 1.5,
            font_weight_regular: 400,
            font_weight_medium: 500,
            font_weight_semibold: 600,
            font_weight_bold: 700,
            letter_spacing_body: 0.0,
            letter_spacing_heading: -0.2,
        }
    }

    /// Ordered `[ui_font, ui_fallback_font]` stack for body/UI text.
    pub fn ui_font_stack(&self) -> [&'static str; 2] {
        [self.ui_font, self.ui_fallback_font]
    }

    /// Ordered `[mono_font, mono_fallback_font]` stack for code.
    pub fn mono_font_stack(&self) -> [&'static str; 2] {
        [self.mono_font, self.mono_fallback_font]
    }

    /// Heading sizes H1..=H6 in descending order.
    pub fn heading_sizes(&self) -> [f32; 6] {
        [
            self.font_size_h1,
            self.font_size_h2,
            self.font_size_h3,
            self.font_size_h4,
            self.font_size_h5,
            self.font_size_h6,
        ]
    }
}

/// Spacing, layout rhythm and window-chrome sizing tokens (logical pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpacingTokens {
    /// Base spacing unit (`4px`).
    pub unit: f32,
    /// Extra-extra-small spacing (`2px`).
    pub xxs: f32,
    /// Extra-small spacing (`4px`).
    pub xs: f32,
    /// Small spacing (`8px`).
    pub sm: f32,
    /// Medium spacing (`12px`).
    pub md: f32,
    /// Large spacing (`16px`).
    pub lg: f32,
    /// Extra-large spacing (`24px`).
    pub xl: f32,
    /// Extra-extra-large spacing (`32px`).
    pub xxl: f32,
    /// Largest spacing step (`48px`).
    pub xxxl: f32,

    /// Horizontal padding around the editor content column.
    pub editor_padding_x: f32,
    /// Vertical padding above/below the editor content column.
    pub editor_padding_y: f32,
    /// Maximum readable line width for the editor content column.
    pub content_max_width: f32,
    /// Gap between consecutive paragraphs.
    pub paragraph_gap: f32,
    /// Space above a heading block.
    pub heading_gap_top: f32,
    /// Space below a heading block.
    pub heading_gap_bottom: f32,
    /// Horizontal indent per list nesting level.
    pub list_indent: f32,
    /// Gap between list items.
    pub list_item_gap: f32,
    /// Horizontal padding inside blockquotes.
    pub blockquote_padding_x: f32,
    /// Vertical padding inside blockquotes.
    pub blockquote_padding_y: f32,
    /// Horizontal padding inside fenced code blocks.
    pub code_block_padding_x: f32,
    /// Vertical padding inside fenced code blocks.
    pub code_block_padding_y: f32,
    /// Horizontal padding for inline code.
    pub inline_code_padding_x: f32,
    /// Vertical padding for inline code.
    pub inline_code_padding_y: f32,
    /// Horizontal padding for table cells.
    pub table_cell_padding_x: f32,
    /// Vertical padding for table cells.
    pub table_cell_padding_y: f32,
    /// Height of the minimal titlebar.
    pub titlebar_height: f32,
    /// Height of the minimal status bar.
    pub statusbar_height: f32,
    /// Width of the overlay scrollbar.
    pub scrollbar_width: f32,
    /// Gap between a focused control's border and its focus ring.
    pub focus_ring_offset: f32,
}

impl SpacingTokens {
    /// Builds the shared spacing scale.
    pub const fn new() -> Self {
        Self {
            unit: 4.0,
            xxs: 2.0,
            xs: 4.0,
            sm: 8.0,
            md: 12.0,
            lg: 16.0,
            xl: 24.0,
            xxl: 32.0,
            xxxl: 48.0,
            editor_padding_x: 48.0,
            editor_padding_y: 32.0,
            content_max_width: 860.0,
            paragraph_gap: 12.0,
            heading_gap_top: 24.0,
            heading_gap_bottom: 12.0,
            list_indent: 24.0,
            list_item_gap: 4.0,
            blockquote_padding_x: 16.0,
            blockquote_padding_y: 4.0,
            code_block_padding_x: 16.0,
            code_block_padding_y: 12.0,
            inline_code_padding_x: 4.0,
            inline_code_padding_y: 1.0,
            table_cell_padding_x: 12.0,
            table_cell_padding_y: 6.0,
            titlebar_height: 40.0,
            statusbar_height: 28.0,
            scrollbar_width: 10.0,
            focus_ring_offset: 2.0,
        }
    }
}

impl Default for SpacingTokens {
    fn default() -> Self {
        Self::new()
    }
}

/// Complete semantic token set for one theme mode.
///
/// Components consume these fields directly; any color, focus ring, border,
/// radius, typography size or spacing value that is not listed here would be
/// a private hard-code violating the global visual contract.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeTokens {
    /// Theme mode this token set belongs to.
    pub mode: ThemeMode,
    /// Display name of the palette.
    pub name: &'static str,

    // ---- Canvas & surfaces ----
    /// Editor canvas background.
    pub bg: Color,
    /// Sidebar, titlebar and status-bar surface.
    pub bg_secondary: Color,
    /// Menus, popovers and dialogs surface.
    pub bg_elevated: Color,
    /// Inset surface (code blocks, inline code, table headers).
    pub bg_inset: Color,
    /// Hover background for interactive rows/controls.
    pub bg_hover: Color,
    /// Active/pressed background for interactive rows/controls.
    pub bg_active: Color,
    /// Selected row background (sidebar outline, command palette).
    pub bg_selected: Color,
    /// Modal scrim color (translucent).
    pub overlay: Color,

    // ---- Text & selection ----
    /// Primary body/heading text color.
    pub text_primary: Color,
    /// Secondary text (quotes, metadata, inactive labels).
    pub text_secondary: Color,
    /// Tertiary text (placeholders, hints).
    pub text_tertiary: Color,
    /// Disabled text color.
    pub text_disabled: Color,
    /// Text placed on top of an `accent` fill.
    pub text_on_accent: Color,
    /// IME caret / cursor color.
    pub caret: Color,
    /// Text selection background.
    pub selection_bg: Color,
    /// Text color inside a selection.
    pub selection_text: Color,

    // ---- Accent & links ----
    /// Primary accent color (buttons, active indicators, focus ring base).
    pub accent: Color,
    /// Hover state for accent-colored elements.
    pub accent_hover: Color,
    /// Subtle accent-tinted surface (chips, selected badges).
    pub accent_subtle: Color,
    /// Hyperlink color in rendered Markdown.
    pub link: Color,
    /// Hover color for links.
    pub link_hover: Color,

    // ---- Window chrome ----
    /// Minimal titlebar background.
    pub titlebar_bg: Color,
    /// Minimal titlebar bottom border color.
    pub titlebar_border: Color,
    /// Minimal status bar background.
    pub statusbar_bg: Color,
    /// Minimal status bar top border color.
    pub statusbar_border: Color,
    /// Unsaved-changes dirty dot color.
    pub dirty_indicator: Color,
    /// Background of the source-mode / live-mode chip.
    pub mode_chip_bg: Color,
    /// Text color of the source-mode / live-mode chip.
    pub mode_chip_text: Color,

    // ---- Borders, focus & scrollbars ----
    /// Default border color for controls, panels and tables.
    pub border: Color,
    /// Subtle divider color.
    pub border_subtle: Color,
    /// Strong border color for hovered/emphasized elements.
    pub border_strong: Color,
    /// Focus-ring color (width is [`ThemeTokens::focus_ring_width`]).
    pub focus_ring: Color,
    /// Scrollbar track color.
    pub scrollbar_track: Color,
    /// Scrollbar thumb color.
    pub scrollbar_thumb: Color,
    /// Scrollbar thumb hover color.
    pub scrollbar_thumb_hover: Color,

    // ---- Markdown syntax & blocks ----
    /// Weak color for Markdown syntax markers (`#`, `**`, `>` ...) when active.
    pub syntax_marker: Color,
    /// Heading text color.
    pub syntax_heading: Color,
    /// Strong/bold text color.
    pub syntax_strong: Color,
    /// Emphasized/italic text color.
    pub syntax_emphasis: Color,
    /// Strikethrough text color.
    pub syntax_strikethrough: Color,
    /// Markdown link text color.
    pub syntax_link: Color,
    /// Markdown link URL color when expanded.
    pub syntax_link_url: Color,
    /// Inline code text color.
    pub syntax_code: Color,
    /// Inline code background color.
    pub syntax_code_bg: Color,
    /// Fenced code block background color.
    pub syntax_code_block_bg: Color,
    /// Fenced code block border and language label color.
    pub syntax_code_block_border: Color,
    /// Blockquote text color.
    pub syntax_quote: Color,
    /// Blockquote left bar color.
    pub syntax_quote_border: Color,
    /// Blockquote background color.
    pub syntax_quote_bg: Color,
    /// List bullet/number marker color.
    pub syntax_list_marker: Color,
    /// Checked task checkbox color.
    pub syntax_task_done: Color,
    /// Unchecked task checkbox color.
    pub syntax_task_todo: Color,
    /// Thematic break (`---`) line color.
    pub syntax_hr: Color,
    /// Code highlighting: comments.
    pub syntax_comment: Color,
    /// Code highlighting: keywords and control flow.
    pub syntax_keyword: Color,
    /// Code highlighting: string literals.
    pub syntax_string: Color,
    /// Code highlighting: numeric literals.
    pub syntax_number: Color,
    /// Code highlighting: function and method names.
    pub syntax_function: Color,
    /// Code highlighting: types, classes and tags.
    pub syntax_type: Color,
    /// Code highlighting: variables, attributes and properties.
    pub syntax_variable: Color,
    /// Code highlighting: operators.
    pub syntax_operator: Color,
    /// Code highlighting: punctuation.
    pub syntax_punctuation: Color,
    /// Code highlighting: invalid/error tokens.
    pub syntax_error: Color,
    /// Table border color.
    pub table_border: Color,
    /// Table header background color.
    pub table_header_bg: Color,
    /// Table zebra-stripe background color.
    pub table_stripe_bg: Color,
    /// Regular in-document search match highlight.
    pub search_match_bg: Color,
    /// Active in-document search match highlight.
    pub search_match_active_bg: Color,

    // ---- Semantic status ----
    /// Success status color (task checked, saved state).
    pub success: Color,
    /// Warning status color.
    pub warning: Color,
    /// Error/danger status color.
    pub danger: Color,
    /// Informational status color.
    pub info: Color,

    // ---- Global visual invariants ----
    /// Global border width in logical pixels (`1px`).
    pub border_width: f32,
    /// Global focus-ring width in logical pixels (`2px`).
    pub focus_ring_width: f32,
    /// Control corner radius in logical pixels (`6px`).
    pub radius_control: f32,
    /// Panel corner radius in logical pixels (`8px`).
    pub radius_panel: f32,
    /// Opacity applied to non-active paragraphs in focus mode.
    pub focus_dim_opacity: f32,

    /// Typography tokens.
    pub typography: TypographyTokens,
    /// Spacing and layout tokens.
    pub spacing: SpacingTokens,
}

impl ThemeTokens {
    /// Tokens for `mode` using the current host platform's font stack.
    pub fn for_mode(mode: ThemeMode) -> Self {
        Self::for_mode_on(mode, FontPlatform::current())
    }

    /// Tokens for `mode` with an explicit font platform.
    pub fn for_mode_on(mode: ThemeMode, platform: FontPlatform) -> Self {
        match mode {
            ThemeMode::Light => GithubLight::tokens_for(platform),
            ThemeMode::Dark => NightDark::tokens_for(platform),
        }
    }

    /// Whether this token set renders on a dark canvas.
    pub const fn is_dark(&self) -> bool {
        self.mode.is_dark()
    }
}

impl From<ThemeMode> for ThemeTokens {
    fn from(mode: ThemeMode) -> Self {
        Self::for_mode(mode)
    }
}
