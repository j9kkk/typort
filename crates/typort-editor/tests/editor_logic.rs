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
