//! Integration coverage for soft-wrap width accounting and the code-block
//! info bar contract across Live Preview and Source visuals.

use typort_core::{Selection, parse_document, project_document};
use typort_editor::{
    EditorState, build_block_row_visual, build_code_block_visual, build_source_row_visual,
    row_wrap_width, source_gutter_width, source_text_width, text_wrap_width,
};
use typort_theme::{ThemeMode, ThemeTokens};

fn theme() -> ThemeTokens {
    ThemeTokens::for_mode(ThemeMode::Light)
}

#[test]
fn source_row_gutter_and_wrap_width_account_for_line_numbers() {
    let theme = theme();
    let text = format!("{}\n{}", "x".repeat(300), "second line");
    let state = EditorState::new(&text);
    let visual = build_source_row_visual(&state, 0, &theme);
    let gutter = visual.gutter.as_ref().expect("source gutter");
    assert_eq!(gutter.label, "1");
    let digits = state.buffer().len_lines().max(1).to_string().len();
    assert_eq!(gutter.width, source_gutter_width(digits, &theme));
    assert_eq!(gutter.font_size, theme.typography.font_size_code);
    assert_eq!(
        gutter.line_height,
        theme.typography.font_size_code * theme.typography.line_height_code
    );
    // One logical line, wrapped later against the row width minus the gutter.
    assert_eq!(visual.lines.len(), 1);
    assert_eq!(visual.lines[0].range, 0..300);
    let wrap_width = row_wrap_width(&visual, 900.0);
    assert_eq!(wrap_width, 900.0 - gutter.width);
    assert!(wrap_width < 900.0);
    assert!(
        wrap_width
            <= source_text_width(
                900.0 + 2.0 * theme.spacing.editor_padding_x,
                theme.spacing.editor_padding_x,
                gutter.width
            )
    );
    // Second line shows its own number, and a squeezed row still clamps.
    let second = build_source_row_visual(&state, 1, &theme);
    assert_eq!(second.gutter.as_ref().unwrap().label, "2");
    assert_eq!(row_wrap_width(&second, 10.0), 1.0);
}

#[test]
fn code_block_renders_language_in_separate_header_band() {
    let theme = theme();
    let text = "```rust\nfn main() { let x = 1; }\n```";
    let ast = parse_document(text, 1);
    let projected = project_document(&ast, text, &Selection::collapsed(1000));
    let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
    let header = visual.code_header.as_ref().expect("code header");
    assert_eq!(header.language, "rust");
    assert!(header.height > 0.0);
    assert_eq!(
        header.bottom(visual.border_width),
        visual.border_width + header.height
    );
    // Code body text starts below the header band (never in the same rows).
    let body_top = visual.border_width + header.height + visual.padding_top;
    assert!(body_top > header.bottom(visual.border_width));
    // Wrapping width of the code body subtracts block paddings and borders.
    assert_eq!(
        row_wrap_width(&visual, 600.0),
        600.0 - 2.0 * theme.spacing.code_block_padding_x - 2.0 * theme.border_width
    );
    // build_block_row_visual delegates code fences to the same builder.
    let via_block = build_block_row_visual(&projected[0], &ast.blocks[0], &theme);
    assert_eq!(via_block.code_header.as_ref().unwrap().language, "rust");
    assert_eq!(via_block.lines.len(), visual.lines.len());
    assert_eq!(via_block.padding_top, visual.padding_top);
}

#[test]
fn active_code_block_has_no_header_and_keeps_wrapping_contract() {
    let theme = theme();
    let text = "```bash\ncurl -fsSL https://example.com/install.sh | sh\n```";
    let ast = parse_document(text, 1);
    let projected = project_document(&ast, text, &Selection::collapsed(10));
    assert!(projected[0].reveal_syntax);
    let visual = build_code_block_visual(&projected[0], &ast.blocks[0], &theme);
    assert!(visual.code_header.is_none());
    assert_eq!(visual.lines.len(), 3);
    assert!(row_wrap_width(&visual, 400.0) > 0.0);
}

#[test]
fn text_wrap_width_handles_padding_border_and_gutter() {
    assert_eq!(text_wrap_width(900.0, 16.0, 16.0, 1.0, 0.0), 866.0);
    assert_eq!(text_wrap_width(900.0, 16.0, 16.0, 1.0, 42.0), 824.0);
    assert_eq!(text_wrap_width(10.0, 16.0, 16.0, 1.0, 0.0), 1.0);
}
