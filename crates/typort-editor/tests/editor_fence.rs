//! Issue #5 regression tests: backtick run typing, fenced code block Enter /
//! Backspace and cursor mapping through the editor's real input entry points.

use typort_core::Selection;
use typort_editor::{EditorState, replace_text_input};

fn state(text: &str) -> EditorState {
    EditorState::new(text)
}

#[test]
fn typing_three_backticks_in_editor_never_produces_four() {
    for (initial, expected) in [("", "```"), ("  ", "  ```"), ("> ", "> ```")] {
        let mut s = state(initial);
        s.set_selection(Selection::collapsed(initial.len()));
        for _ in 0..3 {
            replace_text_input(&mut s, None, "`");
        }
        assert_eq!(s.text(), expected, "initial={initial:?}");
        assert_eq!(s.selection(), Selection::collapsed(expected.len()));
        assert_eq!(s.text().matches('`').count(), 3, "initial={initial:?}");
    }

    // A fourth typed backtick just extends the run by one.
    let mut s = state("");
    for _ in 0..4 {
        replace_text_input(&mut s, None, "`");
    }
    assert_eq!(s.text(), "````");
    assert_eq!(s.selection(), Selection::collapsed(4));

    // Language name keeps flowing after the opener.
    let mut lang = state("");
    for ch in ["`", "`", "`", "r", "u", "s", "t"] {
        replace_text_input(&mut lang, None, ch);
    }
    assert_eq!(lang.text(), "```rust");
    assert_eq!(lang.selection(), Selection::collapsed(7));
}

#[test]
fn enter_after_fence_opener_auto_closes_and_keeps_caret_mapped() {
    let mut s = state("```bash");
    s.set_selection(Selection::collapsed(s.text().len()));
    s.insert_newline();
    assert_eq!(s.text(), "```bash\n\n```");
    assert_eq!(s.selection(), Selection::collapsed(8));

    // The auto-closed fence is a single block with identity cursor mapping.
    let block = s.projected().first().cloned().unwrap();
    assert_eq!(block.display_text, "```bash\n\n```");
    assert_eq!(block.offset_map.buffer_to_display(8), 8);
    assert_eq!(block.offset_map.display_to_buffer(8), 8);

    // Typing code lands inside the fence body.
    replace_text_input(&mut s, None, "echo hi");
    assert_eq!(s.text(), "```bash\necho hi\n```");
    assert_eq!(s.selection(), Selection::collapsed(15));

    // Indentation and quote prefixes are preserved on both fence lines.
    let mut indented = state("  ```");
    indented.set_selection(Selection::collapsed(5));
    indented.insert_newline();
    assert_eq!(indented.text(), "  ```\n  \n  ```");
    assert_eq!(indented.selection(), Selection::collapsed(8));

    let mut quoted = state("> ```bash");
    quoted.set_selection(Selection::collapsed(quoted.text().len()));
    quoted.insert_newline();
    assert_eq!(quoted.text(), "> ```bash\n> \n> ```");
    assert_eq!(quoted.selection(), Selection::collapsed(12));

    // CRLF documents keep their line ending style.
    let mut crlf = state("title\r\n```rust");
    crlf.set_selection(Selection::collapsed(crlf.text().len()));
    crlf.insert_newline();
    assert_eq!(crlf.text(), "title\r\n```rust\r\n\r\n```");
    assert_eq!(crlf.selection(), Selection::collapsed(16));

    // An existing closing fence below means plain newline behavior.
    let mut existing = state("```\ncode\n```");
    existing.set_selection(Selection::collapsed(3));
    existing.insert_newline();
    assert_eq!(existing.text(), "```\n\ncode\n```");
    assert_eq!(existing.selection(), Selection::collapsed(4));
}

#[test]
fn backspace_on_backtick_fences_leaves_no_orphans() {
    let mut s = state("");
    for _ in 0..3 {
        replace_text_input(&mut s, None, "`");
    }
    assert_eq!(s.text(), "```");
    s.backspace();
    assert_eq!(s.text(), "``");
    assert_eq!(s.selection(), Selection::collapsed(2));
    s.backspace();
    assert_eq!(s.text(), "`");
    assert_eq!(s.selection(), Selection::collapsed(1));
    s.backspace();
    assert_eq!(s.text(), "");
    assert_eq!(s.selection(), Selection::collapsed(0));

    // An empty single-backtick pair still deletes symmetrically.
    let mut pair = state("");
    replace_text_input(&mut pair, None, "`");
    assert_eq!(pair.text(), "``");
    assert_eq!(pair.selection(), Selection::collapsed(1));
    pair.backspace();
    assert_eq!(pair.text(), "");
    assert_eq!(pair.selection(), Selection::collapsed(0));

    // Backspacing the auto-closed body line joins it back into the opener.
    let mut closed = state("```");
    closed.set_selection(Selection::collapsed(3));
    closed.insert_newline();
    assert_eq!(closed.text(), "```\n\n```");
    closed.backspace();
    assert_eq!(closed.text(), "```\n```");
    assert_eq!(closed.selection(), Selection::collapsed(3));
}

#[test]
fn quoted_and_indented_fences_keep_editor_behaviour_consistent() {
    // Existing quoted closing fence: Enter inserts a plain newline.
    let mut quoted = state("> ```bash\n> hi\n> ```");
    quoted.set_selection(Selection::collapsed(9));
    quoted.insert_newline();
    assert_eq!(quoted.text(), "> ```bash\n> \n> hi\n> ```");
    assert_eq!(quoted.selection(), Selection::collapsed(12));

    // Caret on a closing fence line (inside the open fence) never auto-closes.
    let input = "```bash\necho hi\n```";
    let mut closed = state(input);
    closed.set_selection(Selection::collapsed(input.len()));
    closed.insert_newline();
    assert_eq!(closed.text(), "```bash\necho hi\n```\n");
    assert_eq!(closed.selection(), Selection::collapsed(input.len() + 1));

    // Typing a backtick inside a quoted fence body stays verbatim.
    let mut body = state("> ```\n> code\n> ```");
    body.set_selection(Selection::collapsed(12));
    replace_text_input(&mut body, None, "`");
    assert_eq!(body.text(), "> ```\n> code`\n> ```");
    assert_eq!(body.selection(), Selection::collapsed(13));
}

#[test]
fn backticks_inside_fence_are_not_auto_paired_in_editor() {
    let mut s = state("```\ncode\n```");
    s.set_selection(Selection::collapsed(4));
    replace_text_input(&mut s, None, "`");
    assert_eq!(s.text(), "```\n`code\n```");
    assert_eq!(s.selection(), Selection::collapsed(5));

    // Still inside the fence: a second backtick stays verbatim too.
    replace_text_input(&mut s, None, "`");
    assert_eq!(s.text(), "```\n``code\n```");
    assert_eq!(s.selection(), Selection::collapsed(6));
}
