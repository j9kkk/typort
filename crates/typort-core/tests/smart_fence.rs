//! Backtick auto-pairing, fenced code block Enter/Backspace and cursor-mapping
//! regression tests (issue #5).

use typort_core::{
    Selection, SmartEdit, auto_pair_char, parse_document, project_document, smart_backspace,
    smart_enter,
};

fn caret(offset: usize) -> Selection {
    Selection::collapsed(offset)
}

fn apply(text: &str, edit: SmartEdit) -> (String, Selection) {
    let mut out = String::with_capacity(text.len() + edit.op.inserted.len());
    out.push_str(&text[..edit.op.range.start]);
    out.push_str(&edit.op.inserted);
    out.push_str(&text[edit.op.range.end..]);
    (out, edit.selection)
}

/// Simulate typing one character: `auto_pair_char` when it proposes an edit,
/// otherwise a plain single-character insertion (the editor's default path).
fn type_char(text: &str, offset: usize, ch: char) -> (String, usize) {
    match auto_pair_char(text, caret(offset), ch) {
        Some(edit) => {
            let (next, sel) = apply(text, edit);
            (next, sel.head)
        }
        None => {
            let mut out = String::with_capacity(text.len() + ch.len_utf8());
            out.push_str(&text[..offset]);
            out.push(ch);
            out.push_str(&text[offset..]);
            (out, offset + ch.len_utf8())
        }
    }
}

fn type_str(text: &str, offset: usize, typed: &str) -> (String, usize) {
    let mut cur = text.to_string();
    let mut at = offset;
    for ch in typed.chars() {
        let (next, next_at) = type_char(&cur, at, ch);
        cur = next;
        at = next_at;
    }
    (cur, at)
}

/// Simulate Backspace: `smart_backspace` when it proposes an edit, otherwise
/// default single-character deletion.
fn backspace(text: &str, offset: usize) -> (String, usize) {
    if let Some(edit) = smart_backspace(text, caret(offset)) {
        let (next, sel) = apply(text, edit);
        return (next, sel.head);
    }
    if offset == 0 {
        return (text.to_string(), 0);
    }
    let prev = text[..offset]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0);
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..prev]);
    out.push_str(&text[offset..]);
    (out, prev)
}

#[test]
fn typing_three_backticks_never_yields_four() {
    // Step by step: `` `|` `` -> skip closer -> `` ``| `` -> `` ```| ``.
    let (text, at) = type_char("", 0, '`');
    assert_eq!((text.as_str(), at), ("``", 1));
    let (text, at) = type_char(&text, at, '`');
    assert_eq!((text.as_str(), at), ("``", 2));
    let (text, at) = type_char(&text, at, '`');
    assert_eq!((text.as_str(), at), ("```", 3));

    // Fresh line, indented line and quoted line all end at exactly three.
    for prefix in ["", "  ", "> ", "> > ", "\t  "] {
        let (text, at) = type_str(prefix, prefix.len(), "```");
        assert_eq!(text, format!("{prefix}```"), "prefix={prefix:?}");
        assert_eq!(at, prefix.len() + 3, "prefix={prefix:?}");
        assert_eq!(text.matches('`').count(), 3, "prefix={prefix:?}");
    }

    // A fourth backtick extends the run by exactly one: no pairing at all.
    let (text, at) = type_str("", 0, "````");
    assert_eq!(text, "````");
    assert_eq!(at, 4);

    // Typing a third backtick in front of a leftover closer absorbs it.
    let (text, at) = type_char("```", 2, '`');
    assert_eq!((text.as_str(), at), ("```", 3));

    // Language name continues smoothly after the fence opener.
    let (text, at) = type_str("", 0, "```rust");
    assert_eq!(text, "```rust");
    assert_eq!(at, 7);
}

#[test]
fn inline_code_pairing_and_closer_skip_still_work() {
    let (text, at) = type_str("", 0, "`code`");
    assert_eq!(text, "`code`");
    assert_eq!(at, 6);

    // The closing backtick steps over the auto-inserted closer.
    let (text, at) = type_char("code", 4, '`');
    assert_eq!((text.as_str(), at), ("code``", 5));
    let (text, at) = type_char(&text, at, '`');
    assert_eq!((text.as_str(), at), ("code``", 6));

    // Non-backtick pairs are unaffected.
    let (text, at) = type_char("", 0, '(');
    assert_eq!((text.as_str(), at), ("()", 1));
}

#[test]
fn backtick_inside_code_fence_is_inserted_verbatim() {
    // Closed fence body: the blank auto-closed line takes one backtick.
    let (text, at) = type_str("```\n\n```", 4, "`");
    assert_eq!(text, "```\n`\n```");
    assert_eq!(at, 5);

    // Closed fence body: a backtick after code never opens an inline pair.
    let (text, at) = type_char("```bash\ncode\n```", 12, '`');
    assert_eq!(text, "```bash\ncode`\n```");
    assert_eq!(at, 13);

    // Unclosed fence body.
    let (text, at) = type_char("```\ncode", 8, '`');
    assert_eq!(text, "```\ncode`");
    assert_eq!(at, 9);

    // Tilde fence body is treated the same way.
    let (text, at) = type_char("~~~\ncode\n~~~", 8, '`');
    assert_eq!(text, "~~~\ncode`\n~~~");
    assert_eq!(at, 9);

    // Outside the fence (after it closes) backticks pair again.
    let text = "```\ncode\n```\n\nafter";
    let (out, at) = type_char(text, text.len(), '`');
    assert_eq!(out, "```\ncode\n```\n\nafter``");
    assert_eq!(at, text.len() + 1);
}

#[test]
fn smart_enter_auto_closes_fence_opener() {
    let cases = [
        ("```", "```\n\n```", 4usize),
        ("```bash", "```bash\n\n```", 8),
        ("  ```rust", "  ```rust\n  \n  ```", 12),
        ("> ```bash", "> ```bash\n> \n> ```", 12),
        ("````", "````\n\n````", 5),
    ];
    for (input, expected, expected_caret) in cases {
        let edit = smart_enter(input, caret(input.len())).expect(input);
        let (text, sel) = apply(input, edit);
        assert_eq!(text, expected, "input={input}");
        assert_eq!(sel, caret(expected_caret), "input={input}");
        // The caret sits at the end of the blank code line that carries the
        // same indent/quote prefix as the opener.
        let prefix = &input[..input.find('`').unwrap()];
        let blank_start = text[..expected_caret].rfind('\n').unwrap() + 1;
        assert_eq!(
            &text[blank_start..expected_caret],
            prefix,
            "blank code line must keep the opener prefix (input={input})"
        );
    }
}

#[test]
fn smart_enter_auto_close_preserves_crlf_and_following_text() {
    // Document already uses CRLF: the inserted fence lines do too.
    let input = "title\r\n```bash";
    let edit = smart_enter(input, caret(input.len())).unwrap();
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "title\r\n```bash\r\n\r\n```");
    assert_eq!(sel, caret(input.len() + 2));
    assert!(
        !text.contains("\n\n"),
        "no bare LF may leak into a CRLF doc"
    );

    // The current line's own CRLF terminator is reused as well.
    let input = "```\r\nnext";
    let edit = smart_enter(input, caret(3)).unwrap();
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "```\r\n\r\n```\r\nnext");
    assert_eq!(sel, caret(5));

    // Trailing text without a closing fence still gets the auto-closed block.
    let edit = smart_enter("```\ncode", caret(3)).unwrap();
    let (text, sel) = apply("```\ncode", edit);
    assert_eq!(text, "```\n\n```\ncode");
    assert_eq!(sel, caret(4));
}

#[test]
fn smart_enter_leaves_fences_alone_when_not_applicable() {
    // A closing fence already exists below.
    assert!(smart_enter("```\ncode\n```", caret(3)).is_none());
    assert!(smart_enter("```bash\n```", caret(7)).is_none());
    assert!(smart_enter("````\n````\nx", caret(4)).is_none());

    // Not a pure opener line: extra info, mid-line caret, too few backticks.
    assert!(smart_enter("```rust!", caret(8)).is_none());
    assert!(smart_enter("``` a", caret(5)).is_none());
    assert!(smart_enter("```bash", caret(4)).is_none());
    assert!(smart_enter("``", caret(2)).is_none());

    // Regular lines keep their existing behavior.
    assert!(smart_enter("plain text", caret(10)).is_none());
    let edit = smart_enter("- item", caret(6)).unwrap();
    let (text, _) = apply("- item", edit);
    assert_eq!(text, "- item\n- ");
}

#[test]
fn smart_backspace_deletes_fence_ticks_one_at_a_time() {
    // Deleting a three-backtick fence goes tick by tick and leaves no orphan.
    let (text, at) = backspace("```", 3);
    assert_eq!((text.as_str(), at), ("``", 2));
    let (text, at) = backspace(&text, at);
    assert_eq!((text.as_str(), at), ("`", 1));
    let (text, at) = backspace(&text, at);
    assert_eq!((text.as_str(), at), ("", 0));

    // Backspace in the middle of a fence run removes only one character
    // instead of collapsing the pair and leaving a lone backtick behind.
    let (text, at) = backspace("```", 2);
    assert_eq!((text.as_str(), at), ("``", 1));

    // The empty inline-code pair still deletes symmetrically.
    let (text, at) = backspace("``", 1);
    assert_eq!((text.as_str(), at), ("", 0));
    let (text, at) = backspace("a``b", 2);
    assert_eq!((text.as_str(), at), ("ab", 1));

    // Backspacing the auto-closed body line joins it back into the opener.
    let (text, at) = backspace("```\n\n```", 4);
    assert_eq!((text.as_str(), at), ("```\n```", 3));
}

#[test]
fn smart_enter_on_closing_fence_or_inside_outer_fence_does_not_close() {
    let input = "```bash\necho hi\n```";
    assert!(smart_enter(input, caret(input.len())).is_none());

    let input = "~~~md\n```\n~~~";
    assert_eq!(input.len(), 13);
    assert!(smart_enter(input, caret(9)).is_none());

    let input = "> ```bash\n> hi\n> ```";
    let edit = smart_enter(input, caret(input.len())).expect("quote continuation only");
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "> ```bash\n> hi\n> ```\n> ");
    assert_eq!(sel, caret(input.len() + 3));

    let input = "    ```bash\n    hi\n    ```";
    assert!(smart_enter(input, caret(input.len())).is_none());

    // An indented/closed fence still auto-closes when it is a fresh opener.
    let input = "> ```bash";
    let edit = smart_enter(input, caret(input.len())).unwrap();
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "> ```bash\n> \n> ```");
    assert_eq!(sel, caret(12));
}

#[test]
fn smart_enter_skips_paired_blocks_below_when_auto_closing() {
    let input = "```rust\n\n```bash\necho 1\n```";
    let edit = smart_enter(input, caret(7)).expect("new opener above a closed block");
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "```rust\n\n```\n\n```bash\necho 1\n```");
    assert_eq!(sel, caret(8));

    let input = "```rust\n\n```\nx\n```";
    let edit = smart_enter(input, caret(7)).expect("closed block below");
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "```rust\n\n```\n\n```\nx\n```");
    assert_eq!(sel, caret(8));

    // A truly unpaired closing fence below still suppresses auto-close.
    assert!(smart_enter("```rust\n\n```", caret(7)).is_none());
    assert!(smart_enter("```rust\ncode\n```", caret(7)).is_none());
}

#[test]
fn quote_and_indent_fence_prefixes_are_recognized_consistently() {
    // Existing quoted closing fence: no auto-close fence is inserted (the
    // plain quote continuation still applies).
    let input = "> ```bash\n> hi\n> ```";
    let edit = smart_enter(input, caret(9)).expect("quote continuation");
    let (text, sel) = apply(input, edit);
    assert_eq!(text, "> ```bash\n> \n> hi\n> ```");
    assert_eq!(sel, caret(12));
    assert_eq!(text.matches("```").count(), 2);

    let input = "    ```bash\n    hi\n    ```";
    let le = input.find('\n').unwrap();
    assert!(smart_enter(input, caret(le)).is_none());

    // Backticks typed inside quoted / indented fences stay verbatim.
    let input = "> ```\n> code\n> ```";
    assert!(auto_pair_char(input, caret(12), '`').is_none());
    let (text, at) = type_char(input, 12, '`');
    assert_eq!(text, "> ```\n> code`\n> ```");
    assert_eq!(at, 13);

    let input = "    ```\n    code\n    ```";
    let le = input.find("\n    ```").unwrap();
    assert!(auto_pair_char(input, caret(le), '`').is_none());
}

#[test]
fn opener_line_end_without_trailing_newline_is_not_inside_fence() {
    // No-terminator opener line end matches a terminated one.
    let a = auto_pair_char("```rust", caret(7), '`');
    let b = auto_pair_char("```rust\n", caret(7), '`');
    assert_eq!(a, b);
    let edit = a.unwrap();
    assert_eq!(edit.op.inserted, "``");
    assert_eq!(edit.selection, caret(8));

    // Body line ends (with or without trailing newline) stay inside the fence.
    assert!(auto_pair_char("```rust\ncode", caret(12), '`').is_none());
    assert!(auto_pair_char("```rust\ncode\n", caret(12), '`').is_none());
    assert!(auto_pair_char("```\n", caret(4), '`').is_none());
}

#[test]
fn fence_cursor_mapping_is_exact_while_typing_and_after_auto_close() {
    fn assert_identity(text: &str, caret_offset: usize) {
        let ast = parse_document(text, 0);
        let projected = project_document(&ast, text, &Selection::collapsed(caret_offset));
        let block = projected
            .iter()
            .find(|b| caret_offset >= b.block_range.start && caret_offset <= b.block_range.end)
            .unwrap_or_else(|| panic!("no block for caret {caret_offset} in {text:?}"));
        assert!(
            block.reveal_syntax,
            "caret {caret_offset} in {text:?} must reveal the fence syntax"
        );
        assert_eq!(
            block.display_text,
            &text[block.block_range.clone()],
            "display text identity broken for caret {caret_offset} in {text:?}"
        );
        let local = caret_offset - block.block_range.start;
        assert_eq!(
            block.offset_map.buffer_to_display(caret_offset),
            local,
            "buffer->display drift for caret {caret_offset} in {text:?}"
        );
        assert_eq!(
            block.offset_map.display_to_buffer(local),
            caret_offset,
            "display->buffer drift for caret {caret_offset} in {text:?}"
        );
        assert_eq!(block.offset_map.display_len(), block.display_text.len());
    }

    // Freshly typed fences (unclosed, with language, inline-code run).
    for (text, at) in [
        ("`", 1usize),
        ("``", 1),
        ("``", 2),
        ("```", 3),
        ("```bash", 7),
    ] {
        assert_identity(text, at);
    }

    // Exactly the states the auto-close produces.
    for (text, at) in [
        ("```\n\n```", 4usize),
        ("```bash\n\n```", 8),
        ("  ```\n  \n  ```", 8),
        ("```\r\n\r\n```", 5),
        ("```\n\n```\n\nafter", 4),
        ("```\n\n```\n\nafter", 12),
    ] {
        assert_identity(text, at);
    }

    // Typing the language name on the opener keeps the block identity intact.
    let (text, at) = type_str("```", 3, "rust");
    assert_eq!((text.as_str(), at), ("```rust", 7));
    assert_identity(&text, at);
}

#[test]
fn fence_states_survive_the_parse_contract() {
    // Unclosed ` ``` ` is already a CodeFence with an empty content range.
    let ast = parse_document("```", 0);
    assert_eq!(ast.blocks.len(), 1);
    match &ast.blocks[0].kind {
        typort_core::BlockKind::CodeFence {
            open_fence_range,
            content_range,
            close_fence_range,
            ..
        } => {
            assert_eq!(open_fence_range, &(0..3));
            assert_eq!(content_range, &(3..3));
            assert_eq!(*close_fence_range, None);
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Auto-closed empty fence: open fence, empty body line, close fence.
    let text = "```\n\n```";
    let ast = parse_document(text, 0);
    assert_eq!(ast.blocks.len(), 1);
    match &ast.blocks[0].kind {
        typort_core::BlockKind::CodeFence {
            open_fence_range,
            content_range,
            close_fence_range,
            ..
        } => {
            assert_eq!(open_fence_range, &(0..3));
            assert_eq!(content_range, &(4..4));
            assert_eq!(close_fence_range, &Some(5..8));
        }
        other => panic!("unexpected: {other:?}"),
    }
}
