use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use typort_core::{
    SearchOptions, Selection, SmartEdit, TextBuffer, auto_pair_char, find_all, replace_all,
    replace_match, scan_markdown_tree, search_workspace, smart_backspace, smart_enter, smart_tab,
};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "typort-m2-test-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
}

fn apply(text: &str, sel: Selection, edit: SmartEdit) -> (String, Selection) {
    let mut buf = TextBuffer::from_str(text);
    buf.set_selection(sel);
    buf.apply_edit(edit.op);
    buf.set_selection(edit.selection);
    (buf.text(), edit.selection)
}

fn caret(offset: usize) -> Selection {
    Selection::collapsed(offset)
}

// ---------------------------------------------------------------------------
// search.rs
// ---------------------------------------------------------------------------

#[test]
fn find_all_case_sensitivity_and_lines() {
    let text = "Hello hello HELLO\nfoo hello";
    let insensitive = find_all(text, "hello", SearchOptions::default()).unwrap();
    let ranges: Vec<_> = insensitive.iter().map(|m| m.range.clone()).collect();
    assert_eq!(ranges, vec![0..5, 6..11, 12..17, 22..27]);
    assert_eq!(
        insensitive.iter().map(|m| m.line).collect::<Vec<_>>(),
        vec![0, 0, 0, 1]
    );

    let sensitive = find_all(
        text,
        "hello",
        SearchOptions {
            case_sensitive: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        sensitive
            .iter()
            .map(|m| m.range.clone())
            .collect::<Vec<_>>(),
        vec![6..11, 22..27]
    );
}

#[test]
fn find_all_whole_word_filters_embedded_matches() {
    let text = "cat scatter cat_ cat1 cat";
    let matches = find_all(
        text,
        "cat",
        SearchOptions {
            whole_word: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        matches.iter().map(|m| m.range.clone()).collect::<Vec<_>>(),
        vec![0..3, 22..25]
    );
}

#[test]
fn find_all_regex_and_invalid_pattern() {
    let text = "a1 b22 c333\nname: Alice";
    let matches = find_all(
        text,
        r"\d+",
        SearchOptions {
            regex: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        matches.iter().map(|m| m.range.clone()).collect::<Vec<_>>(),
        vec![1..2, 4..6, 8..11]
    );

    let case_insensitive = find_all(
        text,
        "alice",
        SearchOptions {
            regex: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(case_insensitive.len(), 1);
    assert_eq!(case_insensitive[0].line, 1);

    assert!(
        find_all(
            text,
            "(",
            SearchOptions {
                regex: true,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(
        find_all(text, "", SearchOptions::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn find_all_skips_zero_length_regex_matches() {
    let matches = find_all(
        "ab\ncd",
        "^",
        SearchOptions {
            regex: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches.is_empty());
}

#[test]
fn replace_match_cjk_offsets_and_undo() {
    let mut buf = TextBuffer::from_str("你好，世界！你好");
    let matches = find_all(&buf.text(), "世界", SearchOptions::default()).unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].range, 9..15);

    let selection = replace_match(&mut buf, &matches[0], "Typort");
    assert_eq!(buf.text(), "你好，Typort！你好");
    assert_eq!(selection, Selection::collapsed(15));
    assert!(buf.undo().is_some());
    assert_eq!(buf.text(), "你好，世界！你好");
}

#[test]
fn replace_all_single_undo_and_cjk() {
    let mut buf = TextBuffer::from_str("foo Foo foo");
    let count = replace_all(&mut buf, "foo", "bar", SearchOptions::default()).unwrap();
    assert_eq!(count, 3);
    assert_eq!(buf.text(), "bar bar bar");
    assert_eq!(buf.undo_len(), 1);
    assert!(buf.undo().is_some());
    assert_eq!(buf.text(), "foo Foo foo");
    assert!(!buf.can_undo());

    let mut cjk = TextBuffer::from_str("a猫b猫");
    let count = replace_all(&mut cjk, "猫", "猫咪", SearchOptions::default()).unwrap();
    assert_eq!(count, 2);
    assert_eq!(cjk.text(), "a猫咪b猫咪");
    assert!(cjk.undo().is_some());
    assert_eq!(cjk.text(), "a猫b猫");
}

#[test]
fn replace_all_no_match_and_invalid_regex_leave_buffer_untouched() {
    let mut buf = TextBuffer::from_str("hello");
    assert_eq!(
        replace_all(&mut buf, "zzz", "x", SearchOptions::default()).unwrap(),
        0
    );
    assert_eq!(buf.version(), 0);
    assert_eq!(buf.text(), "hello");

    assert!(
        replace_all(
            &mut buf,
            "(",
            "x",
            SearchOptions {
                regex: true,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(buf.text(), "hello");
    assert_eq!(buf.version(), 0);
}

// ---------------------------------------------------------------------------
// workspace_fs.rs
// ---------------------------------------------------------------------------

#[test]
fn scan_markdown_tree_filters_and_sorts() {
    let root = temp_dir("tree");
    write(&root.join("README.md"), "# Title\ncat line\n");
    write(&root.join("draft.MD"), "Draft\n");
    write(&root.join("image.png"), "binary");
    write(&root.join("notes/a.md"), "alpha cat\nbeta\n");
    write(&root.join("notes/b.markdown"), "cat 中文\n");
    write(&root.join("notes/ignored.txt"), "cat in txt\n");
    write(&root.join(".hidden/secret.md"), "cat secret\n");
    write(&root.join("target/gen.md"), "cat target\n");
    write(&root.join("node_modules/x.md"), "cat node\n");
    write(&root.join(".git/HEAD"), "ref\n");

    let tree = scan_markdown_tree(&root).unwrap();
    let names: Vec<_> = tree.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
    assert_eq!(
        names,
        vec![("notes", true), ("draft.MD", false), ("README.md", false)]
    );

    let notes = &tree[0];
    assert_eq!(notes.path, root.join("notes"));
    let child_names: Vec<_> = notes.children.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(child_names, vec!["a.md", "b.markdown"]);

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_workspace_only_scans_markdown_and_respects_options() {
    let root = temp_dir("search");
    write(&root.join("README.md"), "# Title\ncat line\n");
    write(&root.join("notes/a.md"), "alpha cat\nbeta\n");
    write(&root.join("notes/b.markdown"), "cat 中文\n");
    write(&root.join("notes/ignored.txt"), "alpha cat\n");
    write(&root.join(".hidden/secret.md"), "alpha secret\n");
    write(&root.join("target/gen.md"), "alpha target\n");

    let hits = search_workspace(&root, "alpha", SearchOptions::default(), 100).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, root.join("notes/a.md"));
    assert_eq!(hits[0].line, 0);
    assert_eq!(hits[0].byte_offset, 0);
    assert_eq!(hits[0].preview, "alpha cat");

    let hits = search_workspace(&root, "Title", SearchOptions::default(), 100).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, root.join("README.md"));
    assert_eq!(hits[0].line, 0);
    assert_eq!(hits[0].preview, "# Title");

    let hits = search_workspace(&root, "中文", SearchOptions::default(), 100).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, root.join("notes/b.markdown"));
    assert_eq!(hits[0].preview, "cat 中文");

    // Case sensitivity and regex options apply to workspace search.
    assert!(
        search_workspace(
            &root,
            "title",
            SearchOptions {
                case_sensitive: true,
                ..Default::default()
            },
            100
        )
        .unwrap()
        .is_empty()
    );
    assert!(
        search_workspace(
            &root,
            "(",
            SearchOptions {
                regex: true,
                ..Default::default()
            },
            100
        )
        .is_err()
    );
    assert!(
        search_workspace(&root, "alpha", SearchOptions::default(), 0)
            .unwrap()
            .is_empty()
    );

    let limited = search_workspace(&root, "cat", SearchOptions::default(), 2).unwrap();
    assert_eq!(limited.len(), 2);

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_workspace_missing_root_errors() {
    let root = temp_dir("missing").join("does-not-exist");
    assert!(search_workspace(&root, "x", SearchOptions::default(), 10).is_err());
}

// ---------------------------------------------------------------------------
// smart_edit.rs
// ---------------------------------------------------------------------------

#[test]
fn smart_enter_continues_unordered_ordered_task_and_quote() {
    let cases = [
        ("- item", "- item\n- "),
        ("  - nested", "  - nested\n  - "),
        ("* star", "* star\n* "),
        ("1. first", "1. first\n2. "),
        ("9) ninth", "9) ninth\n10) "),
        ("- [ ] todo", "- [ ] todo\n- [ ] "),
        ("- [x] done", "- [x] done\n- [ ] "),
        ("> quote", "> quote\n> "),
        ("> > deep", "> > deep\n> > "),
    ];
    for (input, expected) in cases {
        let edit = smart_enter(input, caret(input.len())).expect(input);
        let (text, selection) = apply(input, caret(input.len()), edit);
        assert_eq!(text, expected, "input={input}");
        assert_eq!(selection, caret(expected.len()));
    }

    // Enter in the middle splits the line and inserts the continuation marker.
    let edit = smart_enter("- item", caret(2)).unwrap();
    let (text, selection) = apply("- item", caret(2), edit);
    assert_eq!(text, "- \n- item");
    assert_eq!(selection, caret(5));

    assert!(smart_enter("plain text", caret(10)).is_none());
    assert!(smart_enter("- item", Selection { anchor: 0, head: 2 }).is_none());
    assert!(smart_enter("- item", caret(0)).is_none());
}

#[test]
fn smart_enter_on_empty_item_exits_block() {
    let cases = [
        ("- ", ""),
        ("- [ ] ", ""),
        ("  - ", ""),
        ("> ", ""),
        ("> > ", ""),
    ];
    for (input, expected) in cases {
        let edit = smart_enter(input, caret(input.len())).expect(input);
        let (text, selection) = apply(input, caret(input.len()), edit);
        assert_eq!(text, expected, "input={input}");
        assert_eq!(selection, caret(expected.len()));
    }

    let edit = smart_enter("a\n- ", caret(4)).unwrap();
    let (text, selection) = apply("a\n- ", caret(4), edit);
    assert_eq!(text, "a\n");
    assert_eq!(selection, caret(2));

    let edit = smart_enter("> - ", caret(4)).unwrap();
    let (text, selection) = apply("> - ", caret(4), edit);
    assert_eq!(text, "> ");
    assert_eq!(selection, caret(2));
}

#[test]
fn smart_tab_indents_and_outdents_list_items() {
    let edit = smart_tab("- item", caret(2), false).unwrap();
    let (text, selection) = apply("- item", caret(2), edit);
    assert_eq!(text, "  - item");
    assert_eq!(selection, caret(4));

    let edit = smart_tab("    - item", caret(6), true).unwrap();
    let (text, selection) = apply("    - item", caret(6), edit);
    assert_eq!(text, "  - item");
    assert_eq!(selection, caret(4));

    let edit = smart_tab(" - item", caret(2), true).unwrap();
    let (text, _) = apply(" - item", caret(2), edit);
    assert_eq!(text, "- item");

    assert!(smart_tab("plain", caret(2), false).is_none());
    assert!(smart_tab("- item", caret(2), true).is_none());
}

#[test]
fn smart_tab_handles_multiline_selection() {
    let input = "1. one\n2. two\nparagraph";
    let sel = Selection {
        anchor: 0,
        head: 13,
    };
    let edit = smart_tab(input, sel, false).unwrap();
    let (text, selection) = apply(input, sel, edit);
    assert_eq!(text, "  1. one\n  2. two\nparagraph");
    assert_eq!(
        selection,
        Selection {
            anchor: 2,
            head: 17
        }
    );

    let sel = Selection {
        anchor: 2,
        head: 17,
    };
    let edit = smart_tab(&text, sel, true).unwrap();
    let (text, _) = apply(&text, sel, edit);
    assert_eq!(text, input);

    // Selection ending at column 0 of the next line excludes that line.
    let input = "- a\n- b";
    let sel = Selection { anchor: 0, head: 4 };
    let edit = smart_tab(input, sel, false).unwrap();
    let (text, _) = apply(input, sel, edit);
    assert_eq!(text, "  - a\n- b");

    // Non-list lines inside the selection stay untouched.
    let input = "- a\ntext";
    let sel = Selection { anchor: 0, head: 7 };
    let edit = smart_tab(input, sel, false).unwrap();
    let (text, _) = apply(input, sel, edit);
    assert_eq!(text, "  - a\ntext");
}

#[test]
fn smart_backspace_exits_empty_prefixes() {
    let cases = [
        ("- ", ""),
        ("- [ ] ", ""),
        ("  - ", ""),
        ("> ", ""),
        ("> > ", ""),
    ];
    for (input, expected) in cases {
        let edit = smart_backspace(input, caret(input.len())).expect(input);
        let (text, selection) = apply(input, caret(input.len()), edit);
        assert_eq!(text, expected, "input={input}");
        assert_eq!(selection, caret(0));
    }

    let edit = smart_backspace("a\n- ", caret(4)).unwrap();
    let (text, selection) = apply("a\n- ", caret(4), edit);
    assert_eq!(text, "a\n");
    assert_eq!(selection, caret(2));

    let edit = smart_backspace("> - ", caret(4)).unwrap();
    let (text, selection) = apply("> - ", caret(4), edit);
    assert_eq!(text, "> ");
    assert_eq!(selection, caret(2));

    // Caret at line start of an empty list item still exits the block.
    let edit = smart_backspace("- ", caret(0)).unwrap();
    let (text, _) = apply("- ", caret(0), edit);
    assert_eq!(text, "");

    assert!(smart_backspace("- item", caret(2)).is_none());
    assert!(smart_backspace("plain", caret(3)).is_none());
    assert!(smart_backspace("- ", Selection { anchor: 0, head: 2 }).is_none());
}

#[test]
fn smart_backspace_deletes_empty_pairs() {
    let cases = [
        ("()", 1, ""),
        ("[]", 1, ""),
        ("{}", 1, ""),
        ("\"\"", 1, ""),
        ("``", 1, ""),
        ("**", 1, ""),
        ("“”", 3, ""),
        ("a()b", 2, "ab"),
        ("- ()", 3, "- "),
    ];
    for (input, offset, expected) in cases {
        let edit = smart_backspace(input, caret(offset)).expect(input);
        let (text, selection) = apply(input, caret(offset), edit);
        assert_eq!(text, expected, "input={input}");
        assert_eq!(selection.head, expected.len().min(offset.saturating_sub(1)));
    }

    // Not an empty adjacent pair: fall through to default deletion.
    assert!(smart_backspace("(x)", caret(2)).is_none());
    assert!(smart_backspace("ab", caret(1)).is_none());
}

#[test]
fn auto_pair_char_inserts_pairs_and_skips_closers() {
    let cases = [
        ("(", "()", 1),
        ("[", "[]", 1),
        ("\"", "\"\"", 1),
        ("`", "``", 1),
        ("*", "**", 1),
        ("“", "“”", 3),
        ("（", "（）", 3),
    ];
    for (ch, expected, caret_after) in cases {
        let input = "ab";
        let edit = auto_pair_char(input, caret(0), ch.chars().next().unwrap()).unwrap();
        let (text, selection) = apply(input, caret(0), edit);
        assert_eq!(text, format!("{expected}ab"), "ch={ch}");
        assert_eq!(selection, caret(caret_after));
    }

    // Skip over an existing closing symbol without inserting.
    let edit = auto_pair_char("()", caret(1), ')').unwrap();
    let (text, selection) = apply("()", caret(1), edit);
    assert_eq!(text, "()");
    assert_eq!(selection, caret(2));

    let edit = auto_pair_char("\"\"", caret(1), '"').unwrap();
    let (text, selection) = apply("\"\"", caret(1), edit);
    assert_eq!(text, "\"\"");
    assert_eq!(selection, caret(2));

    // Closer with no matching symbol, or non-pair char: default typing.
    assert!(auto_pair_char("abc", caret(1), ')').is_none());
    assert!(auto_pair_char("abc", caret(1), 'a').is_none());
}

#[test]
fn auto_pair_char_wraps_selection_and_preserves_direction() {
    let sel = Selection { anchor: 0, head: 5 };
    let edit = auto_pair_char("hello", sel, '(').unwrap();
    let (text, selection) = apply("hello", sel, edit);
    assert_eq!(text, "(hello)");
    assert_eq!(selection, Selection { anchor: 1, head: 6 });

    let reverse = Selection { anchor: 5, head: 0 };
    let edit = auto_pair_char("hello", reverse, '*').unwrap();
    let (text, selection) = apply("hello", reverse, edit);
    assert_eq!(text, "*hello*");
    assert_eq!(selection, Selection { anchor: 6, head: 1 });

    let sel = Selection { anchor: 0, head: 2 };
    assert!(auto_pair_char("hello", sel, ')').is_none());
}

// ---------------------------------------------------------------------------
// R1 regression tests
// ---------------------------------------------------------------------------

#[test]
fn smart_tab_preserves_crlf_and_roundtrips() {
    let input = "- a\r\n- b";
    let sel = Selection {
        anchor: 0,
        head: input.len(),
    };
    let edit = smart_tab(input, sel, false).unwrap();
    let (text, selection) = apply(input, sel, edit);
    assert_eq!(text, "  - a\r\n  - b");
    assert_eq!(
        selection,
        Selection {
            anchor: 2,
            head: 12
        }
    );

    let outdent = smart_tab(&text, selection, true).unwrap();
    let (text, _) = apply(&text, selection, outdent);
    assert_eq!(text, input);

    // A caret/selection confined to the first CRLF line keeps its separator.
    let edit = smart_tab(input, caret(0), false).unwrap();
    let (text, _) = apply(input, caret(0), edit);
    assert_eq!(text, "  - a\r\n- b");
}

#[cfg(unix)]
#[test]
fn scan_markdown_tree_skips_directory_symlink_cycles() {
    use std::os::unix::fs::symlink;

    let root = temp_dir("symlink-cycle");
    write(&root.join("real/a.md"), "cat\n");
    symlink(&root, root.join("real/loop")).unwrap();
    symlink(root.join("real"), root.join("alias")).unwrap();

    let tree = scan_markdown_tree(&root).unwrap();
    let names: Vec<_> = tree.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
    assert_eq!(names, vec![("real", true)]);
    let children: Vec<_> = tree[0].children.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(children, vec!["a.md"]);

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn smart_edit_handles_cjk_emoji_and_non_boundary_offsets() {
    let text = "你好😀";
    assert_eq!(text.len(), 10);

    // Non-boundary offsets snap down to a UTF-8 boundary instead of panicking.
    assert!(smart_enter(text, caret(2)).is_none());
    assert!(smart_backspace(text, caret(2)).is_none());

    let edit = smart_enter("- 你", caret(3)).unwrap();
    let (split, selection) = apply("- 你", caret(3), edit);
    assert_eq!(split, "- \n- 你");
    assert_eq!(selection, Selection::collapsed(5));

    let edit = smart_tab("  - 你", caret(5), false).unwrap();
    let (indented, selection) = apply("  - 你", caret(5), edit);
    assert_eq!(indented, "    - 你");
    assert_eq!(selection, Selection::collapsed(6));

    // Non-collapsed selection wraps after snapping both endpoints.
    let sel = Selection { anchor: 2, head: 7 };
    let edit = auto_pair_char(text, sel, '(').unwrap();
    let (wrapped, selection) = apply(text, sel, edit);
    assert_eq!(wrapped, "(你好)😀");
    assert_eq!(selection, Selection { anchor: 1, head: 7 });

    // Out-of-bounds offsets clamp instead of panicking.
    let edit = auto_pair_char(text, caret(999), '(').unwrap();
    let (padded, selection) = apply(text, caret(999), edit);
    assert_eq!(padded, "你好😀()");
    assert_eq!(selection, Selection::collapsed(11));

    let sel = Selection {
        anchor: 100,
        head: 200,
    };
    let edit = auto_pair_char(text, sel, '(').unwrap();
    let (padded, selection) = apply(text, sel, edit);
    assert_eq!(padded, "你好😀()");
    assert_eq!(selection, Selection::collapsed(11));
}

#[test]
fn smart_edit_edge_cases_follow_block_rules() {
    // Empty items with trailing spaces exit through the end of the line.
    let cases = [("-   ", ""), ("  -   ", ""), ("> -   ", "> "), (">   ", "")];
    for (input, expected) in cases {
        let edit = smart_enter(input, caret(input.len())).expect(input);
        let (text, selection) = apply(input, caret(input.len()), edit);
        assert_eq!(text, expected, "smart_enter input={input}");
        assert_eq!(selection, caret(expected.len()));
    }

    // Backspace inside a quoted list only exits when the caret is at or after
    // the list marker.
    assert!(smart_backspace("> - ", caret(1)).is_none());
    let edit = smart_backspace("> - ", caret(2)).unwrap();
    let (text, selection) = apply("> - ", caret(2), edit);
    assert_eq!(text, "> ");
    assert_eq!(selection, caret(2));

    let edit = smart_backspace("> -   ", caret(4)).unwrap();
    let (text, selection) = apply("> -   ", caret(4), edit);
    assert_eq!(text, "> ");
    assert_eq!(selection, caret(2));

    let edit = smart_backspace("-   ", caret(4)).unwrap();
    let (text, _) = apply("-   ", caret(4), edit);
    assert_eq!(text, "");

    // Tab does not indent quoted list lines (that would break the quote).
    assert!(smart_tab("> - item", caret(4), false).is_none());
    assert!(smart_tab("> - item", caret(4), true).is_none());

    // `- [ ]foo` is a bullet whose content starts with `[ ]`, not a task.
    let edit = smart_enter("- [ ]foo", caret(8)).unwrap();
    let (text, selection) = apply("- [ ]foo", caret(8), edit);
    assert_eq!(text, "- [ ]foo\n- ");
    assert_eq!(selection, caret(11));

    // An apostrophe after a word character is a contraction, not a pair.
    assert!(auto_pair_char("don", caret(3), '\'').is_none());
    assert!(auto_pair_char("x2", caret(2), '\'').is_none());
    let edit = auto_pair_char("", caret(0), '\'').unwrap();
    let (text, selection) = apply("", caret(0), edit);
    assert_eq!(text, "''");
    assert_eq!(selection, caret(1));
    // Skipping over an existing closing quote still works.
    let edit = auto_pair_char("''", caret(1), '\'').unwrap();
    let (text, selection) = apply("''", caret(1), edit);
    assert_eq!(text, "''");
    assert_eq!(selection, caret(2));
}

#[test]
fn search_workspace_skips_non_utf8_files() {
    let root = temp_dir("non-utf8");
    write(&root.join("a_good.md"), "needle here\n");
    fs::write(root.join("b_bad.md"), [0xffu8, 0xfe, 0x00]).unwrap();
    write(&root.join("c_ok.md"), "needle too\n");

    let hits = search_workspace(&root, "needle", SearchOptions::default(), 100).unwrap();
    let names: Vec<_> = hits
        .iter()
        .map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["a_good.md", "c_ok.md"]);
    assert_eq!(hits.len(), 2);

    fs::remove_dir_all(&root).unwrap();
}
