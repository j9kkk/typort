use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use typort_core::{
    BlockKind, EditOp, FileDocument, InlineKind, LineEnding, OffsetMap, ProjectedBlock, Selection,
    StyleKind, TextBuffer, document_stats, extract_outline, outline, parse_document, project_block,
    project_document, read_file, save_document, write_file_atomic,
};

fn parse(text: &str) -> typort_core::DocumentAst {
    parse_document(text, 42)
}

fn project_block0(text: &str, selection: Selection) -> ProjectedBlock {
    let ast = parse(text);
    project_block(&ast.blocks[0], text, &selection)
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "typort-core-test-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------------------------------------------------------------------------
// buffer.rs
// ---------------------------------------------------------------------------

#[test]
fn buffer_basic_metadata_and_version() {
    let buffer = TextBuffer::from_str("hello\nworld");
    assert_eq!(buffer.text(), "hello\nworld");
    assert_eq!(buffer.len_bytes(), 11);
    assert_eq!(buffer.len_lines(), 2);
    assert_eq!(buffer.version(), 0);
}

#[test]
fn line_ranges_exclude_line_terminators() {
    let lf = TextBuffer::from_str("ab\ncd\n");
    assert_eq!(lf.len_lines(), 3);
    assert_eq!(lf.line_range(0), 0..2);
    assert_eq!(lf.line_range(1), 3..5);
    assert_eq!(lf.line_range(2), 6..6);

    let crlf = TextBuffer::from_str("ab\r\ncd");
    assert_eq!(crlf.len_lines(), 2);
    assert_eq!(crlf.line_range(0), 0..2);
    assert_eq!(crlf.line_range(1), 4..6);
}

#[test]
fn byte_to_line_maps_offsets_to_zero_based_lines() {
    let buffer = TextBuffer::from_str("one\ntwo\nthree");
    assert_eq!(buffer.byte_to_line(0), 0);
    assert_eq!(buffer.byte_to_line(2), 0);
    assert_eq!(buffer.byte_to_line(4), 1);
    assert_eq!(buffer.byte_to_line(8), 2);
    assert_eq!(buffer.byte_to_line(buffer.len_bytes()), 2);
}

#[test]
fn selection_range_normalizes_direction() {
    let forward = Selection { anchor: 2, head: 5 };
    assert_eq!(forward.range(), 2..5);
    assert!(!forward.is_collapsed());
    let backward = Selection { anchor: 5, head: 2 };
    assert_eq!(backward.range(), 2..5);
    assert!(Selection::collapsed(3).is_collapsed());
}

#[test]
fn utf16_ascii_roundtrip() {
    let buffer = TextBuffer::from_str("abc");
    for offset in 0..=3 {
        assert_eq!(buffer.byte_to_utf16(offset), offset);
        assert_eq!(buffer.utf16_to_byte(offset), offset);
    }
}

#[test]
fn utf16_cjk_mapping() {
    let buffer = TextBuffer::from_str("你好a");
    assert_eq!(buffer.len_bytes(), 7);
    assert_eq!(buffer.byte_to_utf16(0), 0);
    assert_eq!(buffer.byte_to_utf16(3), 1);
    assert_eq!(buffer.byte_to_utf16(6), 2);
    assert_eq!(buffer.byte_to_utf16(7), 3);
    assert_eq!(buffer.utf16_to_byte(0), 0);
    assert_eq!(buffer.utf16_to_byte(1), 3);
    assert_eq!(buffer.utf16_to_byte(2), 6);
    assert_eq!(buffer.utf16_to_byte(3), 7);
}

#[test]
fn utf16_emoji_surrogate_pair_mapping() {
    let buffer = TextBuffer::from_str("a😀b");
    assert_eq!(buffer.len_bytes(), 6);
    assert_eq!(buffer.byte_to_utf16(0), 0);
    assert_eq!(buffer.byte_to_utf16(1), 1);
    assert_eq!(buffer.byte_to_utf16(5), 3);
    assert_eq!(buffer.byte_to_utf16(6), 4);
    assert_eq!(buffer.utf16_to_byte(1), 1);
    // Offset 2 lands inside the surrogate pair and snaps to the char start.
    assert_eq!(buffer.utf16_to_byte(2), 1);
    assert_eq!(buffer.utf16_to_byte(3), 5);
    assert_eq!(buffer.utf16_to_byte(4), 6);
}

#[test]
fn utf16_offsets_clamp_to_document_bounds() {
    let buffer = TextBuffer::from_str("好😀");
    assert_eq!(buffer.byte_to_utf16(999), 3);
    assert_eq!(buffer.utf16_to_byte(999), buffer.len_bytes());
}

#[test]
fn apply_edit_insert_returns_inverse() {
    let mut buffer = TextBuffer::from_str("hello");
    let inverse = buffer.apply_edit(EditOp::insert(5, "!"));
    assert_eq!(buffer.text(), "hello!");
    assert_eq!(buffer.version(), 1);
    assert_eq!(inverse, EditOp::delete(5..6));
    assert_eq!(buffer.selection(), Selection::collapsed(6));
}

#[test]
fn apply_edit_delete_returns_inverse() {
    let mut buffer = TextBuffer::from_str("hello world");
    let inverse = buffer.apply_edit(EditOp::delete(5..11));
    assert_eq!(buffer.text(), "hello");
    assert_eq!(inverse, EditOp::insert(5, " world"));
}

#[test]
fn apply_edit_replace_returns_inverse() {
    let mut buffer = TextBuffer::from_str("hello");
    let inverse = buffer.apply_edit(EditOp::replace(0..5, "hi"));
    assert_eq!(buffer.text(), "hi");
    assert_eq!(inverse, EditOp::replace(0..2, "hello"));
}

#[test]
fn version_is_monotonic_across_edit_undo_redo() {
    let mut buffer = TextBuffer::from_str("a");
    assert_eq!(buffer.version(), 0);
    buffer.apply_edit(EditOp::insert(1, "b"));
    assert_eq!(buffer.version(), 1);
    buffer.apply_edit(EditOp::delete(0..1));
    assert_eq!(buffer.version(), 2);
    assert!(buffer.undo().is_some());
    assert_eq!(buffer.version(), 3);
    assert!(buffer.redo().is_some());
    assert_eq!(buffer.version(), 4);
}

#[test]
fn undo_redo_restore_text_and_selection() {
    let mut buffer = TextBuffer::from_str("abc");
    buffer.set_selection(Selection::collapsed(1));
    buffer.apply_edit(EditOp::insert(1, "X"));
    assert_eq!(buffer.text(), "aXbc");
    assert_eq!(buffer.selection(), Selection::collapsed(2));

    let selection = buffer.undo().unwrap();
    assert_eq!(buffer.text(), "abc");
    assert_eq!(selection, Selection::collapsed(1));
    assert_eq!(buffer.selection(), Selection::collapsed(1));

    let selection = buffer.redo().unwrap();
    assert_eq!(buffer.text(), "aXbc");
    assert_eq!(selection, Selection::collapsed(2));
}

#[test]
fn undo_and_redo_return_none_when_empty() {
    let mut buffer = TextBuffer::from_str("untouched");
    assert_eq!(buffer.undo(), None);
    assert_eq!(buffer.redo(), None);
    assert_eq!(buffer.version(), 0);
    assert_eq!(buffer.text(), "untouched");
}

#[test]
fn typing_merges_within_500ms_window() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "a"), 100);
    buffer.apply_edit_at(EditOp::insert(1, "b"), 300);
    buffer.apply_edit_at(EditOp::insert(2, "c"), 800); // exactly 500ms after 300
    assert_eq!(buffer.text(), "abc");
    assert_eq!(buffer.undo_len(), 1);
    assert_eq!(buffer.undo().unwrap(), Selection::collapsed(0));
    assert_eq!(buffer.text(), "");
}

#[test]
fn typing_splits_after_500ms_gap() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "a"), 0);
    buffer.apply_edit_at(EditOp::insert(1, "b"), 501);
    assert_eq!(buffer.undo_len(), 2);
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "a");
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "");
}

#[test]
fn newline_breaks_typing_transaction() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "a"), 0);
    buffer.apply_edit_at(EditOp::insert(1, "\n"), 10);
    buffer.apply_edit_at(EditOp::insert(2, "b"), 20);
    assert_eq!(buffer.undo_len(), 3);
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "a\n");
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "a");
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "");
}

#[test]
fn multi_char_paste_is_separate_transaction() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "a"), 0);
    buffer.apply_edit_at(EditOp::insert(1, "bc"), 10);
    buffer.apply_edit_at(EditOp::insert(3, "d"), 20);
    assert_eq!(buffer.text(), "abcd");
    assert_eq!(buffer.undo_len(), 3);
    buffer.undo().unwrap();
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "a");
}

#[test]
fn replacing_selection_is_not_typing_coalescable() {
    let mut buffer = TextBuffer::from_str("abc");
    buffer.apply_edit_at(EditOp::replace(0..3, "x"), 0);
    buffer.apply_edit_at(EditOp::insert(1, "y"), 10);
    assert_eq!(buffer.text(), "xy");
    assert_eq!(buffer.undo_len(), 2);
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "x");
}

#[test]
fn redo_branch_clears_on_new_edit() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "a"), 0);
    buffer.apply_edit_at(EditOp::insert(1, "b"), 1_000);
    buffer.undo().unwrap();
    assert!(buffer.can_redo());
    buffer.apply_edit_at(EditOp::insert(1, "c"), 2_000);
    assert!(!buffer.can_redo());
    assert_eq!(buffer.redo(), None);
    assert_eq!(buffer.text(), "ac");
}

#[test]
fn typing_after_undo_does_not_merge_into_older_transaction() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "a"), 0);
    buffer.apply_edit_at(EditOp::insert(1, "\n"), 10);
    assert_eq!(buffer.undo_len(), 2);
    buffer.undo().unwrap(); // removes the newline
    assert_eq!(buffer.text(), "a");
    buffer.apply_edit_at(EditOp::insert(1, "b"), 20);
    assert_eq!(buffer.text(), "ab");
    assert_eq!(buffer.undo_len(), 2);
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "a");
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "");
}

#[test]
fn apply_edit_snaps_to_char_boundaries() {
    let mut buffer = TextBuffer::from_str("你好");
    // Byte 1 is inside '你'; the edit snaps to a valid boundary.
    buffer.apply_edit(EditOp::insert(1, "!"));
    let text = buffer.text();
    assert!(text.is_char_boundary(0));
    assert_eq!(text, "!你好");
}

// ---------------------------------------------------------------------------
// parser.rs
// ---------------------------------------------------------------------------

#[test]
fn headings_h1_to_h6_have_exact_offsets() {
    let text = "# One\n## Two\n### Three\n#### Four\n##### Five\n###### Six";
    let ast = parse(text);
    assert_eq!(ast.version, 42);
    assert_eq!(ast.blocks.len(), 6);
    for (idx, block) in ast.blocks.iter().enumerate() {
        match &block.kind {
            BlockKind::Heading {
                level,
                marker_range,
            } => {
                assert_eq!(*level, idx as u8 + 1);
                assert_eq!(marker_range.start, block.range.start);
                assert_eq!(&text[marker_range.clone()], "#".repeat(idx + 1) + " ");
            }
            other => panic!("unexpected block kind: {other:?}"),
        }
        assert_eq!(block.id, idx as u64);
    }
    assert_eq!(ast.blocks[0].range, 0..5);
    assert_eq!(ast.blocks[1].range, 6..12);
    assert_eq!(ast.blocks[2].range, 13..22);
}

#[test]
fn heading_requires_space_after_hashes() {
    let ast = parse("#hashtag\n####### seven");
    assert_eq!(ast.blocks.len(), 2);
    assert_eq!(ast.blocks[0].kind, BlockKind::Paragraph);
    assert_eq!(ast.blocks[1].kind, BlockKind::Paragraph);
}

#[test]
fn heading_parses_inline_spans_in_content() {
    let text = "# **bold** title";
    let ast = parse(text);
    let block = &ast.blocks[0];
    assert!(matches!(
        &block.kind,
        BlockKind::Heading {
            level: 1,
            marker_range
        } if *marker_range == (0..2)
    ));
    assert_eq!(block.inlines.len(), 1);
    let span = &block.inlines[0];
    assert_eq!(span.kind, InlineKind::Bold);
    assert_eq!(span.range, 2..10);
    assert_eq!(span.content_range, 4..8);
}

#[test]
fn paragraph_has_exact_range() {
    let ast = parse("hello world");
    assert_eq!(ast.blocks.len(), 1);
    let block = &ast.blocks[0];
    assert_eq!(block.kind, BlockKind::Paragraph);
    assert_eq!(block.range, 0..11);
    assert!(block.inlines.is_empty());
}

#[test]
fn blockquote_records_depth_and_marker_range() {
    let text = "> quote\n>> deep";
    let ast = parse(text);
    assert_eq!(ast.blocks.len(), 2);
    match &ast.blocks[0].kind {
        BlockKind::BlockQuote {
            depth,
            marker_range,
        } => {
            assert_eq!(*depth, 1);
            assert_eq!(marker_range, &(0..2));
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(ast.blocks[0].range, 0..7);
    match &ast.blocks[1].kind {
        BlockKind::BlockQuote {
            depth,
            marker_range,
        } => {
            assert_eq!(*depth, 2);
            assert_eq!(marker_range, &(8..11));
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(ast.blocks[1].range, 8..15);
}

#[test]
fn unordered_list_items_parse_markers() {
    let text = "- apples\n* banana\n+ cherry";
    let ast = parse(text);
    assert_eq!(ast.blocks.len(), 3);
    let expected_markers = [0..2, 9..11, 18..20];
    for (idx, block) in ast.blocks.iter().enumerate() {
        match &block.kind {
            BlockKind::ListItem {
                ordered,
                number,
                task,
                indent,
                marker_range,
            } => {
                assert!(!ordered);
                assert_eq!(*number, None);
                assert_eq!(*task, None);
                assert_eq!(*indent, 0);
                assert_eq!(marker_range, &expected_markers[idx]);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}

#[test]
fn ordered_list_items_parse_numbers() {
    let text = "1. first\n2) second";
    let ast = parse(text);
    assert_eq!(ast.blocks.len(), 2);
    match &ast.blocks[0].kind {
        BlockKind::ListItem {
            ordered,
            number,
            task,
            marker_range,
            ..
        } => {
            assert!(*ordered);
            assert_eq!(*number, Some(1));
            assert_eq!(*task, None);
            assert_eq!(marker_range, &(0..3));
        }
        other => panic!("unexpected: {other:?}"),
    }
    match &ast.blocks[1].kind {
        BlockKind::ListItem {
            ordered,
            number,
            marker_range,
            ..
        } => {
            assert!(*ordered);
            assert_eq!(*number, Some(2));
            assert_eq!(marker_range, &(9..12));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn task_list_items_parse_checkbox_state() {
    let text = "- [ ] todo\n- [x] done\n- [X] also";
    let ast = parse(text);
    let states: Vec<Option<bool>> = ast
        .blocks
        .iter()
        .map(|block| match &block.kind {
            BlockKind::ListItem {
                task, marker_range, ..
            } => {
                assert_eq!(marker_range.len(), 6);
                *task
            }
            other => panic!("unexpected: {other:?}"),
        })
        .collect();
    assert_eq!(states, vec![Some(false), Some(true), Some(true)]);
}

#[test]
fn list_item_records_indent() {
    let ast = parse("  - nested");
    match &ast.blocks[0].kind {
        BlockKind::ListItem {
            indent,
            marker_range,
            ..
        } => {
            assert_eq!(*indent, 2);
            assert_eq!(marker_range, &(0..4));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn code_fence_records_language_and_ranges() {
    let text = "```rust\nfn main() {}\n```";
    let ast = parse(text);
    assert_eq!(ast.blocks.len(), 1);
    let block = &ast.blocks[0];
    assert_eq!(block.range, 0..24);
    match &block.kind {
        BlockKind::CodeFence {
            language,
            open_fence_range,
            content_range,
            close_fence_range,
        } => {
            assert_eq!(language.as_deref(), Some("rust"));
            assert_eq!(open_fence_range, &(0..7));
            assert_eq!(content_range, &(8..20));
            assert_eq!(close_fence_range, &Some(21..24));
            assert_eq!(&text[content_range.clone()], "fn main() {}");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn code_fence_unclosed_runs_to_end_of_document() {
    let text = "```\nabc";
    let ast = parse(text);
    assert_eq!(ast.blocks.len(), 1);
    let block = &ast.blocks[0];
    assert_eq!(block.range, 0..7);
    match &block.kind {
        BlockKind::CodeFence {
            language,
            open_fence_range,
            content_range,
            close_fence_range,
        } => {
            assert_eq!(*language, None);
            assert_eq!(open_fence_range, &(0..3));
            assert_eq!(content_range, &(4..7));
            assert_eq!(*close_fence_range, None);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn thematic_break_variants_parse() {
    let text = "---\n***\n___\n- - -";
    let ast = parse(text);
    assert_eq!(ast.blocks.len(), 4);
    for block in &ast.blocks {
        assert_eq!(block.kind, BlockKind::ThematicBreak);
    }
}

#[test]
fn blank_lines_including_trailing_line_parse() {
    let text = "a\n\nb\n";
    let ast = parse(text);
    let kinds: Vec<BlockKind> = ast.blocks.iter().map(|b| b.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            BlockKind::Paragraph,
            BlockKind::Blank,
            BlockKind::Paragraph,
            BlockKind::Blank,
        ]
    );
    let ranges: Vec<_> = ast.blocks.iter().map(|b| b.range.clone()).collect();
    assert_eq!(ranges, vec![0..1, 2..2, 3..4, 5..5]);
}

#[test]
fn inline_bold_and_italic_ranges() {
    let text = "**bold** and *italic*";
    let ast = parse(text);
    let spans = &ast.blocks[0].inlines;
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].kind, InlineKind::Bold);
    assert_eq!(spans[0].range, 0..8);
    assert_eq!(spans[0].content_range, 2..6);
    assert_eq!(spans[1].kind, InlineKind::Italic);
    assert_eq!(spans[1].range, 13..21);
    assert_eq!(spans[1].content_range, 14..20);
}

#[test]
fn inline_strikethrough_and_code_ranges() {
    let text = "~~del~~ and `code`";
    let ast = parse(text);
    let spans = &ast.blocks[0].inlines;
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].kind, InlineKind::Strikethrough);
    assert_eq!(spans[0].range, 0..7);
    assert_eq!(spans[0].content_range, 2..5);
    assert_eq!(spans[1].kind, InlineKind::InlineCode);
    assert_eq!(spans[1].range, 12..18);
    assert_eq!(spans[1].content_range, 13..17);
}

#[test]
fn inline_link_records_url_and_ranges() {
    let text = "[Typort](https://typort.dev)";
    let ast = parse(text);
    let spans = &ast.blocks[0].inlines;
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].range, 0..text.len());
    assert_eq!(spans[0].content_range, 1..7);
    assert_eq!(
        spans[0].kind,
        InlineKind::Link {
            url: "https://typort.dev".to_string()
        }
    );
}

#[test]
fn inline_ranges_are_correct_with_multibyte_text() {
    let text = "中文 **粗体** end";
    let ast = parse(text);
    let spans = &ast.blocks[0].inlines;
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].kind, InlineKind::Bold);
    assert_eq!(spans[0].range, 7..17);
    assert_eq!(spans[0].content_range, 9..15);
    assert_eq!(&text[spans[0].content_range.clone()], "粗体");
}

#[test]
fn underscores_in_identifiers_do_not_trigger_italic() {
    let text = "snake_case_var and __bold__";
    let ast = parse(text);
    let spans = &ast.blocks[0].inlines;
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].kind, InlineKind::Bold);
    assert_eq!(&text[spans[0].content_range.clone()], "bold");
}

// ---------------------------------------------------------------------------
// projection.rs
// ---------------------------------------------------------------------------

#[test]
fn heading_prefix_folds_when_selection_is_outside() {
    let text = "# Title\nbody";
    let projected = project_block0(text, Selection::collapsed(8));
    assert_eq!(projected.display_text, "Title");
    assert_eq!(
        projected.style_runs,
        vec![typort_core::StyledRun {
            range: 0..5,
            style: StyleKind::Heading(1)
        }]
    );
    assert!(!projected.reveal_syntax);
    assert_eq!(projected.offset_map.buffer_to_display(2), 0);
    assert_eq!(projected.offset_map.buffer_to_display(7), 5);
}

#[test]
fn heading_prefix_expands_on_inclusive_boundaries() {
    let text = "# Title\nbody";
    for caret in [0usize, 4, 7] {
        let projected = project_block0(text, Selection::collapsed(caret));
        assert_eq!(projected.display_text, "# Title", "caret {caret}");
        assert!(projected.reveal_syntax);
        assert_eq!(
            projected.style_runs,
            vec![
                typort_core::StyledRun {
                    range: 0..2,
                    style: StyleKind::SyntaxMarker,
                },
                typort_core::StyledRun {
                    range: 2..7,
                    style: StyleKind::Heading(1),
                },
            ]
        );
    }
}

#[test]
fn blockquote_marker_folds_and_expands() {
    let text = "> quote\nnext";
    let folded = project_block0(text, Selection::collapsed(8));
    assert_eq!(folded.display_text, "quote");
    assert_eq!(
        folded.style_runs,
        vec![typort_core::StyledRun {
            range: 0..5,
            style: StyleKind::Quote,
        }]
    );

    let expanded = project_block0(text, Selection::collapsed(3));
    assert_eq!(expanded.display_text, "> quote");
    assert_eq!(
        expanded.style_runs,
        vec![
            typort_core::StyledRun {
                range: 0..2,
                style: StyleKind::SyntaxMarker,
            },
            typort_core::StyledRun {
                range: 2..7,
                style: StyleKind::Quote,
            },
        ]
    );
}

#[test]
fn unordered_list_folds_to_bullet_and_expands_marker() {
    let text = "- item\nnext";
    let folded = project_block0(text, Selection::collapsed(8));
    assert_eq!(folded.display_text, "• item");
    assert_eq!(
        folded.style_runs,
        vec![
            typort_core::StyledRun {
                range: 0..4,
                style: StyleKind::ListMarker,
            },
            typort_core::StyledRun {
                range: 4..8,
                style: StyleKind::Plain,
            },
        ]
    );

    let expanded = project_block0(text, Selection::collapsed(0));
    assert_eq!(expanded.display_text, "- item");
    assert_eq!(expanded.style_runs[0].style, StyleKind::SyntaxMarker);
    assert_eq!(expanded.style_runs[0].range, 0..2);
}

#[test]
fn ordered_and_task_lists_fold_to_visible_markers() {
    let text = "1. first\n- [ ] todo\n- [x] done\nend";
    let ast = parse(text);
    let selection = Selection::collapsed(31);
    let projected = project_document(&ast, text, &selection);
    assert_eq!(projected[0].display_text, "1. first");
    assert_eq!(projected[0].style_runs[0].style, StyleKind::ListMarker);
    assert_eq!(projected[0].style_runs[0].range, 0..3);
    assert_eq!(projected[1].display_text, "☐ todo");
    assert_eq!(projected[1].style_runs[0].style, StyleKind::ListMarker);
    assert_eq!(projected[2].display_text, "☑ done");
    assert!(!projected[0].reveal_syntax);
    assert!(!projected[1].reveal_syntax);
    assert!(!projected[2].reveal_syntax);
}

#[test]
fn inline_bold_folds_when_caret_outside() {
    let text = "**bold** tail";
    let projected = project_block0(text, Selection::collapsed(12));
    assert_eq!(projected.display_text, "bold tail");
    assert_eq!(
        projected.style_runs,
        vec![
            typort_core::StyledRun {
                range: 0..4,
                style: StyleKind::Bold,
            },
            typort_core::StyledRun {
                range: 4..9,
                style: StyleKind::Plain,
            },
        ]
    );
    assert_eq!(projected.offset_map.buffer_to_display(2), 0);
    assert_eq!(projected.offset_map.buffer_to_display(6), 4);
    assert_eq!(projected.offset_map.buffer_to_display(8), 4);
    assert_eq!(projected.offset_map.buffer_to_display(12), 8);
    assert_eq!(projected.offset_map.buffer_to_display(13), 9);
}

#[test]
fn inline_bold_expands_on_inclusive_boundaries() {
    let text = "**bold** tail";
    for caret in [0usize, 2, 6, 8] {
        let projected = project_block0(text, Selection::collapsed(caret));
        assert_eq!(projected.display_text, "**bold** tail", "caret {caret}");
        assert_eq!(
            projected.style_runs,
            vec![
                typort_core::StyledRun {
                    range: 0..2,
                    style: StyleKind::SyntaxMarker,
                },
                typort_core::StyledRun {
                    range: 2..6,
                    style: StyleKind::Bold,
                },
                typort_core::StyledRun {
                    range: 6..8,
                    style: StyleKind::SyntaxMarker,
                },
                typort_core::StyledRun {
                    range: 8..13,
                    style: StyleKind::Plain,
                },
            ]
        );
    }
    let outside = project_block0(text, Selection::collapsed(9));
    assert_eq!(outside.display_text, "bold tail");
}

#[test]
fn inline_code_and_link_fold_and_expand() {
    let text = "`code` [x](u) more";
    let folded = project_block0(text, Selection::collapsed(18));
    assert_eq!(folded.display_text, "code x more");
    assert_eq!(
        folded.style_runs,
        vec![
            typort_core::StyledRun {
                range: 0..4,
                style: StyleKind::InlineCode,
            },
            typort_core::StyledRun {
                range: 4..5,
                style: StyleKind::Plain,
            },
            typort_core::StyledRun {
                range: 5..6,
                style: StyleKind::Link,
            },
            typort_core::StyledRun {
                range: 6..11,
                style: StyleKind::Plain,
            },
        ]
    );

    let expanded = project_block0(text, Selection::collapsed(9));
    assert_eq!(expanded.display_text, "code [x](u) more");
    assert!(
        expanded
            .style_runs
            .iter()
            .any(|run| run.style == StyleKind::Link)
    );
}

#[test]
fn code_fence_folds_fences_when_caret_outside() {
    let text = "```rust\nlet x = 1;\n```\nafter";
    let folded = project_block0(text, Selection::collapsed(23));
    assert_eq!(folded.display_text, "let x = 1;");
    assert_eq!(
        folded.style_runs,
        vec![typort_core::StyledRun {
            range: 0..10,
            style: StyleKind::Code,
        }]
    );

    let expanded = project_block0(text, Selection::collapsed(10));
    assert_eq!(expanded.display_text, "```rust\nlet x = 1;\n```");
    assert_eq!(expanded.style_runs[0].style, StyleKind::Language);
    assert_eq!(expanded.style_runs[0].range, 0..7);
    assert!(
        expanded
            .style_runs
            .iter()
            .any(|r| r.style == StyleKind::Code)
    );
}

#[test]
fn thematic_break_and_blank_project_raw_text() {
    let ast = parse("---\n\npara");
    let selection = Selection::collapsed(6);
    let projected = project_document(&ast, "---\n\npara", &selection);
    assert_eq!(projected[0].display_text, "---");
    assert_eq!(projected[0].style_runs[0].style, StyleKind::ThematicBreak);
    assert_eq!(projected[1].display_text, "");
    assert_eq!(projected[2].display_text, "para");
}

#[test]
fn offset_map_roundtrips_exactly_for_plain_utf8_text() {
    let text = "Hello 世界 😀";
    let ast = parse(text);
    let block = &ast.blocks[0];
    let projected = project_block(block, text, &Selection::collapsed(text.len()));
    assert_eq!(projected.display_text, text);

    let map = &projected.offset_map;
    let mut boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    boundaries.push(text.len());
    for &offset in &boundaries {
        let display = map.buffer_to_display(offset);
        assert_eq!(display, offset);
        assert_eq!(map.display_to_buffer(display), offset);
    }
    for &disp in &boundaries {
        let buffer = map.display_to_buffer(disp);
        assert_eq!(buffer, disp);
        assert_eq!(map.buffer_to_display(buffer), disp);
    }
}

#[test]
fn offset_map_never_lands_inside_utf8_character_when_collapsed() {
    let text = "**😀中文** tail";
    let projected = project_block0(text, Selection::collapsed(text.len()));
    assert_eq!(projected.display_text, "😀中文 tail");
    let map: &OffsetMap = &projected.offset_map;

    for display_offset in 0..=projected.display_text.len() {
        let buffer = map.display_to_buffer(display_offset);
        assert!(
            text.is_char_boundary(buffer),
            "display offset {display_offset} mapped to non-boundary buffer {buffer}"
        );
    }
    for buffer_offset in 0..=text.len() {
        let display = map.buffer_to_display(buffer_offset);
        assert!(
            projected.display_text.is_char_boundary(display),
            "buffer offset {buffer_offset} mapped to non-boundary display {display}"
        );
    }
    // The emoji itself maps to its exact start in display coordinates.
    let emoji_start = text.find('😀').unwrap();
    let display_emoji = projected.display_text.find('😀').unwrap();
    assert_eq!(map.buffer_to_display(emoji_start), display_emoji);
    assert_eq!(map.display_to_buffer(display_emoji), emoji_start);
}

#[test]
fn offset_map_handles_list_replacement_and_mid_char_queries() {
    let text = "- 中文\nnext";
    let projected = project_block0(text, Selection::collapsed(9));
    assert_eq!(projected.display_text, "• 中文");
    let map = &projected.offset_map;
    // Display bullet bytes map back to the start of the original marker.
    assert_eq!(map.display_to_buffer(0), 0);
    assert_eq!(map.display_to_buffer(1), 0);
    assert_eq!(map.display_to_buffer(4), 2);
    // Mid-character buffer offset snaps to a display char boundary.
    let display = map.buffer_to_display(1);
    assert!(projected.display_text.is_char_boundary(display));
}

#[test]
fn style_runs_cover_display_contiguously_for_all_block_kinds() {
    let text = "# Head\n> quote **b**\n- item `c`\n```rs\ncode\n```\n---\n\npara";
    let ast = parse(text);
    let cursors = [0usize, 10, 25, 40, text.len()];
    for cursor in cursors {
        let projected = project_document(&ast, text, &Selection::collapsed(cursor));
        for block in &projected {
            if block.display_text.is_empty() {
                assert!(block.style_runs.is_empty());
                continue;
            }
            let mut expected_start = 0usize;
            for run in &block.style_runs {
                assert_eq!(run.range.start, expected_start);
                assert!(run.range.end > run.range.start);
                assert!(block.display_text.is_char_boundary(run.range.start));
                assert!(block.display_text.is_char_boundary(run.range.end));
                expected_start = run.range.end;
            }
            assert_eq!(expected_start, block.display_text.len());
            assert_eq!(block.offset_map.display_len(), block.display_text.len());
        }
    }
}

// ---------------------------------------------------------------------------
// outline.rs
// ---------------------------------------------------------------------------

#[test]
fn outline_extracts_h1_to_h3_with_offsets_and_lines() {
    let text = "# One\npara\n## Two\n### Three";
    let items = outline(text);
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].level, 1);
    assert_eq!(items[0].title, "One");
    assert_eq!(items[0].byte_offset, 0);
    assert_eq!(items[0].line, 0);
    assert_eq!(items[1].level, 2);
    assert_eq!(items[1].title, "Two");
    assert_eq!(items[1].byte_offset, text.find("## Two").unwrap());
    assert_eq!(items[1].line, 2);
    assert_eq!(items[2].level, 3);
    assert_eq!(items[2].title, "Three");
    assert_eq!(items[2].line, 3);
}

#[test]
fn outline_can_reuse_existing_ast() {
    let text = "## Reuse\ntext";
    let ast = parse(text);
    let items = extract_outline(text, &ast);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Reuse");
}

#[test]
fn stats_count_cjk_per_char_and_latin_words() {
    let stats = document_stats("Hello 世界\n你好 world");
    // Hello(1) + 世(1) + 界(1) + 你(1) + 好(1) + world(1)
    assert_eq!(stats.words, 6);
    assert_eq!(stats.lines, 2);
    assert_eq!(stats.chars, "Hello 世界\n你好 world".chars().count());
    assert_eq!(stats.reading_minutes, 1);
}

#[test]
fn stats_handle_empty_document_and_reading_time_ceiling() {
    let empty = document_stats("");
    assert_eq!(empty.words, 0);
    assert_eq!(empty.chars, 0);
    assert_eq!(empty.chars_no_spaces, 0);
    assert_eq!(empty.lines, 0);
    assert_eq!(empty.reading_minutes, 0);

    let words = "word ".repeat(301);
    let stats = document_stats(&words);
    assert_eq!(stats.words, 301);
    assert_eq!(stats.reading_minutes, 2);
}

#[test]
fn stats_count_emoji_and_exclude_whitespace_for_chars_no_spaces() {
    let stats = document_stats("a😀 b");
    assert_eq!(stats.chars, 4);
    assert_eq!(stats.chars_no_spaces, 3);
    assert_eq!(stats.words, 2);
}

// ---------------------------------------------------------------------------
// io.rs
// ---------------------------------------------------------------------------

#[test]
fn read_detects_and_normalizes_crlf() {
    let dir = temp_dir("read-crlf");
    let path = dir.join("crlf.md");
    fs::write(&path, "a\r\nb\r\n").unwrap();
    let doc = read_file(&path).unwrap();
    assert_eq!(doc.line_ending, LineEnding::CrLf);
    assert_eq!(doc.text, "a\nb\n");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn read_detects_lf() {
    let dir = temp_dir("read-lf");
    let path = dir.join("lf.md");
    fs::write(&path, "x\ny").unwrap();
    let doc = read_file(&path).unwrap();
    assert_eq!(doc.line_ending, LineEnding::Lf);
    assert_eq!(doc.text, "x\ny");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn save_restores_original_crlf_and_lf_endings() {
    let dir = temp_dir("save-endings");
    let crlf_path = dir.join("crlf.md");
    fs::write(&crlf_path, "one\r\ntwo\r\n").unwrap();
    let mut doc = read_file(&crlf_path).unwrap();
    doc.text.push_str("three\n");
    save_document(&crlf_path, &doc).unwrap();
    let raw = fs::read_to_string(&crlf_path).unwrap();
    assert_eq!(raw, "one\r\ntwo\r\nthree\r\n");

    let lf_path = dir.join("lf.md");
    let doc = FileDocument {
        text: "one\ntwo\n".to_string(),
        line_ending: LineEnding::Lf,
    };
    save_document(&lf_path, &doc).unwrap();
    let raw = fs::read_to_string(&lf_path).unwrap();
    assert_eq!(raw, "one\ntwo\n");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn line_ending_apply_does_not_double_existing_crlf() {
    assert_eq!(LineEnding::CrLf.apply("a\nb"), "a\r\nb");
    assert_eq!(LineEnding::CrLf.apply("a\r\nb"), "a\r\nb");
    assert_eq!(LineEnding::Lf.apply("a\nb"), "a\nb");
}

#[test]
fn atomic_write_overwrites_and_leaves_no_temp_files() {
    let dir = temp_dir("atomic");
    let path = dir.join("doc.md");
    fs::write(&path, "old content").unwrap();
    let big = "line\n".repeat(500);
    write_file_atomic(&path, &big, LineEnding::Lf).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), big);

    let leftovers = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().contains(".typort-tmp-"))
        .count();
    assert_eq!(leftovers, 0);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn read_rejects_invalid_utf8_and_missing_files() {
    let dir = temp_dir("errors");
    let invalid = dir.join("invalid.md");
    fs::write(&invalid, [0xffu8, 0xfe, 0x00]).unwrap();
    assert!(read_file(&invalid).is_err());
    assert!(read_file(dir.join("missing.md")).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------------------
// buffer.rs — UTF-8 byte offsets on CJK / Emoji (R1 regression)
// ---------------------------------------------------------------------------

#[test]
fn cjk_insert_at_nonzero_byte_offset_and_undo() {
    let mut buffer = TextBuffer::from_str("你好");
    buffer.set_selection(Selection::collapsed(3));
    buffer.apply_edit(EditOp::insert(3, "X"));
    assert_eq!(buffer.text(), "你X好");
    assert_eq!(buffer.selection(), Selection::collapsed(4));
    assert_eq!(buffer.undo().unwrap(), Selection::collapsed(3));
    assert_eq!(buffer.text(), "你好");
    assert!(buffer.redo().is_some());
    assert_eq!(buffer.text(), "你X好");
}

#[test]
fn cjk_insert_before_ascii_keeps_offset_alignment() {
    let mut buffer = TextBuffer::from_str("你好abcdef");
    // "你好" = 0..6, so byte offset 6 sits before 'a'.
    let inverse = buffer.apply_edit(EditOp::insert(6, "X"));
    assert_eq!(buffer.text(), "你好Xabcdef");
    assert_eq!(inverse, EditOp::delete(6..7));
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "你好abcdef");
}

#[test]
fn cjk_delete_nonzero_byte_range_and_undo() {
    let mut buffer = TextBuffer::from_str("你好世界");
    // "你"=0..3, "好"=3..6, "世"=6..9, "界"=9..12; remove "世".
    let inverse = buffer.apply_edit(EditOp::delete(6..9));
    assert_eq!(buffer.text(), "你好界");
    assert_eq!(inverse, EditOp::insert(6, "世"));
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "你好世界");
    buffer.redo().unwrap();
    assert_eq!(buffer.text(), "你好界");
}

#[test]
fn cjk_replace_with_emoji_and_undo_redo() {
    let mut buffer = TextBuffer::from_str("前缀中文后缀");
    // "前缀" = 0..6, "中文" = 6..12, "后缀" = 12..18
    let inverse = buffer.apply_edit(EditOp::replace(6..12, "😀"));
    assert_eq!(buffer.text(), "前缀😀后缀");
    assert_eq!(inverse, EditOp::replace(6..10, "中文"));
    assert_eq!(buffer.selection(), Selection::collapsed(10));
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "前缀中文后缀");
    buffer.redo().unwrap();
    assert_eq!(buffer.text(), "前缀😀后缀");
}

#[test]
fn ascii_insert_cjk_then_undo_restores_exact_text() {
    let mut buffer = TextBuffer::from_str("abcdef");
    buffer.apply_edit(EditOp::insert(0, "你"));
    assert_eq!(buffer.text(), "你abcdef");
    assert_eq!(buffer.selection(), Selection::collapsed(3));
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "abcdef");
}

#[test]
fn emoji_insert_at_nonzero_offset_and_undo() {
    let mut buffer = TextBuffer::from_str("ab😀cd");
    // "ab" = 0..2, 😀 = 2..6, "cd" = 6..8
    buffer.apply_edit(EditOp::insert(6, "好"));
    assert_eq!(buffer.text(), "ab😀好cd");
    assert_eq!(buffer.selection(), Selection::collapsed(9));
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "ab😀cd");
}

#[test]
fn cjk_typing_merges_within_500ms_and_undoes_as_one_transaction() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "你"), 0);
    buffer.apply_edit_at(EditOp::insert(3, "好"), 300);
    buffer.apply_edit_at(EditOp::insert(6, "世"), 800);
    assert_eq!(buffer.text(), "你好世");
    assert_eq!(buffer.undo_len(), 1);
    assert_eq!(buffer.undo().unwrap(), Selection::collapsed(0));
    assert_eq!(buffer.text(), "");
    assert!(buffer.redo().is_some());
    assert_eq!(buffer.text(), "你好世");
}

#[test]
fn cjk_typing_splits_after_500ms_gap() {
    let mut buffer = TextBuffer::from_str("");
    buffer.apply_edit_at(EditOp::insert(0, "你"), 0);
    buffer.apply_edit_at(EditOp::insert(3, "好"), 501);
    assert_eq!(buffer.undo_len(), 2);
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "你");
    buffer.undo().unwrap();
    assert_eq!(buffer.text(), "");
}

#[test]
fn mixed_ascii_cjk_emoji_edits_roundtrip_through_undo_redo() {
    let mut buffer = TextBuffer::from_str("start");
    buffer.apply_edit(EditOp::insert(5, " 你好"));
    buffer.apply_edit(EditOp::insert(12, "😀"));
    buffer.apply_edit(EditOp::replace(0..5, "起"));
    buffer.apply_edit(EditOp::delete(3..7));
    assert_eq!(buffer.text(), "起好😀");
    assert_eq!(buffer.undo_len(), 4);

    for _ in 0..4 {
        buffer.undo().unwrap();
    }
    assert_eq!(buffer.text(), "start");
    for _ in 0..4 {
        buffer.redo().unwrap();
    }
    assert_eq!(buffer.text(), "起好😀");
}

#[test]
fn line_range_handles_cjk_and_crlf_without_copying_whole_document() {
    let text = "你好\r\n世界\r\n😀\nlast";
    let buffer = TextBuffer::from_str(text);
    assert_eq!(buffer.line_range(0), 0..6);
    assert_eq!(buffer.line_range(1), 8..14);
    assert_eq!(buffer.line_range(2), 16..20);
    assert_eq!(buffer.line_range(3), 21..25);
    assert_eq!(buffer.line_range(99), 21..25);
    // Long document smoke: line lookups stay correct at the tail.
    let mut long = String::new();
    for idx in 0..5000 {
        long.push_str(&format!("行{idx}内容\n"));
    }
    let long_buffer = TextBuffer::from_str(&long);
    let last_start = long.find("行4999内容").unwrap();
    assert_eq!(long_buffer.line_range(4999), last_start..long.len() - 1);
}
