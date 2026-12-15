//! Headless tests for the pure editor state, project/view/source visuals and
//! IME/editing flows. UI painting itself is exercised by GPUI; all logic that
//! decides text, selection, projection visibility and styling is covered here.

use typort_core::Selection;
use typort_editor::{
    EditorState, RowKind, ScrollAnchor, ViewMode, build_source_row_visual, highlight_code,
    key_bindings, marked_text_utf16, replace_and_mark_text, replace_text, text_for_utf16_range,
};
use typort_theme::{ThemeMode, ThemeTokens};

fn state(text: &str) -> EditorState {
    EditorState::new(text)
}

fn theme() -> ThemeTokens {
    ThemeTokens::for_mode(ThemeMode::Light)
}

#[test]
fn typing_uses_char_boundaries_for_cjk_and_emoji() {
    let mut s = state("中😀");
    s.set_selection(Selection::collapsed(3));
    // 3 is the start of the emoji (3..7)
    s.insert_text("a");
    assert_eq!(s.text(), "中a😀");
    assert_eq!(s.selection(), Selection::collapsed(4));

    // Backspace deletes the whole emoji, not half a surrogate pair.
    s.set_selection(Selection::collapsed(8));
    s.backspace();
    assert_eq!(s.text(), "中a");
    assert_eq!(s.selection(), Selection::collapsed(4));

    // Left/right move by whole UTF-8 characters.
    s.set_selection(Selection::collapsed(4));
    s.move_left(false);
    assert_eq!(s.selection(), Selection::collapsed(3));
    s.move_left(false);
    assert_eq!(s.selection(), Selection::collapsed(0));
    s.move_right(false);
    assert_eq!(s.selection(), Selection::collapsed(3));
}

#[test]
fn selection_replacement_backspace_delete_and_newline() {
    let mut s = state("hello world");
    s.set_selection(Selection {
        anchor: 5,
        head: 11,
    });
    s.insert_text(" Typort");
    assert_eq!(s.text(), "hello Typort");
    assert_eq!(s.selection(), Selection::collapsed(12));

    // Backspace on collapsed caret deletes previous char.
    s.backspace();
    assert_eq!(s.text(), "hello Typor");
    // Delete forward removes next char.
    s.set_selection(Selection::collapsed(5));
    s.delete_forward();
    assert_eq!(s.text(), "helloTypor");
    // Newline replaces selection.
    s.set_selection(Selection { anchor: 0, head: 5 });
    s.insert_newline();
    assert_eq!(s.text(), "\nTypor");
    assert_eq!(s.selection(), Selection::collapsed(1));

    // Backspace with a selection clears the selection.
    s.set_selection(Selection { anchor: 1, head: 6 });
    s.backspace();
    assert_eq!(s.text(), "\n");
}

#[test]
fn undo_redo_roundtrip_restores_text_and_selection() {
    let mut s = state("abc");
    s.set_selection(Selection::collapsed(3));
    s.insert_text("d");
    assert_eq!(s.text(), "abcd");
    assert_eq!(s.selection(), Selection::collapsed(4));
    assert!(s.undo());
    assert_eq!(s.text(), "abc");
    assert_eq!(s.selection(), Selection::collapsed(3));
    assert!(s.redo());
    assert_eq!(s.text(), "abcd");
    assert_eq!(s.selection(), Selection::collapsed(4));
    assert!(s.undo());
    assert!(!s.undo()); // nothing left
}

#[test]
fn home_end_and_vertical_navigation_preserve_columns() {
    let mut s = state("你好世界\nab\nline three");
    s.set_selection(Selection::collapsed(6)); // end of first line (4 chars)
    s.move_home(false);
    assert_eq!(s.selection(), Selection::collapsed(0));
    s.move_end(false);
    assert_eq!(s.selection(), Selection::collapsed(12));

    // Up/down map character columns, not bytes.
    s.set_selection(Selection::collapsed(3)); // between 你 and 好 (col 1)
    s.move_down(false);
    assert_eq!(s.selection(), Selection::collapsed(14)); // line2 start 13 + col 1
    s.move_down(false);
    assert_eq!(s.selection(), Selection::collapsed(17)); // line3 start 16 + col 1
}

#[test]
fn extend_selection_keeps_anchor() {
    let mut s = state("abcdef");
    s.set_selection(Selection::collapsed(2));
    s.move_right(true);
    s.move_right(true);
    assert_eq!(s.selection(), Selection { anchor: 2, head: 4 });
    s.move_left(false);
    // Non-extending move collapses to selection start.
    assert_eq!(s.selection(), Selection::collapsed(2));
    s.select_all();
    assert_eq!(s.selection().range(), 0..6);
}

#[test]
fn bold_and_italic_toggle_wrap_and_unwrap_span() {
    let mut s = state("hello world");
    s.set_selection(Selection { anchor: 0, head: 5 });
    s.toggle_bold();
    assert_eq!(s.text(), "**hello** world");
    assert_eq!(s.selection(), Selection { anchor: 2, head: 7 });

    // Toggling again inside the span unwraps the markers.
    s.toggle_bold();
    assert_eq!(s.text(), "hello world");
    assert_eq!(s.selection(), Selection { anchor: 0, head: 5 });

    s.set_selection(Selection {
        anchor: 6,
        head: 11,
    });
    s.toggle_italic();
    assert_eq!(s.text(), "hello *world*");
    assert_eq!(
        s.selection(),
        Selection {
            anchor: 7,
            head: 12
        }
    );
    s.toggle_italic();
    assert_eq!(s.text(), "hello world");

    // Collapsed caret inserts an empty pair and toggling removes it.
    s.set_selection(Selection::collapsed(0));
    s.toggle_bold();
    assert_eq!(s.text(), "****hello world");
    assert_eq!(s.selection(), Selection::collapsed(2));
    s.toggle_bold();
    assert_eq!(s.text(), "hello world");
    assert_eq!(s.selection(), Selection::collapsed(0));
}

#[test]
fn insert_link_wraps_and_selects_url_placeholder() {
    let mut s = state("docs");
    s.set_selection(Selection { anchor: 0, head: 4 });
    s.insert_link();
    assert_eq!(s.text(), "[docs](https://)");
    assert_eq!(
        s.selection(),
        Selection {
            anchor: 7,
            head: 15
        }
    );
    // Toggling inside the link unwraps back to label text.
    s.insert_link();
    assert_eq!(s.text(), "docs");
}

#[test]
fn heading_shortcuts_set_level_and_paragraph_removes_marker() {
    let mut s = state("Title\nbody");
    s.set_selection(Selection::collapsed(5));
    s.set_heading(2);
    assert_eq!(s.text(), "## Title\nbody");
    assert_eq!(s.selection(), Selection::collapsed(8)); // 5 + 3 marker bytes

    s.set_heading(3);
    assert_eq!(s.text(), "### Title\nbody");
    assert_eq!(s.selection(), Selection::collapsed(9));

    s.set_paragraph();
    assert_eq!(s.text(), "Title\nbody");
    assert_eq!(s.selection(), Selection::collapsed(5));

    // Heading on an empty line inserts the marker and puts the caret after it.
    let mut e = state("");
    e.set_selection(Selection::collapsed(0));
    e.set_heading(1);
    assert_eq!(e.text(), "# ");
    assert_eq!(e.selection(), Selection::collapsed(2));
}

#[test]
fn task_list_toggle_edits_checkbox_only() {
    let mut s = state("- [ ] todo\n- [x] done\n");
    let first_id = s.ast().blocks[0].id;
    let second_id = s.ast().blocks[1].id;
    let selection = Selection::collapsed(s.text().len());
    s.set_selection(selection);
    assert!(s.toggle_task(first_id));
    assert_eq!(s.text(), "- [x] todo\n- [x] done\n");
    assert_eq!(s.selection(), selection);
    assert!(s.toggle_task(first_id));
    assert_eq!(s.text(), "- [ ] todo\n- [x] done\n");
    assert!(s.toggle_task(second_id));
    assert_eq!(s.text(), "- [ ] todo\n- [ ] done\n");
    // Non-task blocks are rejected without changing text.
    let mut p = state("plain");
    let id = p.ast().blocks[0].id;
    assert!(!p.toggle_task(id));
    assert_eq!(p.text(), "plain");
}

#[test]
fn live_preview_conceals_markers_when_blurred_and_expands_when_active() {
    let mut s = state("# Heading\n**bold** and `code`");
    // Focused with caret at start: first block active, second block inactive.
    s.set_selection(Selection::collapsed(0));
    assert_eq!(s.projected()[0].display_text, "# Heading");
    assert_eq!(s.projected()[1].display_text, "bold and code");

    // Blur hides every marker, even in the block holding the caret.
    s.set_focused(false);
    assert_eq!(s.projected()[0].display_text, "Heading");
    assert_eq!(s.projected()[1].display_text, "bold and code");

    // Focus + moving the caret into the second block expands the block's
    // syntax; inline markers expand only for the inline span under the caret.
    s.set_focused(true);
    s.set_selection(Selection::collapsed(12)); // inside **bold**
    assert_eq!(s.projected()[0].display_text, "Heading");
    assert_eq!(s.projected()[1].display_text, "**bold** and code");

    // Caret inside the inline code span expands its backticks instead.
    s.set_selection(Selection::collapsed(25));
    assert_eq!(s.projected()[1].display_text, "bold and `code`");
}

#[test]
fn view_mode_toggle_is_o1_and_preserves_caret_and_scroll_anchor() {
    let mut s = state("# a\nbody\n- item");
    s.set_selection(Selection::collapsed(5));
    s.set_scroll_anchor(ScrollAnchor {
        byte_offset: 4,
        offset_in_item: 12.5,
    });
    assert_eq!(s.mode(), ViewMode::Live);
    let selection_before = s.selection();
    let mode = s.toggle_source_mode();
    assert_eq!(mode, ViewMode::Source);
    assert_eq!(
        s.selection(),
        selection_before,
        "Mod+/ keeps the caret offset"
    );
    assert_eq!(
        s.scroll_anchor(),
        ScrollAnchor {
            byte_offset: 4,
            offset_in_item: 12.5
        }
    );
    assert_eq!(s.toggle_source_mode(), ViewMode::Live);
    assert_eq!(s.selection(), selection_before);
    assert!(s.block_index_for_byte(0) == 0);
    assert!(s.block_index_for_byte(s.text().len()) < s.ast().blocks.len());
}

#[test]
fn chinese_ime_composition_marks_and_commits_text() {
    let mut s = state("写");
    s.set_selection(Selection::collapsed("写".len()));
    replace_and_mark_text(&mut s, None, "shi", Some(0..3));
    assert_eq!(s.text(), "写shi");
    assert_eq!(s.ime().marked_range, Some(3..6));
    assert_eq!(marked_text_utf16(&s), Some(1..4));

    // Composition update replaces only the marked text.
    let marked = marked_text_utf16(&s);
    replace_and_mark_text(&mut s, marked, "shijie", Some(0..6));
    assert_eq!(s.text(), "写shijie");

    // Commit through replace_text with the marked range.
    let marked = marked_text_utf16(&s);
    replace_text(&mut s, marked, "世界");
    assert_eq!(s.text(), "写世界");
    assert!(!s.ime().is_marked());
    assert_eq!(s.selection(), Selection::collapsed("写世界".len()));
}

#[test]
fn ime_text_for_range_roundtrips_surrogates() {
    let mut s = state("a😀中");
    let (text, adjusted) = text_for_utf16_range(&s, 1..3);
    assert_eq!(text, "😀");
    assert_eq!(adjusted, 1..3);
    let (tail, adjusted) = text_for_utf16_range(&s, 3..10);
    assert_eq!(tail, "中");
    assert_eq!(adjusted, 3..4);
    // Programmatic editing keeps the Rope projection in sync.
    s.set_selection(Selection::collapsed(s.text().len()));
    s.insert_text("!");
    assert_eq!(s.text(), "a😀中!");
    assert_eq!(s.projected().len(), s.ast().blocks.len());
}

#[test]
fn source_mode_decoration_visual_uses_mono_font_and_syntax_marker() {
    let theme = theme();
    let mut s = state("# Title");
    s.set_mode(ViewMode::Source);
    let visual = build_source_row_visual(&s, 0, &theme);
    assert_eq!(visual.lines.len(), 1);
    assert_eq!(visual.lines[0].text, "# Title");
    assert_eq!(visual.lines[0].font_size, theme.typography.font_size_code);
    assert!(visual.lines[0].spans.iter().all(|sp| sp.mono));
    // Marker span (`# `) uses syntax_marker color.
    let first = &visual.lines[0].spans[0];
    assert_eq!(first.color, theme.syntax_marker);
    assert_eq!(first.range, 0..2);

    let mut code = state("```rust\nfn main() {}\n```");
    code.set_mode(ViewMode::Source);
    let fence = build_source_row_visual(&code, 0, &theme);
    assert_eq!(fence.lines[0].spans[0].color, theme.syntax_marker);
    let row1 = build_source_row_visual(&code, 1, &theme);
    assert!(
        row1.lines[0]
            .spans
            .iter()
            .any(|sp| sp.color == theme.syntax_keyword)
    );
}

#[test]
fn rows_and_keymap_smoke() {
    let theme = theme();
    let s = state("# h\n\n```rust\nlet x = 1;\n```\n");
    assert!(matches!(RowKind::LiveBlock(0), RowKind::LiveBlock(_)));
    // Live block visual lines are built through the public re-export path.
    let ast = s.ast();
    let visual = typort_editor::build_block_row_visual(&s.projected()[0], &ast.blocks[0], &theme);
    assert_eq!(visual.lines[0].text, "# h");
    assert!(!highlight_code("fn f() {}", Some("rust")).is_empty());
    assert!(!key_bindings().is_empty());
}

#[test]
fn collapsed_caret_toggle_bold_and_italic_safe_on_multibyte_text() {
    let mut s = state("你好");
    s.set_selection(Selection::collapsed(3));
    // Before the fix this sliced &str at a non-char-boundary and panicked.
    s.toggle_bold();
    assert_eq!(s.text(), "你****好");
    assert_eq!(s.selection(), Selection::collapsed(5));
    s.toggle_bold();
    assert_eq!(s.text(), "你好");
    assert_eq!(s.selection(), Selection::collapsed(3));

    s.toggle_italic();
    assert_eq!(s.text(), "你**好");
    assert_eq!(s.selection(), Selection::collapsed(4));
    s.toggle_italic();
    assert_eq!(s.text(), "你好");
    assert_eq!(s.selection(), Selection::collapsed(3));

    let mut emoji = state("😀");
    emoji.set_selection(Selection::collapsed(4));
    emoji.toggle_bold();
    assert_eq!(emoji.text(), "😀****");
    assert_eq!(emoji.selection(), Selection::collapsed(6));
    emoji.toggle_bold();
    assert_eq!(emoji.text(), "😀");
    assert_eq!(emoji.selection(), Selection::collapsed(4));

    // Text ending in `**` with an italic toggle must remove the intended pair.
    let mut trailing = state("你**");
    trailing.set_selection(Selection::collapsed(4));
    trailing.toggle_bold();
    assert_eq!(trailing.text(), "你******");
    trailing.toggle_bold();
    assert_eq!(trailing.text(), "你**");
}

#[test]
fn ime_preedit_undo_semantics_from_editor_state() {
    let mut s = state("你好");
    s.set_selection(Selection::collapsed(s.buffer().len_bytes()));
    replace_and_mark_text(&mut s, None, "shi", None);
    replace_and_mark_text(&mut s, None, "shijie", None);
    assert_eq!(s.buffer().undo_len(), 0);
    replace_text(&mut s, None, "世界");
    assert_eq!(s.text(), "你好世界");
    assert_eq!(s.buffer().undo_len(), 1);
    assert!(s.undo());
    assert_eq!(s.text(), "你好");
    assert_eq!(s.selection(), Selection::collapsed("你好".len()));
    assert!(s.redo());
    assert_eq!(s.text(), "你好世界");

    // Selection movement drops the mark; empty preedit cancels cleanly.
    s.set_selection(Selection::collapsed(0));
    replace_and_mark_text(&mut s, None, "abc", None);
    assert!(s.ime().is_marked());
    let undo_before = s.buffer().undo_len();
    replace_and_mark_text(&mut s, None, "", None);
    assert_eq!(s.buffer().undo_len(), undo_before);
    assert!(!s.ime().is_marked());
}

// ---- M2-2: immersion modes, smart editing, search, context menu ----------

use gpui::{point, px};
use typort_core::{SearchOptions, find_all};
use typort_editor::{
    CONTEXT_MENU_MIN_WIDTH, ContextMenuAction, ContextMenuController, ContextMenuState,
    EditorEvent, MenuEntry, apply_focus_dim, build_block_row_visual, context_menu_checked,
    context_menu_entries, context_menu_shortcut, context_menu_style, live_viewport_offset,
    paste_text, replace_text_input, search_highlight_color, search_highlight_runs,
    search_highlights_for_block, search_highlights_for_source_line, typewriter_scroll_target,
};

#[test]
fn focus_and_typewriter_modes_toggle_independently_and_stack() {
    let mut s = state("one\n\ntwo\n");
    assert!(!s.focus_mode());
    assert!(!s.typewriter_mode());

    assert!(s.toggle_focus_mode());
    assert!(s.focus_mode());
    assert!(!s.typewriter_mode());

    assert!(s.toggle_typewriter_mode());
    assert!(s.focus_mode());
    assert!(s.typewriter_mode());

    s.set_focus_mode(false);
    assert!(!s.focus_mode());
    assert!(s.typewriter_mode());

    s.set_typewriter_mode(false);
    s.set_focus_mode(true);
    assert!(s.focus_mode());
    assert!(!s.typewriter_mode());
}

#[test]
fn focus_mode_dims_non_active_blocks_with_theme_token() {
    let theme = theme();
    let doc = "# Title\n\nFirst para\n\nSecond para\n";
    let mut s = state(doc);
    let first_start = doc.find("First").unwrap();
    let second_start = doc.find("Second").unwrap();
    s.set_selection(Selection::collapsed(first_start));

    let active_index = s.active_block_index().unwrap();
    let other_index = s.block_index_for_byte(second_start);
    assert_ne!(active_index, other_index);

    // Off: every block is fully opaque.
    assert_eq!(s.block_opacity(active_index, &theme), 1.0);
    assert_eq!(s.block_opacity(other_index, &theme), 1.0);

    s.toggle_focus_mode();
    assert_eq!(s.block_opacity(active_index, &theme), 1.0);
    assert_eq!(
        s.block_opacity(other_index, &theme),
        theme.focus_dim_opacity
    );

    let ast = s.ast();
    let active = build_block_row_visual(
        &s.projected()[active_index],
        &ast.blocks[active_index],
        &theme,
    );
    let mut dimmed = build_block_row_visual(
        &s.projected()[other_index],
        &ast.blocks[other_index],
        &theme,
    );
    let active_before = active.clone();
    let original_color = dimmed.lines[0].spans[0].color;
    let original_bg = dimmed.background;

    apply_focus_dim(&mut dimmed, s.block_opacity(other_index, &theme));
    assert_eq!(active, active_before);
    assert_eq!(active.dim_opacity, 1.0);
    assert_eq!(dimmed.dim_opacity, theme.focus_dim_opacity);
    let dim_color = dimmed.lines[0].spans[0].color;
    assert_eq!(dim_color.r, original_color.r);
    assert_eq!(dim_color.g, original_color.g);
    assert_eq!(dim_color.b, original_color.b);
    let expected_alpha = (f32::from(original_color.a) * theme.focus_dim_opacity)
        .round()
        .clamp(0.0, 255.0) as u8;
    assert_eq!(dim_color.a, expected_alpha);
    assert!(dim_color.a < original_color.a);
    if let (Some(before), Some(after)) = (original_bg, dimmed.background) {
        assert!(after.a < before.a);
    }
}

#[test]
fn typewriter_scroll_target_centres_block_and_clamps_to_content() {
    // Block centre at 550 in a 400px viewport -> scroll top 350.
    assert!((typewriter_scroll_target(500.0, 100.0, 400.0, 2000.0) - 350.0).abs() < 1e-3);
    // Near the top the target clamps to 0.
    assert_eq!(typewriter_scroll_target(0.0, 40.0, 400.0, 2000.0), 0.0);
    // Near the bottom it clamps to content_height - viewport_height.
    assert_eq!(
        typewriter_scroll_target(1900.0, 100.0, 400.0, 2000.0),
        1600.0
    );
    // Content shorter than the viewport cannot scroll at all.
    assert_eq!(typewriter_scroll_target(50.0, 20.0, 400.0, 300.0), 0.0);
}

#[test]
fn scroll_to_byte_and_viewport_reporting_work_in_live_and_source_modes() {
    let doc = "intro\n```\ncode line\nmore code\n```\noutro\n";
    let target = doc.find("more code").unwrap();
    let mut s = state(doc);

    // Live mode: target inside the fenced code block (block index 1).
    assert_eq!(s.mode(), ViewMode::Live);
    assert_eq!(s.scroll_target_item(target), 1);
    assert_eq!(
        s.viewport_anchor_for_offset(target),
        doc.find("```").unwrap()
    );

    s.scroll_to_byte(target, true);
    assert_eq!(s.selection(), Selection::collapsed(target));
    assert_eq!(s.pending_scroll(), Some(target));
    assert_eq!(s.take_pending_scroll(), Some(target));
    assert_eq!(s.take_pending_scroll(), None);
    assert_eq!(s.poll_viewport_event(), Some(doc.find("```").unwrap()));
    assert_eq!(s.poll_viewport_event(), None);

    // Live: moving the caret inside the same block does not re-emit.
    s.set_selection(Selection::collapsed(target + 1));
    assert_eq!(s.poll_viewport_event(), None);
    // Moving to outro changes the block.
    let outro = doc.rfind("outro").unwrap();
    s.set_selection(Selection::collapsed(outro));
    assert_eq!(s.poll_viewport_event(), Some(outro));

    // Source mode: same byte maps to source line 3 and its line start.
    s.set_mode(ViewMode::Source);
    assert_eq!(s.scroll_target_item(target), 3);
    assert_eq!(
        s.viewport_anchor_for_offset(target),
        doc.find("more code").unwrap()
    );
    let _ = s.poll_viewport_event();
    s.scroll_to_byte(target, true);
    assert_eq!(s.selection(), Selection::collapsed(target));
    assert_eq!(s.pending_scroll(), Some(target));
    assert_eq!(
        s.poll_viewport_event(),
        Some(doc.find("more code").unwrap())
    );

    // select == false scrolls without moving the caret.
    let caret_before = s.selection();
    s.scroll_to_byte(outro, false);
    assert_eq!(s.selection(), caret_before);
    assert_eq!(s.pending_scroll(), Some(outro));
    assert_eq!(s.poll_viewport_event(), Some(outro));

    // Throttled viewport events also respond to pure scrolling.
    s.set_viewport_byte_from_scroll(target);
    assert_eq!(
        s.poll_viewport_event(),
        Some(doc.find("more code").unwrap())
    );

    // Event variant carries the byte offset.
    let event = EditorEvent::ViewportByteChanged(42);
    assert!(matches!(event, EditorEvent::ViewportByteChanged(42)));
}

#[test]
fn search_highlights_map_to_live_display_and_source_line_ranges() {
    let theme = theme();
    let doc = "**bold** x\nsecond bold line\n";
    let mut s = state(doc);
    let matches = find_all(s.text(), "bold", SearchOptions::default()).unwrap();
    assert_eq!(matches.len(), 2);
    s.set_search_highlights(matches.clone(), Some(1));
    assert_eq!(s.search_matches().len(), 2);
    assert_eq!(s.active_search_index(), Some(1));

    // Out-of-range active index is dropped.
    s.set_search_highlights(matches.clone(), Some(9));
    assert_eq!(s.active_search_index(), None);

    s.set_search_highlights(matches.clone(), Some(0));
    // Move the caret out of block 0 so Live preview conceals its `**`
    // markers: buffer 2..6 -> display 0..4.
    s.set_selection(Selection::collapsed(doc.len()));
    let block0 = &s.projected()[0];
    let live = search_highlights_for_block(block0, s.search_matches(), s.active_search_index());
    assert_eq!(live.matches, vec![0..4]);
    assert_eq!(live.active, Some(0..4));

    let block1_index = s.block_index_for_byte(matches[1].range.start);
    let block1 = &s.projected()[block1_index];
    let other = search_highlights_for_block(block1, s.search_matches(), s.active_search_index());
    let expected_local_start = matches[1].range.start - block1.block_range.start;
    assert_eq!(
        other.matches,
        vec![expected_local_start..expected_local_start + 4]
    );
    assert_eq!(other.active, None);

    // Source mode highlights in per-line local byte space.
    s.set_mode(ViewMode::Source);
    let line1 = matches[1].line;
    let line_range = s.buffer().line_range(line1);
    s.set_search_highlights(matches.clone(), Some(1));
    let source_hl = search_highlights_for_source_line(&line_range, s.search_matches(), Some(1));
    let line_local = matches[1].range.start - line_range.start;
    assert_eq!(source_hl.matches, vec![line_local..line_local + 4]);
    assert_eq!(source_hl.active, Some(line_local..line_local + 4));

    // Colors come straight from ThemeTokens.
    assert_eq!(search_highlight_color(false, &theme), theme.search_match_bg);
    assert_eq!(
        search_highlight_color(true, &theme),
        theme.search_match_active_bg
    );
}

#[test]
fn smart_enter_continues_list_and_quote_and_exits_empty_items() {
    let mut s = state("- one");
    s.set_selection(Selection::collapsed(s.text().len()));
    s.insert_newline();
    assert_eq!(s.text(), "- one\n- ");
    assert_eq!(s.selection(), Selection::collapsed(s.text().len()));

    s.insert_newline();
    assert_eq!(s.text(), "- one\n");

    let mut ordered = state("1. first");
    ordered.set_selection(Selection::collapsed(ordered.text().len()));
    ordered.insert_newline();
    assert_eq!(ordered.text(), "1. first\n2. ");

    let mut quote = state("> quoted");
    quote.set_selection(Selection::collapsed(quote.text().len()));
    quote.insert_newline();
    assert_eq!(quote.text(), "> quoted\n> ");
}

#[test]
fn smart_tab_and_backspace_edit_blocks() {
    let mut s = state("- one");
    s.set_selection(Selection::collapsed(s.text().len()));
    assert!(s.indent_line());
    assert_eq!(s.text(), "  - one");
    assert!(s.outdent_line());
    assert_eq!(s.text(), "- one");
    // Plain paragraphs have no list prefix to indent.
    let mut plain = state("plain");
    plain.set_selection(Selection::collapsed(plain.text().len()));
    assert!(!plain.indent_line());
    assert_eq!(plain.text(), "plain");

    // Backspace on an empty list item exits the block.
    let mut empty = state("one\n- ");
    empty.set_selection(Selection::collapsed(empty.text().len()));
    empty.backspace();
    assert_eq!(empty.text(), "one\n");
    assert_eq!(empty.selection(), Selection::collapsed(4));

    // Backspace between an adjacent empty pair removes both characters.
    let mut pair = state("()");
    pair.set_selection(Selection::collapsed(1));
    pair.backspace();
    assert_eq!(pair.text(), "");
    assert_eq!(pair.selection(), Selection::collapsed(0));
}

#[test]
fn auto_pair_typing_wraps_skips_and_guards_ime_preedit() {
    // Typing an opening symbol inserts the pair with the caret in the middle.
    let mut s = state("");
    replace_text_input(&mut s, None, "(");
    assert_eq!(s.text(), "()");
    assert_eq!(s.selection(), Selection::collapsed(1));
    // Typing the closing symbol skips over the existing one.
    replace_text_input(&mut s, None, ")");
    assert_eq!(s.text(), "()");
    assert_eq!(s.selection(), Selection::collapsed(2));

    // Typing an opening symbol over a selection wraps it.
    let mut wrap = state("word");
    wrap.set_selection(Selection { anchor: 0, head: 4 });
    replace_text_input(&mut wrap, None, "(");
    assert_eq!(wrap.text(), "(word)");
    assert_eq!(wrap.selection(), Selection { anchor: 1, head: 5 });

    // IME pre-edit: marking text disables auto-pair on commit.
    let mut ime = state("");
    replace_and_mark_text(&mut ime, None, "(", None);
    assert!(ime.ime().is_marked());
    assert_eq!(ime.text(), "(");
    replace_text_input(&mut ime, None, "(");
    assert!(!ime.ime().is_marked());
    assert_eq!(ime.text(), "(");

    // Smart keys are inert while a composition is marked.
    let mut composing = state("-");
    composing.set_selection(Selection::collapsed(1));
    replace_and_mark_text(&mut composing, None, "x", None);
    assert!(composing.ime().is_marked());
    assert!(!composing.indent_line());
    assert!(!composing.outdent_line());
    composing.insert_newline();
    // Pre-edit committed as text, no list continuation marker added.
    assert_eq!(composing.text(), "-x\n");
    assert!(!composing.ime().is_marked());
}

#[test]
fn context_menu_entries_style_and_lifecycle_follow_theme_tokens() {
    let actions: Vec<ContextMenuAction> = context_menu_entries()
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { action, .. } => Some(*action),
            MenuEntry::Separator => None,
        })
        .collect();
    for required in [
        ContextMenuAction::Bold,
        ContextMenuAction::Italic,
        ContextMenuAction::Link,
        ContextMenuAction::Heading(1),
        ContextMenuAction::Heading(2),
        ContextMenuAction::Heading(3),
        ContextMenuAction::Paragraph,
        ContextMenuAction::Cut,
        ContextMenuAction::Copy,
        ContextMenuAction::Paste,
        ContextMenuAction::ToggleSourceMode,
        ContextMenuAction::ToggleFocusMode,
        ContextMenuAction::ToggleTypewriterMode,
    ] {
        assert!(actions.contains(&required), "missing {required:?}");
    }
    assert_eq!(actions.len(), 13);
    assert_eq!(
        context_menu_entries()
            .iter()
            .filter(|entry| matches!(entry, MenuEntry::Separator))
            .count(),
        2
    );
    assert_eq!(CONTEXT_MENU_MIN_WIDTH, 220.0);

    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = ThemeTokens::for_mode(mode);
        let style = context_menu_style(&theme);
        assert_eq!(style.background, theme.bg_elevated);
        assert_eq!(style.border, theme.border);
        assert_eq!(style.border_width, theme.border_width);
        assert_eq!(style.border_width, 1.0);
        assert_eq!(style.radius, theme.radius_panel);
        assert_eq!(style.radius, 8.0);
        assert_eq!(style.text_primary, theme.text_primary);
        assert_eq!(style.text_secondary, theme.text_tertiary);
        assert_eq!(style.accent, theme.accent);
        assert_eq!(style.hover_bg, theme.bg_hover);
        assert_eq!(style.active_bg, theme.bg_active);
        assert_eq!(style.separator, theme.border_subtle);
        assert_eq!(style.padding, theme.spacing.xs);
        assert_eq!(style.item_padding_x, theme.spacing.sm);
        assert_eq!(style.font_size, theme.typography.font_size_ui);
        assert_eq!(style.font_weight, theme.typography.font_weight_regular);
    }

    assert_eq!(
        context_menu_checked(
            ContextMenuAction::ToggleSourceMode,
            ViewMode::Source,
            false,
            false
        ),
        Some(true)
    );
    assert_eq!(
        context_menu_checked(
            ContextMenuAction::ToggleFocusMode,
            ViewMode::Live,
            true,
            false
        ),
        Some(true)
    );
    assert_eq!(
        context_menu_checked(
            ContextMenuAction::ToggleTypewriterMode,
            ViewMode::Live,
            false,
            true
        ),
        Some(true)
    );
    assert_eq!(
        context_menu_checked(ContextMenuAction::Bold, ViewMode::Live, true, true),
        None
    );
    assert_eq!(
        context_menu_shortcut(ContextMenuAction::ToggleFocusMode, true).as_deref(),
        Some("F8")
    );
    assert_eq!(
        context_menu_shortcut(ContextMenuAction::ToggleTypewriterMode, false).as_deref(),
        Some("F9")
    );
    assert_eq!(
        context_menu_shortcut(ContextMenuAction::Bold, true).as_deref(),
        Some("⌘B")
    );
    assert_eq!(
        context_menu_shortcut(ContextMenuAction::Bold, false).as_deref(),
        Some("Ctrl+B")
    );

    let mut controller = ContextMenuController::default();
    assert!(!controller.is_open());
    assert_eq!(controller.state(), None);
    assert!(!controller.close());
    let position = point(px(12.0), px(34.0));
    controller.open_at(position);
    assert!(controller.is_open());
    assert_eq!(controller.state().unwrap().position(), position);
    assert_eq!(ContextMenuState::new(position).position(), position);
    // Close reports focus restoration needed exactly once.
    assert!(controller.close());
    assert!(!controller.is_open());
    assert!(!controller.close());
}

#[test]
fn typewriter_center_request_stays_pending_until_row_is_laid_out() {
    let doc = "one\n\ntwo\n\nthree";
    let mut s = state(doc);
    let second = doc.find("two").unwrap();
    s.set_selection(Selection::collapsed(second));

    // Selecting while typewriter mode is off never arms a request.
    assert!(!s.typewriter_center_pending());
    assert!(!s.resolve_typewriter_center(true));

    // Turning typewriter mode on arms a request that stays pending until the
    // target row has been laid out (prepaint), then resolves exactly once.
    s.set_typewriter_mode(true);
    assert!(s.typewriter_center_pending());
    assert!(!s.resolve_typewriter_center(false));
    assert!(s.typewriter_center_pending());
    assert!(s.resolve_typewriter_center(true));
    assert!(!s.typewriter_center_pending());
    assert!(!s.resolve_typewriter_center(true));

    // Enter that adds a new block re-arms the request; the new row is not in
    // the layout cache yet, so it waits until prepaint reports the row ready.
    s.set_selection(Selection::collapsed(s.text().len()));
    assert!(s.resolve_typewriter_center(true));
    s.insert_newline();
    assert!(s.typewriter_center_pending());
    assert!(!s.resolve_typewriter_center(false));
    assert!(s.resolve_typewriter_center(true));

    // scroll_to_byte(_, true) moves the caret and requests recentring;
    // scroll_to_byte(_, false) only scrolls and leaves the request untouched.
    let target = s.text().find("one").unwrap();
    s.scroll_to_byte(target, true);
    assert!(s.typewriter_center_pending());
    assert!(s.resolve_typewriter_center(true));
    s.scroll_to_byte(target, false);
    assert!(!s.typewriter_center_pending());

    // Mode switches re-arm; disabling typewriter mode cancels the request.
    s.set_selection(Selection::collapsed(s.text().len()));
    assert!(s.resolve_typewriter_center(true));
    s.toggle_source_mode();
    assert!(s.typewriter_center_pending());
    assert!(s.resolve_typewriter_center(true));
    s.set_typewriter_mode(false);
    assert!(!s.typewriter_center_pending());
    assert!(!s.resolve_typewriter_center(true));
    assert!(s.toggle_typewriter_mode());
    assert!(s.typewriter_center_pending());
    assert!(!s.toggle_typewriter_mode());
    assert!(!s.typewriter_center_pending());
}

#[test]
fn live_viewport_offset_clamps_end_of_list_to_last_block() {
    let doc = "first\n\nsecond\n\nthird\n";
    let mut s = state(doc);
    let last_start = s.ast().blocks.last().unwrap().range.start;
    {
        let blocks = &s.ast().blocks;
        assert!(blocks.len() >= 3);
        assert_eq!(live_viewport_offset(blocks, 0), blocks[0].range.start);
        assert_eq!(live_viewport_offset(blocks, blocks.len() - 1), last_start);
        // GPUI reports item_ix == blocks.len() when scrolled to the very
        // bottom; the reported offset must clamp to the last block instead of
        // byte 0.
        assert_eq!(live_viewport_offset(blocks, blocks.len()), last_start);
        assert_ne!(live_viewport_offset(blocks, blocks.len()), 0);
        assert_eq!(live_viewport_offset(blocks, blocks.len() + 7), last_start);
    }
    // Empty document has no block to report.
    assert_eq!(live_viewport_offset(&[], 0), 0);

    // The pure state path stays consistent with the clamped offset.
    let _ = s.poll_viewport_event();
    let count = s.ast().blocks.len();
    let offset = live_viewport_offset(&s.ast().blocks, count);
    s.set_viewport_byte_from_scroll(offset);
    assert_eq!(s.poll_viewport_event(), Some(last_start));
}

#[test]
fn closer_skip_advances_caret_without_dirtying_version_or_undo() {
    let mut s = state("");
    replace_text_input(&mut s, None, "(");
    assert_eq!(s.text(), "()");
    assert_eq!(s.selection(), Selection::collapsed(1));
    assert_eq!(s.buffer().version(), 1);
    assert_eq!(s.buffer().undo_len(), 1);

    // Typing the closing symbol over the existing one only advances the caret:
    // no version bump (file stays clean) and no empty undo transaction.
    replace_text_input(&mut s, None, ")");
    assert_eq!(s.text(), "()");
    assert_eq!(s.selection(), Selection::collapsed(2));
    assert_eq!(s.buffer().version(), 1);
    assert_eq!(s.buffer().undo_len(), 1);

    // A real edit afterwards still bumps version and undo as usual.
    replace_text_input(&mut s, None, "x");
    assert_eq!(s.text(), "()x");
    assert_eq!(s.buffer().version(), 2);
    assert_eq!(s.buffer().undo_len(), 2);
}

#[test]
fn paste_never_triggers_auto_pair_completion() {
    // Pasting an opening symbol inserts it verbatim (no paired close).
    let mut s = state("");
    paste_text(&mut s, "(");
    assert_eq!(s.text(), "(");
    assert_eq!(s.selection(), Selection::collapsed(1));
    paste_text(&mut s, "\"");
    assert_eq!(s.text(), "(\"");
    assert_eq!(s.selection(), Selection::collapsed(2));

    // Pasting over a selection replaces it verbatim without wrapping.
    let mut t = state("word");
    t.set_selection(Selection { anchor: 0, head: 4 });
    paste_text(&mut t, "*");
    assert_eq!(t.text(), "*");
    assert_eq!(t.selection(), Selection::collapsed(1));
    assert_eq!(t.buffer().undo_len(), 1);

    // Typing still goes through auto-pair.
    let mut typed = state("");
    replace_text_input(&mut typed, None, "(");
    assert_eq!(typed.text(), "()");
    assert_eq!(typed.selection(), Selection::collapsed(1));
}

#[test]
fn active_search_highlight_paints_once_with_emphasis_color() {
    let theme = theme();
    let matches = vec![0..4, 10..14, 20..24];
    let runs = search_highlight_runs(&matches, Some(10..14), &theme);
    assert_eq!(runs.len(), 3, "active hit must not add a duplicate run");
    assert_eq!(
        runs.iter().filter(|(range, _)| *range == (10..14)).count(),
        1
    );
    for (range, color) in &runs {
        if *range == (10..14) {
            assert_eq!(*color, theme.search_match_active_bg);
            assert_ne!(*color, theme.search_match_bg);
        } else {
            assert_eq!(*color, theme.search_match_bg);
        }
    }

    // Without an active hit every match is a regular run.
    let all_regular = search_highlight_runs(&matches, None, &theme);
    assert_eq!(all_regular.len(), 3);
    assert!(
        all_regular
            .iter()
            .all(|(_, color)| *color == theme.search_match_bg)
    );

    // A regular hit overlapping the active range is suppressed as well, so
    // semi-transparent tokens are never alpha-blended twice.
    let overlapping = search_highlight_runs(&matches, Some(2..12), &theme);
    assert_eq!(overlapping.len(), 2);
    assert_eq!(
        overlapping
            .iter()
            .filter(|(range, _)| *range == (2..12))
            .count(),
        1
    );
    assert!(overlapping.contains(&(20..24, theme.search_match_bg)));
    assert!(overlapping.contains(&(2..12, theme.search_match_active_bg)));
}
