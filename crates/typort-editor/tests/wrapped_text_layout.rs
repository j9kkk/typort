//! Pure-logic tests for soft-wrapped layout: wrap width accounting, visual
//! line byte/coordinate mapping, CJK/URL wrap boundaries, row heights and
//! decorated text runs (IME marked underline included).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    NoopTextSystem, SharedString, TextRun, TextSystem, WindowTextSystem, WrappedLine, black, font,
    point, px,
};
use typort_editor::wrapped_text::build_text_runs;
use typort_editor::{
    CodeBlockHeader, RowDecorations, RowVisual, VisualLine, VisualSpan, WrappedTextLine,
    text_wrap_width, visual_line_for_offset, visual_segments, wrapped_row_height,
    wrapped_visual_ranges,
};
use typort_theme::{Color, ThemeMode, ThemeTokens};

fn theme() -> ThemeTokens {
    ThemeTokens::for_mode(ThemeMode::Light)
}

fn text_system() -> WindowTextSystem {
    WindowTextSystem::new(Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new()))))
}

fn single_run(len: usize) -> Vec<TextRun> {
    vec![TextRun {
        len,
        font: font("Test"),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }]
}

fn shape(text: &str, font_size: f32, wrap_width: f32) -> WrappedLine {
    let ts = text_system();
    let mut lines = ts
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &single_run(text.len()),
            Some(px(wrap_width)),
            None,
        )
        .unwrap();
    assert_eq!(
        lines.len(),
        1,
        "single logical line must stay one WrappedLine"
    );
    lines.drain(..).next().unwrap()
}

fn geometry(
    wrapped: WrappedLine,
    display_range: std::ops::Range<usize>,
    line_height: f32,
) -> WrappedTextLine {
    WrappedTextLine {
        origin: point(px(0.0), px(0.0)),
        line_height: px(line_height),
        display_range,
        wrapped: Rc::new(wrapped),
    }
}

#[test]
fn text_wrap_width_subtracts_padding_border_and_gutter_and_clamps() {
    let theme = theme();
    // Live paragraph: row width minus horizontal padding and both borders.
    assert_eq!(text_wrap_width(900.0, 16.0, 16.0, 1.0, 0.0), 866.0);
    // Quote block: left padding already includes its bar width.
    let quote_padding = theme.spacing.blockquote_padding_x;
    assert_eq!(
        text_wrap_width(900.0, quote_padding, 16.0, 1.0, 0.0),
        900.0 - quote_padding - 16.0 - 2.0
    );
    // Source row: total editor width minus canvas padding and gutter.
    assert_eq!(text_wrap_width(900.0, 0.0, 0.0, 0.0, 42.0), 858.0);
    // Squeezed rows clamp to a positive minimum instead of zero.
    assert_eq!(text_wrap_width(10.0, 16.0, 16.0, 1.0, 0.0), 1.0);
}

#[test]
fn empty_line_shapes_one_empty_visual_range() {
    let wrapped = shape("", 10.0, 60.0);
    let ranges = wrapped_visual_ranges(&wrapped);
    assert_eq!(ranges, vec![0..0]);
    let line = geometry(wrapped, 0..0, 12.0);
    assert_eq!(line.visual_line_count(), 1);
    assert_eq!(line.height(), px(12.0));
    assert_eq!(line.position_for_local_index(0), point(px(0.0), px(0.0)));
    assert_eq!(line.closest_local_index(point(px(0.0), px(0.0))), 0);
    assert!(line.rects_for_range(0..0).is_empty());
}

#[test]
fn visual_offset_and_segment_mapping_splits_ranges_across_lines() {
    let ranges = vec![0..10, 10..18, 18..30];
    assert_eq!(visual_line_for_offset(&ranges, 0), 0);
    assert_eq!(visual_line_for_offset(&ranges, 9), 0);
    // Offset at a soft-wrap boundary belongs to the next visual line.
    assert_eq!(visual_line_for_offset(&ranges, 10), 1);
    assert_eq!(visual_line_for_offset(&ranges, 18), 2);
    assert_eq!(visual_line_for_offset(&ranges, 30), 2);
    assert_eq!(visual_line_for_offset(&[], 5), 0);

    assert!(visual_segments(&ranges, 4..4).is_empty());
    assert!(visual_segments(&ranges, 12..12).is_empty());
    assert_eq!(
        visual_segments(&ranges, 4..14),
        vec![(0, 4..10), (1, 10..14)]
    );
    assert_eq!(
        visual_segments(&ranges, 0..30),
        vec![(0, 0..10), (1, 10..18), (2, 18..30)]
    );
    // Ranges extending past the text are clamped to the last visual line.
    assert_eq!(visual_segments(&ranges, 25..99), vec![(2, 25..30)]);
}

#[test]
fn long_unbroken_url_hard_wraps_at_width_without_overflow() {
    let url = "https://example.com/aaaaaaaaaa/bbbbbbbbbb/cccccccccc/dddddddd";
    // NoopTextSystem advance is 0.6em per BMP char: font 10 => 6px/char.
    // Wrap width 60px holds exactly 10 characters.
    let wrapped = shape(url, 10.0, 60.0);
    let ranges = wrapped_visual_ranges(&wrapped);
    assert!(ranges.len() >= 2, "url must hard-wrap: {ranges:?}");
    assert_eq!(ranges.first().unwrap().start, 0);
    assert_eq!(ranges.last().unwrap().end, url.len());
    for range in &ranges {
        assert!(range.end > range.start, "empty visual range: {ranges:?}");
        assert!(
            range.len() <= 10,
            "visual line {range:?} exceeds 10 chars at 60px"
        );
    }
    for pair in ranges.windows(2) {
        assert_eq!(pair[0].end, pair[1].start);
    }

    let text = geometry(wrapped, 0..url.len(), 12.0);
    assert_eq!(text.visual_line_count(), ranges.len());
    assert_eq!(text.position_for_local_index(0), point(px(0.0), px(0.0)));
    // The shaper breaks the URL at the `https://` boundary (byte 8) and then
    // hard-wraps the long unbroken path at the 10-char width.
    let boundary = ranges[1].start;
    assert_eq!(boundary, 8, "url wraps after https:// first: {ranges:?}");
    assert_eq!(
        text.position_for_local_index(boundary),
        point(px(0.0), px(12.0))
    );
    let end_pos = text.position_for_local_index(url.len());
    assert_eq!(end_pos.y, px(12.0 * (ranges.len() - 1) as f32));
    assert!(end_pos.x >= px(0.0) && end_pos.x <= px(60.0));

    // A range spanning a wrap boundary produces one clipped rect per line.
    let rects = text.rects_for_range(boundary - 2..boundary + 4);
    assert_eq!(rects.len(), 2, "rects: {rects:?}");
    assert_eq!(rects[0].origin.y, px(0.0));
    assert_eq!(rects[1].origin.y, px(12.0));
    assert_eq!(rects[1].origin.x, px(0.0));
    assert!(rects.iter().all(|rect| rect.size.width > px(0.0)));
    assert!(
        rects
            .iter()
            .all(|rect| rect.origin.x + rect.size.width <= px(60.0)),
        "rect extends past wrap width: {rects:?}"
    );

    // Hit-testing maps points inside each visual line back to its bytes.
    let first_line = text.closest_local_index(point(px(2.0), px(1.0)));
    assert!(
        (0..ranges[0].end).contains(&first_line),
        "point on line 0 mapped to {first_line}"
    );
    let second_line = text.closest_local_index(point(px(30.0), px(13.0)));
    assert!(
        (ranges[1].start..ranges[1].end).contains(&second_line),
        "point on line 1 mapped to {second_line}"
    );
    let bottom = text.closest_local_index(point(px(999.0), px(9_999.0)));
    assert!(bottom <= url.len());
    let above = text.closest_local_index(point(px(-50.0), px(-50.0)));
    assert!(above <= url.len());
}

#[test]
fn cjk_and_mixed_text_wrap_between_characters() {
    let text = "这是一段需要自动换行的中英文Mixed混排文本";
    let wrapped = shape(text, 10.0, 48.0);
    let ranges = wrapped_visual_ranges(&wrapped);
    assert!(ranges.len() >= 3, "cjk must wrap: {ranges:?}");
    for range in &ranges {
        assert!(range.end > range.start);
        assert!(range.end <= text.len());
        // Every visual line must end on a UTF-8 char boundary.
        assert!(text.is_char_boundary(range.start));
        assert!(text.is_char_boundary(range.end));
        assert!(
            range.len() <= 24,
            "visual line {range:?} exceeds 8 CJK chars at 48px"
        );
    }
    assert_eq!(ranges.first().unwrap().start, 0);
    assert_eq!(ranges.last().unwrap().end, text.len());
    for pair in ranges.windows(2) {
        assert_eq!(pair[0].end, pair[1].start);
    }

    let line = geometry(wrapped, 0..text.len(), 12.0);
    // The caret at the start of the second visual line sits at x=0.
    let second_start = ranges[1].start;
    assert_eq!(
        line.position_for_local_index(second_start),
        point(px(0.0), px(12.0))
    );
    // A selection crossing a soft-wrap boundary is split in two.
    let rects = line.rects_for_range(second_start - 3..second_start + 3);
    assert_eq!(rects.len(), 2, "rects: {rects:?}");
    assert_eq!(rects[0].origin.y, px(0.0));
    assert_eq!(rects[1].origin.y, px(12.0));
    assert!(rects.iter().all(|rect| rect.size.width > px(0.0)));
}

#[test]
fn narrower_width_reflows_same_text_into_more_visual_lines() {
    let text = "0123456789abcdefghijklmnopqrstuvwxyz012";
    let wide = shape(text, 10.0, 240.0);
    let narrow = shape(text, 10.0, 120.0);
    let wide_ranges = wrapped_visual_ranges(&wide);
    let narrow_ranges = wrapped_visual_ranges(&narrow);
    assert_eq!(wide_ranges.len(), 1);
    assert!(
        narrow_ranges.len() >= 2,
        "expected reflow: {narrow_ranges:?}"
    );
    assert_eq!(narrow_ranges[0].len(), 20);
    assert_eq!(narrow_ranges.last().unwrap().end, text.len());
}

fn plain_span(range: std::ops::Range<usize>, theme: &ThemeTokens) -> VisualSpan {
    VisualSpan {
        range,
        color: theme.text_primary,
        weight: theme.typography.font_weight_regular,
        italic: false,
        strikethrough: false,
        underline: false,
        background: None,
        mono: true,
    }
}

#[test]
fn row_height_accounts_for_header_and_soft_wrapped_lines() {
    let theme = theme();
    let text = "https://example.com/aaaaaaaaaa/bbbbbbbbbb";
    let wrapped = shape(text, 10.0, 60.0);
    let ranges = wrapped_visual_ranges(&wrapped);
    assert!(ranges.len() >= 2, "url must wrap inside the row");
    let visual = RowVisual {
        lines: vec![VisualLine {
            text: text.to_owned(),
            range: 0..text.len(),
            font_size: 10.0,
            line_height: 1.2,
            spans: vec![plain_span(0..text.len(), &theme)],
        }],
        padding_top: 4.0,
        padding_bottom: 6.0,
        border_width: 1.0,
        ..RowVisual::default()
    };
    let counts = vec![ranges.len()];
    let without_header = wrapped_row_height(&visual, &counts);
    let expected = 4.0 + 6.0 + 2.0 + ranges.len() as f32 * (10.0 * 1.2);
    assert!(
        (without_header - expected).abs() < 0.01,
        "height {without_header} != {expected}"
    );

    let header = CodeBlockHeader::new("bash", &theme);
    let header_height = header.height;
    let mut with_header = visual.clone();
    with_header.code_header = Some(header);
    let total = wrapped_row_height(&with_header, &counts);
    assert!(
        (total - (without_header + header_height)).abs() < 0.01,
        "header must add its full height: {total} vs {}",
        without_header + header_height
    );
    // Body text origin is below the header band (border + header height).
    let body_top = with_header.border_width + header_height + with_header.padding_top;
    assert!(body_top > with_header.border_width + header_height);
}

// ---- Decorated text runs (IME marked underline / theme thickness) ----------

fn visual_line(
    text: &str,
    range: std::ops::Range<usize>,
    theme: &ThemeTokens,
    spans: Vec<VisualSpan>,
) -> VisualLine {
    VisualLine {
        text: text.to_owned(),
        range,
        font_size: theme.typography.font_size_body,
        line_height: theme.typography.line_height_body,
        spans,
    }
}

#[test]
fn ime_underline_is_split_to_marked_range_on_later_line() {
    let theme = theme();
    let visual = visual_line("abcdef", 10..16, &theme, vec![plain_span(0..6, &theme)]);
    // Marked range 12..14 is byte 2..4 of the line ("cd").
    let decorations = RowDecorations {
        marked: Some(12..14),
        ..RowDecorations::default()
    };
    let runs = build_text_runs(&visual, &decorations, &theme);
    assert_eq!(
        runs.iter().map(|run| run.len).sum::<usize>(),
        visual.text.len()
    );
    assert_eq!(runs.len(), 3);
    assert!(runs[0].underline.is_none());
    assert!(runs[1].underline.is_some());
    assert_eq!(runs[1].underline.unwrap().thickness, px(theme.border_width));
    assert!(runs[2].underline.is_none());
    // A marked range on another line does not underline this line.
    let elsewhere = RowDecorations {
        marked: Some(20..22),
        ..RowDecorations::default()
    };
    let plain_runs = build_text_runs(&visual, &elsewhere, &theme);
    assert!(plain_runs.iter().all(|run| run.underline.is_none()));
}

#[test]
fn marked_range_on_earlier_line_does_not_underflow() {
    let theme = theme();
    let visual = visual_line("abcdef", 10..16, &theme, vec![plain_span(0..6, &theme)]);
    // Entire marked range sits before this visual line (earlier row).
    let earlier = RowDecorations {
        marked: Some(2..5),
        ..RowDecorations::default()
    };
    let runs = build_text_runs(&visual, &earlier, &theme);
    assert_eq!(runs.len(), 1);
    assert!(runs[0].underline.is_none());
    assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), 6);

    // Marked range crossing into this line only underlines the overlap.
    let overlap = RowDecorations {
        marked: Some(4..12),
        ..RowDecorations::default()
    };
    let runs = build_text_runs(&visual, &overlap, &theme);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].len, 2);
    assert!(runs[0].underline.is_some());
    assert!(runs[1].underline.is_none());
}

#[test]
fn decoration_thickness_comes_from_theme_border_width() {
    let theme = theme();
    let mut span = plain_span(0..3, &theme);
    span.strikethrough = true;
    span.underline = true;
    let visual = visual_line("abc", 0..3, &theme, vec![span]);
    let runs = build_text_runs(&visual, &RowDecorations::default(), &theme);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].underline.unwrap().thickness, px(theme.border_width));
    assert_eq!(
        runs[0].strikethrough.unwrap().thickness,
        px(theme.border_width)
    );
}

#[test]
fn build_text_runs_snaps_mid_character_spans_to_boundaries() {
    let theme = theme();
    let span = |range: std::ops::Range<usize>, color: Color| VisualSpan {
        range,
        color,
        weight: theme.typography.font_weight_regular,
        italic: false,
        strikethrough: false,
        underline: false,
        background: None,
        mono: false,
    };
    // "中文a": 中 = 0..3, 文 = 3..6, a = 6..7. Spans split inside both CJK
    // characters (0..1 and 1..4) must be snapped back to char boundaries.
    let visual = visual_line(
        "中文a",
        0..7,
        &theme,
        vec![
            span(0..1, theme.syntax_strong),
            span(1..4, theme.text_primary),
            span(4..7, theme.syntax_strong),
        ],
    );
    let runs = build_text_runs(&visual, &RowDecorations::default(), &theme);
    assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), 7);
    let mut offset = 0;
    for run in &runs {
        assert!(run.len > 0);
        assert!(visual.text.is_char_boundary(offset));
        offset += run.len;
        assert!(
            visual.text.is_char_boundary(offset),
            "run boundary {offset} splits a UTF-8 character"
        );
    }
    assert_eq!(offset, visual.text.len());
}

#[test]
fn build_text_runs_falls_back_when_spans_leave_gaps() {
    let theme = theme();
    // Spans that collapse after boundary snapping leave the line uncovered;
    // the builder must fall back to one plain full-line run.
    let visual = visual_line("中文", 0..6, &theme, vec![plain_span(0..1, &theme)]);
    let runs = build_text_runs(&visual, &RowDecorations::default(), &theme);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].len, 6);
}
