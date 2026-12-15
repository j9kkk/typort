//! Contract tests for `typort-theme`: palette identity, global visual
//! invariants, WCAG contrast and headless typography/spacing tokens.

use typort_theme::{
    BORDER_WIDTH, Color, FOCUS_DIM_OPACITY, FOCUS_RING_WIDTH, FontPlatform, GithubLight, NightDark,
    RADIUS_CONTROL, RADIUS_PANEL, SpacingTokens, ThemeMode, ThemeTokens, TypographyTokens,
};

const ALL_MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];
const ALL_PLATFORMS: [FontPlatform; 3] = [
    FontPlatform::MacOs,
    FontPlatform::Windows,
    FontPlatform::Linux,
];

fn tokens(mode: ThemeMode) -> ThemeTokens {
    ThemeTokens::for_mode(mode)
}

fn assert_contrast(fg: Color, bg: Color, minimum: f64, label: &str) {
    let ratio = fg.contrast_ratio(bg);
    assert!(
        ratio >= minimum,
        "{label}: {fg} on {bg} has contrast {ratio:.2}, expected at least {minimum:.2}"
    );
}

fn assert_opaque(color: Color, label: &str) {
    assert!(color.is_opaque(), "{label} must be opaque, got {color}");
}

fn all_palette_colors(t: &ThemeTokens) -> Vec<(&'static str, Color)> {
    vec![
        // Canvas & surfaces
        ("bg", t.bg),
        ("bg_secondary", t.bg_secondary),
        ("bg_elevated", t.bg_elevated),
        ("bg_inset", t.bg_inset),
        ("bg_hover", t.bg_hover),
        ("bg_active", t.bg_active),
        ("bg_selected", t.bg_selected),
        ("overlay", t.overlay),
        // Text & selection
        ("text_primary", t.text_primary),
        ("text_secondary", t.text_secondary),
        ("text_tertiary", t.text_tertiary),
        ("text_disabled", t.text_disabled),
        ("text_on_accent", t.text_on_accent),
        ("caret", t.caret),
        ("selection_bg", t.selection_bg),
        ("selection_text", t.selection_text),
        // Accent & links
        ("accent", t.accent),
        ("accent_hover", t.accent_hover),
        ("accent_subtle", t.accent_subtle),
        ("link", t.link),
        ("link_hover", t.link_hover),
        // Window chrome
        ("titlebar_bg", t.titlebar_bg),
        ("titlebar_border", t.titlebar_border),
        ("statusbar_bg", t.statusbar_bg),
        ("statusbar_border", t.statusbar_border),
        ("dirty_indicator", t.dirty_indicator),
        ("mode_chip_bg", t.mode_chip_bg),
        ("mode_chip_text", t.mode_chip_text),
        // Borders, focus & scrollbars
        ("border", t.border),
        ("border_subtle", t.border_subtle),
        ("border_strong", t.border_strong),
        ("focus_ring", t.focus_ring),
        ("scrollbar_track", t.scrollbar_track),
        ("scrollbar_thumb", t.scrollbar_thumb),
        ("scrollbar_thumb_hover", t.scrollbar_thumb_hover),
        // Markdown syntax & blocks
        ("syntax_marker", t.syntax_marker),
        ("syntax_heading", t.syntax_heading),
        ("syntax_strong", t.syntax_strong),
        ("syntax_emphasis", t.syntax_emphasis),
        ("syntax_strikethrough", t.syntax_strikethrough),
        ("syntax_link", t.syntax_link),
        ("syntax_link_url", t.syntax_link_url),
        ("syntax_code", t.syntax_code),
        ("syntax_code_bg", t.syntax_code_bg),
        ("syntax_code_block_bg", t.syntax_code_block_bg),
        ("syntax_code_block_border", t.syntax_code_block_border),
        ("syntax_quote", t.syntax_quote),
        ("syntax_quote_border", t.syntax_quote_border),
        ("syntax_quote_bg", t.syntax_quote_bg),
        ("syntax_list_marker", t.syntax_list_marker),
        ("syntax_task_done", t.syntax_task_done),
        ("syntax_task_todo", t.syntax_task_todo),
        ("syntax_hr", t.syntax_hr),
        ("syntax_comment", t.syntax_comment),
        ("syntax_keyword", t.syntax_keyword),
        ("syntax_string", t.syntax_string),
        ("syntax_number", t.syntax_number),
        ("syntax_function", t.syntax_function),
        ("syntax_type", t.syntax_type),
        ("syntax_variable", t.syntax_variable),
        ("syntax_operator", t.syntax_operator),
        ("syntax_punctuation", t.syntax_punctuation),
        ("syntax_error", t.syntax_error),
        ("table_border", t.table_border),
        ("table_header_bg", t.table_header_bg),
        ("table_stripe_bg", t.table_stripe_bg),
        ("search_match_bg", t.search_match_bg),
        ("search_match_active_bg", t.search_match_active_bg),
        // Semantic status
        ("success", t.success),
        ("warning", t.warning),
        ("danger", t.danger),
        ("info", t.info),
    ]
}

// ---------------------------------------------------------------------------
// Mode identity & dispatch
// ---------------------------------------------------------------------------

#[test]
fn light_mode_identity() {
    let t = tokens(ThemeMode::Light);
    assert_eq!(t.mode, ThemeMode::Light);
    assert_eq!(t.name, "Github Light");
    assert!(!t.is_dark());
    assert_eq!(GithubLight::MODE, ThemeMode::Light);
    assert_eq!(GithubLight::NAME, "Github Light");
    assert_eq!(GithubLight::tokens().mode, ThemeMode::Light);
}

#[test]
fn dark_mode_identity() {
    let t = tokens(ThemeMode::Dark);
    assert_eq!(t.mode, ThemeMode::Dark);
    assert_eq!(t.name, "Night Dark");
    assert!(t.is_dark());
    assert_eq!(NightDark::MODE, ThemeMode::Dark);
    assert_eq!(NightDark::NAME, "Night Dark");
    assert_eq!(NightDark::tokens().mode, ThemeMode::Dark);
}

#[test]
fn theme_mode_helpers() {
    assert_eq!(ThemeMode::default(), ThemeMode::Light);
    assert_eq!(
        ThemeMode::ALL,
        [ThemeMode::Light, ThemeMode::Dark],
        "menu order must be Light then Dark"
    );
    assert_eq!(ThemeMode::Light.id(), "github-light");
    assert_eq!(ThemeMode::Dark.id(), "night-dark");
    assert_eq!(ThemeMode::Light.label(), "Github Light");
    assert_eq!(ThemeMode::Dark.label(), "Night Dark");
    assert!(!ThemeMode::Light.is_dark());
    assert!(ThemeMode::Dark.is_dark());
    assert_eq!(ThemeMode::Light.toggled(), ThemeMode::Dark);
    assert_eq!(ThemeMode::Dark.toggled(), ThemeMode::Light);
    for mode in ALL_MODES {
        assert_eq!(mode.toggled().toggled(), mode);
    }
}

#[test]
fn for_mode_dispatches_to_palettes() {
    for mode in ALL_MODES {
        let host = ThemeTokens::for_mode(mode);
        assert_eq!(
            host,
            ThemeTokens::for_mode_on(mode, FontPlatform::current()),
            "for_mode must use the host font platform"
        );
        assert_eq!(host, ThemeTokens::from(mode));
        let expected = match mode {
            ThemeMode::Light => GithubLight::tokens(),
            ThemeMode::Dark => NightDark::tokens(),
        };
        assert_eq!(host, expected);
        assert_eq!(host.mode, mode);
    }
}

// ---------------------------------------------------------------------------
// Platform font stacks & typography
// ---------------------------------------------------------------------------

#[test]
fn macos_font_stack_matches_architecture() {
    let t = TypographyTokens::for_platform(FontPlatform::MacOs);
    assert_eq!(t.ui_font, "-apple-system");
    assert_eq!(t.ui_fallback_font, "PingFang SC");
    assert_eq!(t.mono_font, "SF Mono");
    assert_eq!(t.mono_fallback_font, "Menlo");
    assert_eq!(t.ui_font_stack(), ["-apple-system", "PingFang SC"]);
    assert_eq!(t.mono_font_stack(), ["SF Mono", "Menlo"]);
}

#[test]
fn windows_font_stack_matches_architecture() {
    let t = TypographyTokens::for_platform(FontPlatform::Windows);
    assert_eq!(t.ui_font, "Segoe UI");
    assert_eq!(t.ui_fallback_font, "Microsoft YaHei UI");
    assert_eq!(t.mono_font, "Cascadia Mono");
    assert_eq!(t.mono_fallback_font, "Consolas");
    assert_eq!(t.ui_font_stack(), ["Segoe UI", "Microsoft YaHei UI"]);
    assert_eq!(t.mono_font_stack(), ["Cascadia Mono", "Consolas"]);
}

#[test]
fn linux_font_stack_is_usable() {
    let t = TypographyTokens::for_platform(FontPlatform::Linux);
    for name in [
        t.ui_font,
        t.ui_fallback_font,
        t.mono_font,
        t.mono_fallback_font,
    ] {
        assert!(
            !name.trim().is_empty(),
            "Linux font family must not be empty"
        );
    }
    assert_ne!(t.ui_font, t.mono_font);
    assert_ne!(t.ui_font, t.ui_fallback_font);
}

#[test]
fn theme_tokens_apply_requested_platform_fonts() {
    for mode in ALL_MODES {
        for platform in ALL_PLATFORMS {
            let t = ThemeTokens::for_mode_on(mode, platform);
            assert_eq!(t.typography, TypographyTokens::for_platform(platform));
            assert_eq!(t.typography.platform, platform);
            assert_eq!(t.typography.ui_font_stack()[0], t.typography.ui_font);
            assert_eq!(t.spacing, SpacingTokens::default());
        }
    }
    let mac = ThemeTokens::for_mode_on(ThemeMode::Light, FontPlatform::MacOs);
    let win = ThemeTokens::for_mode_on(ThemeMode::Light, FontPlatform::Windows);
    assert_ne!(mac.typography.ui_font, win.typography.ui_font);
    assert_ne!(mac.typography.mono_font, win.typography.mono_font);
    assert_eq!(mac.spacing, win.spacing);
}

#[test]
fn typography_heading_scale_is_strictly_descending() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let sizes = t.typography.heading_sizes();
        assert_eq!(
            sizes,
            [
                t.typography.font_size_h1,
                t.typography.font_size_h2,
                t.typography.font_size_h3,
                t.typography.font_size_h4,
                t.typography.font_size_h5,
                t.typography.font_size_h6,
            ]
        );
        for pair in sizes.windows(2) {
            assert!(
                pair[0] > pair[1],
                "{mode:?} heading sizes must strictly descend, got {sizes:?}"
            );
        }
        assert!(sizes.iter().all(|size| *size > 0.0));
    }
}

#[test]
fn typography_base_sizes_are_ordered() {
    for mode in ALL_MODES {
        let ty = tokens(mode).typography;
        assert_eq!(ty.font_size_body, 16.0);
        assert!(ty.font_size_caption < ty.font_size_ui);
        assert!(ty.font_size_ui < ty.font_size_body_sm);
        assert!(ty.font_size_body_sm <= ty.font_size_code);
        assert!(ty.font_size_code < ty.font_size_body);
        assert!(ty.font_size_h1 > ty.font_size_body);
        assert!(ty.font_size_h6 >= ty.font_size_ui);
    }
}

#[test]
fn typography_line_heights_and_weights_are_valid() {
    for mode in ALL_MODES {
        let ty = tokens(mode).typography;
        for line_height in [
            ty.line_height_ui,
            ty.line_height_body,
            ty.line_height_heading,
            ty.line_height_code,
        ] {
            assert!(
                (1.0..=2.0).contains(&line_height),
                "{mode:?} line height {line_height} must be a sane multiplier"
            );
        }
        assert_eq!(ty.font_weight_regular, 400);
        assert_eq!(ty.font_weight_medium, 500);
        assert_eq!(ty.font_weight_semibold, 600);
        assert_eq!(ty.font_weight_bold, 700);
        assert!(ty.font_weight_regular < ty.font_weight_medium);
        assert!(ty.font_weight_medium < ty.font_weight_semibold);
        assert!(ty.font_weight_semibold < ty.font_weight_bold);
        for weight in [
            ty.font_weight_regular,
            ty.font_weight_medium,
            ty.font_weight_semibold,
            ty.font_weight_bold,
        ] {
            assert!((100..=900).contains(&weight) && weight % 100 == 0);
        }
        assert!(ty.letter_spacing_heading < ty.letter_spacing_body);
    }
}

#[test]
fn typography_is_equal_across_modes_for_each_platform() {
    for platform in ALL_PLATFORMS {
        let light = ThemeTokens::for_mode_on(ThemeMode::Light, platform);
        let dark = ThemeTokens::for_mode_on(ThemeMode::Dark, platform);
        assert_eq!(light.typography, dark.typography);
        assert_eq!(light.spacing, dark.spacing);
    }
}

#[test]
fn spacing_scale_is_ordered() {
    let s = SpacingTokens::new();
    assert_eq!(s.unit, 4.0);
    assert_eq!(s.xxs, 2.0);
    assert_eq!(s.xs, 4.0);
    assert_eq!(s.sm, 8.0);
    assert_eq!(s.md, 12.0);
    assert_eq!(s.lg, 16.0);
    assert_eq!(s.xl, 24.0);
    assert_eq!(s.xxl, 32.0);
    assert_eq!(s.xxxl, 48.0);
    let steps = [s.xs, s.sm, s.md, s.lg, s.xl, s.xxl, s.xxxl];
    for pair in steps.windows(2) {
        assert!(pair[0] < pair[1], "spacing scale must increase: {steps:?}");
    }
    assert_eq!(s.unit, s.xs);
    assert!(s.xxs < s.xs);
    assert!((s.sm / s.unit - 2.0).abs() < f32::EPSILON);
    assert!((s.xxxl / s.unit - 12.0).abs() < f32::EPSILON);
}

#[test]
fn spacing_layout_tokens_are_positive() {
    let s = SpacingTokens::new();
    let positive = [
        s.editor_padding_x,
        s.editor_padding_y,
        s.content_max_width,
        s.paragraph_gap,
        s.heading_gap_top,
        s.heading_gap_bottom,
        s.list_indent,
        s.list_item_gap,
        s.blockquote_padding_x,
        s.blockquote_padding_y,
        s.code_block_padding_x,
        s.code_block_padding_y,
        s.inline_code_padding_x,
        s.inline_code_padding_y,
        s.table_cell_padding_x,
        s.table_cell_padding_y,
        s.titlebar_height,
        s.statusbar_height,
        s.scrollbar_width,
        s.focus_ring_offset,
    ];
    assert!(positive.iter().all(|value| *value > 0.0));
    assert_eq!(s.editor_padding_x, 48.0);
    assert_eq!(s.editor_padding_y, 32.0);
    assert_eq!(s.content_max_width, 860.0);
    assert_eq!(s.titlebar_height, 40.0);
    assert_eq!(s.statusbar_height, 28.0);
    assert_eq!(s.scrollbar_width, 10.0);
    assert_eq!(s.focus_ring_offset, 2.0);
    assert!(s.titlebar_height > s.statusbar_height);
    assert!(s.heading_gap_top >= s.heading_gap_bottom);
    assert!(s.list_indent >= s.lg);
    assert!(s.editor_padding_x > s.editor_padding_y);
}

#[test]
fn spacing_is_identical_across_modes_and_platforms() {
    assert_eq!(SpacingTokens::default(), SpacingTokens::new());
    for platform in ALL_PLATFORMS {
        for mode in ALL_MODES {
            let t = ThemeTokens::for_mode_on(mode, platform);
            assert_eq!(t.spacing, SpacingTokens::new());
        }
    }
}

// ---------------------------------------------------------------------------
// Global visual invariants
// ---------------------------------------------------------------------------

#[test]
fn global_visual_invariants_are_locked() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        assert_eq!(t.border_width, 1.0, "{mode:?} border width");
        assert_eq!(t.focus_ring_width, 2.0, "{mode:?} focus ring width");
        assert_eq!(t.radius_control, 6.0, "{mode:?} control radius");
        assert_eq!(t.radius_panel, 8.0, "{mode:?} panel radius");
        assert_eq!(t.focus_dim_opacity, 0.35, "{mode:?} focus dim opacity");
        assert!(t.focus_ring_width > t.border_width);
        assert!(t.radius_control < t.radius_panel);
        assert!((0.0..1.0).contains(&t.focus_dim_opacity));
        assert_opaque(t.focus_ring, "focus_ring");
        assert_opaque(t.border, "border");
    }
}

#[test]
fn global_visual_invariants_match_exported_constants() {
    assert_eq!(BORDER_WIDTH, 1.0);
    assert_eq!(FOCUS_RING_WIDTH, 2.0);
    assert_eq!(RADIUS_CONTROL, 6.0);
    assert_eq!(RADIUS_PANEL, 8.0);
    assert_eq!(FOCUS_DIM_OPACITY, 0.35);
    let light = tokens(ThemeMode::Light);
    let dark = tokens(ThemeMode::Dark);
    assert_eq!(light.border_width, dark.border_width);
    assert_eq!(light.focus_ring_width, dark.focus_ring_width);
    assert_eq!(light.radius_control, dark.radius_control);
    assert_eq!(light.radius_panel, dark.radius_panel);
    assert_eq!(light.focus_dim_opacity, dark.focus_dim_opacity);
    assert_eq!(light.border_width, BORDER_WIDTH);
    assert_eq!(light.focus_ring_width, FOCUS_RING_WIDTH);
    assert_eq!(light.radius_control, RADIUS_CONTROL);
    assert_eq!(light.radius_panel, RADIUS_PANEL);
    assert_eq!(light.focus_dim_opacity, FOCUS_DIM_OPACITY);
}

// ---------------------------------------------------------------------------
// WCAG contrast (thresholds shared by both palettes)
// ---------------------------------------------------------------------------

#[test]
fn focus_ring_contrast_meets_ui_threshold() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let surfaces = [
            ("bg", t.bg),
            ("bg_secondary", t.bg_secondary),
            ("bg_elevated", t.bg_elevated),
            ("titlebar_bg", t.titlebar_bg),
            ("statusbar_bg", t.statusbar_bg),
        ];
        for (name, surface) in surfaces {
            assert_contrast(
                t.focus_ring,
                surface,
                3.0,
                &format!("{mode:?} focus_ring on {name}"),
            );
        }
    }
}

#[test]
fn body_text_contrast_is_strong() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let surfaces = [
            ("bg", t.bg),
            ("bg_secondary", t.bg_secondary),
            ("bg_elevated", t.bg_elevated),
            ("bg_inset", t.bg_inset),
            ("titlebar_bg", t.titlebar_bg),
            ("statusbar_bg", t.statusbar_bg),
        ];
        for (name, surface) in surfaces {
            assert_contrast(
                t.text_primary,
                surface,
                7.0,
                &format!("{mode:?} text_primary on {name}"),
            );
        }
    }
}

#[test]
fn secondary_and_tertiary_text_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let surfaces = [
            ("bg", t.bg),
            ("bg_secondary", t.bg_secondary),
            ("bg_elevated", t.bg_elevated),
            ("titlebar_bg", t.titlebar_bg),
            ("statusbar_bg", t.statusbar_bg),
        ];
        for (name, surface) in surfaces {
            assert_contrast(
                t.text_secondary,
                surface,
                4.5,
                &format!("{mode:?} text_secondary on {name}"),
            );
        }
        assert_contrast(
            t.text_tertiary,
            t.bg,
            4.5,
            &format!("{mode:?} text_tertiary on bg"),
        );
        assert_contrast(
            t.text_tertiary,
            t.bg_secondary,
            4.5,
            &format!("{mode:?} text_tertiary on bg_secondary"),
        );
        assert_opaque(t.text_disabled, "text_disabled");
        assert_ne!(t.text_disabled, t.text_tertiary);
        assert_opaque(t.caret, "caret");
        assert_contrast(t.caret, t.bg, 7.0, &format!("{mode:?} caret on bg"));
    }
}

#[test]
fn accent_link_and_chip_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        assert_contrast(t.accent, t.bg, 4.5, &format!("{mode:?} accent on bg"));
        assert_contrast(
            t.accent,
            t.bg_secondary,
            4.5,
            &format!("{mode:?} accent on bg_secondary"),
        );
        assert_contrast(
            t.accent,
            t.bg_elevated,
            4.5,
            &format!("{mode:?} accent on bg_elevated"),
        );
        assert_contrast(
            t.accent_hover,
            t.bg,
            4.5,
            &format!("{mode:?} accent_hover on bg"),
        );
        assert_contrast(t.link, t.bg, 4.5, &format!("{mode:?} link on bg"));
        assert_contrast(
            t.link_hover,
            t.bg,
            4.5,
            &format!("{mode:?} link_hover on bg"),
        );
        assert_contrast(
            t.text_on_accent,
            t.accent,
            4.5,
            &format!("{mode:?} text_on_accent on accent"),
        );
        assert_contrast(
            t.mode_chip_text,
            t.mode_chip_bg,
            4.5,
            &format!("{mode:?} mode_chip_text on mode_chip_bg"),
        );
        assert_opaque(t.accent, "accent");
        assert_opaque(t.accent_hover, "accent_hover");
        assert_opaque(t.accent_subtle, "accent_subtle");
        assert_opaque(t.mode_chip_bg, "mode_chip_bg");
        assert_opaque(t.mode_chip_text, "mode_chip_text");
    }
}

#[test]
fn selection_and_surface_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        assert_contrast(
            t.selection_text,
            t.selection_bg,
            4.5,
            &format!("{mode:?} selection_text on selection_bg"),
        );
        assert_contrast(
            t.text_primary,
            t.bg_selected,
            4.5,
            &format!("{mode:?} text_primary on bg_selected"),
        );
        assert_contrast(
            t.text_primary,
            t.bg_hover,
            4.5,
            &format!("{mode:?} text_primary on bg_hover"),
        );
        assert_opaque(t.selection_bg, "selection_bg");
        assert_opaque(t.selection_text, "selection_text");
        assert_opaque(t.bg_selected, "bg_selected");
        assert_ne!(t.selection_bg, t.bg);
    }
}

#[test]
fn markdown_inline_syntax_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let on_canvas = [
            ("syntax_marker", t.syntax_marker),
            ("syntax_heading", t.syntax_heading),
            ("syntax_strong", t.syntax_strong),
            ("syntax_emphasis", t.syntax_emphasis),
            ("syntax_strikethrough", t.syntax_strikethrough),
            ("syntax_link", t.syntax_link),
            ("syntax_link_url", t.syntax_link_url),
            ("syntax_quote", t.syntax_quote),
            ("syntax_list_marker", t.syntax_list_marker),
            ("syntax_task_done", t.syntax_task_done),
            ("syntax_task_todo", t.syntax_task_todo),
        ];
        for (name, color) in on_canvas {
            assert_opaque(color, name);
            assert_contrast(color, t.bg, 4.5, &format!("{mode:?} {name} on bg"));
        }
        assert_contrast(
            t.syntax_quote,
            t.syntax_quote_bg,
            4.5,
            &format!("{mode:?} syntax_quote on syntax_quote_bg"),
        );
        // The weak marker color must be visibly distinct from body text.
        assert_ne!(t.syntax_marker, t.text_primary);
    }
}

#[test]
fn markdown_block_tokens_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        assert_contrast(
            t.syntax_code,
            t.syntax_code_bg,
            4.5,
            &format!("{mode:?} syntax_code on syntax_code_bg"),
        );
        assert_contrast(
            t.syntax_code,
            t.syntax_code_block_bg,
            4.5,
            &format!("{mode:?} syntax_code on syntax_code_block_bg"),
        );
        assert_contrast(
            t.text_primary,
            t.table_header_bg,
            4.5,
            &format!("{mode:?} text_primary on table_header_bg"),
        );
        assert_contrast(
            t.text_primary,
            t.table_stripe_bg,
            4.5,
            &format!("{mode:?} text_primary on table_stripe_bg"),
        );
        for (name, color) in [
            ("syntax_code_bg", t.syntax_code_bg),
            ("syntax_code_block_bg", t.syntax_code_block_bg),
            ("syntax_code_block_border", t.syntax_code_block_border),
            ("syntax_quote_border", t.syntax_quote_border),
            ("syntax_quote_bg", t.syntax_quote_bg),
            ("syntax_hr", t.syntax_hr),
            ("table_border", t.table_border),
            ("table_header_bg", t.table_header_bg),
            ("table_stripe_bg", t.table_stripe_bg),
        ] {
            assert_opaque(color, name);
        }
        assert_ne!(t.syntax_code_block_border, t.syntax_code_block_bg);
    }
}

#[test]
fn code_highlight_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let code_tokens = [
            ("syntax_comment", t.syntax_comment),
            ("syntax_keyword", t.syntax_keyword),
            ("syntax_string", t.syntax_string),
            ("syntax_number", t.syntax_number),
            ("syntax_function", t.syntax_function),
            ("syntax_type", t.syntax_type),
            ("syntax_variable", t.syntax_variable),
            ("syntax_operator", t.syntax_operator),
            ("syntax_punctuation", t.syntax_punctuation),
            ("syntax_error", t.syntax_error),
        ];
        for (name, color) in code_tokens {
            assert_opaque(color, name);
            assert_contrast(
                color,
                t.syntax_code_block_bg,
                4.5,
                &format!("{mode:?} {name} on syntax_code_block_bg"),
            );
            assert_contrast(color, t.bg, 3.0, &format!("{mode:?} {name} on bg"));
        }
    }
}

#[test]
fn status_colors_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        for (name, color) in [
            ("success", t.success),
            ("warning", t.warning),
            ("danger", t.danger),
            ("info", t.info),
        ] {
            assert_opaque(color, name);
            assert_contrast(color, t.bg, 4.5, &format!("{mode:?} {name} on bg"));
        }
        assert_opaque(t.dirty_indicator, "dirty_indicator");
        assert_contrast(
            t.dirty_indicator,
            t.bg_secondary,
            3.0,
            &format!("{mode:?} dirty_indicator on bg_secondary"),
        );
        assert_contrast(
            t.dirty_indicator,
            t.bg,
            3.0,
            &format!("{mode:?} dirty_indicator on bg"),
        );
    }
}

#[test]
fn search_highlight_contrast() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        assert_opaque(t.search_match_bg, "search_match_bg");
        assert_opaque(t.search_match_active_bg, "search_match_active_bg");
        assert_contrast(
            t.text_primary,
            t.search_match_bg,
            4.5,
            &format!("{mode:?} text_primary on search_match_bg"),
        );
        assert_contrast(
            t.text_primary,
            t.search_match_active_bg,
            4.5,
            &format!("{mode:?} text_primary on search_match_active_bg"),
        );
        assert_ne!(t.search_match_bg, t.bg);
        assert_ne!(t.search_match_active_bg, t.search_match_bg);
    }
}

// ---------------------------------------------------------------------------
// Palette anchors & integrity
// ---------------------------------------------------------------------------

#[test]
fn light_palette_locks_github_anchors() {
    let t = tokens(ThemeMode::Light);
    assert_eq!(t.bg, Color::rgb(0xffffff));
    assert_eq!(t.text_primary, Color::rgb(0x1f2328));
    assert_eq!(t.accent, Color::rgb(0x0969da));
    assert_eq!(t.focus_ring, t.accent);
    assert_eq!(t.syntax_marker, Color::rgb(0x59636e));
    assert_eq!(t.syntax_code_block_bg, Color::rgb(0xf6f8fa));
    assert_eq!(t.border, Color::rgb(0xd0d7de));
    assert_eq!(t.selection_bg, Color::rgb(0xb6d7ff));
}

#[test]
fn dark_palette_locks_night_anchors() {
    let t = tokens(ThemeMode::Dark);
    assert_eq!(t.bg, Color::rgb(0x363b40));
    assert_eq!(t.text_primary, Color::rgb(0xe1e5ea));
    assert_eq!(t.accent, Color::rgb(0x6cb6ff));
    assert_eq!(t.focus_ring, t.accent);
    assert_eq!(t.syntax_marker, Color::rgb(0xa3adb9));
    assert_eq!(t.syntax_code_block_bg, Color::rgb(0x262a2f));
    assert_eq!(t.border, Color::rgb(0x4a5159));
    assert_eq!(t.selection_bg, Color::rgb(0x264f78));
}

#[test]
fn palettes_are_visually_distinct() {
    let light = tokens(ThemeMode::Light);
    let dark = tokens(ThemeMode::Dark);
    assert_ne!(light.bg, dark.bg);
    assert_ne!(light.text_primary, dark.text_primary);
    assert_ne!(light.accent, dark.accent);
    assert_ne!(light.syntax_code_block_bg, dark.syntax_code_block_bg);
    assert_ne!(light.name, dark.name);
    assert!(light.bg.relative_luminance() > dark.bg.relative_luminance());
    assert!(!light.is_dark());
    assert!(dark.is_dark());
}

#[test]
fn semantic_colors_are_opaque_except_overlay() {
    for mode in ALL_MODES {
        let t = tokens(mode);
        let colors = all_palette_colors(&t);
        assert_eq!(colors.len(), 72, "update the palette coverage list");
        for (name, color) in colors {
            if name == "overlay" {
                assert!(!color.is_opaque(), "{mode:?} overlay must be translucent");
                assert!(
                    color.a > 0,
                    "{mode:?} overlay must not be fully transparent"
                );
            } else {
                assert!(
                    color.is_opaque(),
                    "{mode:?} token {name} must be opaque, got {color}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Color primitives
// ---------------------------------------------------------------------------

#[test]
fn color_hex_roundtrip_and_display() {
    let color = Color::rgb(0x1f2328);
    assert_eq!(color.to_hex(), "#1f2328");
    assert_eq!(format!("{color}"), "#1f2328");
    assert_eq!(color.hex_rgb(), 0x1f2328);
    assert_eq!(Color::rgb(0xffffff).to_hex(), "#ffffff");
    assert_eq!(Color::rgb(0x000000).to_hex(), "#000000");
    assert_eq!(color.r, 0x1f);
    assert_eq!(color.g, 0x23);
    assert_eq!(color.b, 0x28);
    assert_eq!(color.a, 0xff);

    let translucent = Color::rgba(0x12, 0x34, 0x56, 0x80);
    assert_eq!(translucent.to_hex(), "#12345680");
    assert_eq!(translucent.hex_rgb(), 0x123456);
    assert_eq!(translucent.with_alpha(0xff), Color::rgb(0x123456));
    assert_eq!(translucent.r, 0x12);
    assert_eq!(translucent.g, 0x34);
    assert_eq!(translucent.b, 0x56);
    assert_eq!(translucent.a, 0x80);
}

#[test]
fn color_alpha_and_rgba_conversion() {
    let color = Color::rgba(255, 0, 128, 64);
    let [r, g, b, a] = color.to_rgba_f32();
    assert!((r - 1.0).abs() < 1e-6);
    assert!(g.abs() < 1e-6);
    assert!((b - 128.0 / 255.0).abs() < 1e-6);
    assert!((a - 64.0 / 255.0).abs() < 1e-6);
    assert!(!color.is_opaque());
    assert!(Color::rgba(0, 0, 0, 255).is_opaque());
    assert_eq!([1.0, 1.0, 1.0, 1.0], Color::rgb(0xffffff).to_rgba_f32());
    assert_eq!([0.0, 0.0, 0.0, 0.0], Color::rgba(0, 0, 0, 0).to_rgba_f32());
}

#[test]
fn contrast_ratio_known_values() {
    let white = Color::rgb(0xffffff);
    let black = Color::rgb(0x000000);
    let max = white.contrast_ratio(black);
    assert!((max - 21.0).abs() < 1e-6, "white/black contrast was {max}");
    assert!((black.contrast_ratio(white) - max).abs() < 1e-9);
    assert!((white.contrast_ratio(white) - 1.0).abs() < 1e-9);
    assert!((black.contrast_ratio(black) - 1.0).abs() < 1e-9);
    let light = tokens(ThemeMode::Light);
    assert!(light.text_primary.contrast_ratio(light.bg) >= 14.0);
}
