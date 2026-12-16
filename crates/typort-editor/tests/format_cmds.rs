use gpui::Action;
use typort_core::{BlockKind, Selection};
use typort_editor::{
    ClearFormat, Copy, Cut, EditorState, InsertBulletList, InsertCodeBlock, InsertHr,
    InsertOrderedList, InsertQuote, InsertTaskList, Paste, ToggleInlineCode, ToggleStrikethrough,
};

#[test]
fn menu_actions_are_exported_in_the_editor_namespace() {
    let actions: [(&dyn Action, &str); 12] = [
        (&Cut, "Cut"),
        (&Copy, "Copy"),
        (&Paste, "Paste"),
        (&InsertCodeBlock, "InsertCodeBlock"),
        (&InsertQuote, "InsertQuote"),
        (&InsertBulletList, "InsertBulletList"),
        (&InsertOrderedList, "InsertOrderedList"),
        (&InsertTaskList, "InsertTaskList"),
        (&InsertHr, "InsertHr"),
        (&ToggleStrikethrough, "ToggleStrikethrough"),
        (&ToggleInlineCode, "ToggleInlineCode"),
        (&ClearFormat, "ClearFormat"),
    ];
    for (action, name) in actions {
        assert_eq!(action.name(), format!("typort_editor::{name}"));
    }
}

#[test]
fn line_prefixes_round_trip_at_caret_and_across_reversed_crlf_selection() {
    for (toggle, prefix) in [
        (EditorState::insert_quote as fn(&mut EditorState), "> "),
        (EditorState::insert_bullet_list, "- "),
        (EditorState::insert_ordered_list, "1. "),
        (EditorState::insert_task_list, "- [ ] "),
    ] {
        let mut empty = EditorState::new("");
        toggle(&mut empty);
        assert_eq!(empty.text(), prefix);
        assert_eq!(empty.selection(), Selection::collapsed(prefix.len()));
        toggle(&mut empty);
        assert_eq!(empty.text(), "");
        assert_eq!(empty.selection(), Selection::collapsed(0));

        let text = "  中文\r\n😀\r\n未选";
        let selected = Selection {
            anchor: "  中文\r\n😀\r\n".len(),
            head: 2,
        };
        let mut state = EditorState::new(text);
        state.set_selection(selected);
        toggle(&mut state);
        assert_eq!(
            state.text(),
            format!("  {prefix}中文\r\n{prefix}😀\r\n未选")
        );
        assert_eq!(
            state.selection(),
            Selection {
                anchor: selected.anchor + 2 * prefix.len(),
                head: 2 + prefix.len()
            }
        );
        assert!(state.undo());
        assert_eq!(state.text(), text);
        assert_eq!(state.selection(), selected);
        toggle(&mut state);
        toggle(&mut state);
        assert_eq!(state.text(), text);
        assert_eq!(state.selection(), selected);
    }
}

#[test]
fn quote_round_trip_keeps_indentation_beyond_markdown_quote_limit() {
    let text = "    缩进";
    let mut state = EditorState::new(text);
    state.set_selection(Selection::collapsed(text.len()));
    state.insert_quote();
    assert_eq!(state.text(), ">     缩进");
    assert!(matches!(
        state.ast().blocks[0].kind,
        BlockKind::BlockQuote { .. }
    ));
    state.insert_quote();
    assert_eq!(state.text(), text);
    assert_eq!(state.selection(), Selection::collapsed(text.len()));
}

#[test]
fn inline_code_uses_a_longer_delimiter_for_content_with_a_backtick() {
    let text = "甲`乙";
    let mut state = EditorState::new(text);
    state.select_all();
    state.toggle_inline_code();
    assert_eq!(state.text(), "``甲`乙``");
    assert_eq!(state.ast().blocks[0].inlines.len(), 1);
    state.toggle_inline_code();
    assert_eq!(state.text(), text);
    assert_eq!(state.selection().range(), 0..text.len());
}

#[test]
fn list_switch_replaces_existing_markers_without_losing_content() {
    let mut state = EditorState::new("- [x] 完成\r\n23) 下一个");
    state.select_all();
    state.insert_bullet_list();
    assert_eq!(state.text(), "- 完成\r\n- 下一个");
    state.insert_task_list();
    assert_eq!(state.text(), "- [ ] 完成\r\n- [ ] 下一个");
    state.insert_task_list();
    assert_eq!(state.text(), "完成\r\n下一个");
}

#[test]
fn inline_toggles_round_trip_at_caret_and_across_crlf() {
    for (toggle, marker) in [
        (
            EditorState::toggle_strikethrough as fn(&mut EditorState),
            "~~",
        ),
        (EditorState::toggle_inline_code, "`"),
    ] {
        let mut state = EditorState::new("甲😀");
        state.set_selection(Selection::collapsed("甲".len()));
        toggle(&mut state);
        assert_eq!(state.text(), format!("甲{marker}{marker}😀"));
        assert_eq!(
            state.selection(),
            Selection::collapsed("甲".len() + marker.len())
        );
        toggle(&mut state);
        assert_eq!(state.text(), "甲😀");
        assert_eq!(state.selection(), Selection::collapsed("甲".len()));

        let text = "甲\r\n😀";
        let mut state = EditorState::new(text);
        let selected = Selection {
            anchor: text.len(),
            head: 0,
        };
        state.set_selection(selected);
        toggle(&mut state);
        assert_eq!(
            state.text(),
            format!("{marker}甲{marker}\r\n{marker}😀{marker}")
        );
        assert!(state.selection().anchor > state.selection().head);
        toggle(&mut state);
        assert_eq!(state.text(), text);
        assert_eq!(state.selection(), selected);
    }
}

#[test]
fn code_block_inserts_empty_body_and_wraps_an_exact_partial_selection() {
    let mut empty = EditorState::new("");
    empty.insert_code_block();
    assert_eq!(empty.text(), "```\n\n```");
    assert_eq!(empty.selection(), Selection::collapsed(4));

    let mut state = EditorState::new("前代码\r\n😀后");
    state.set_selection(Selection {
        anchor: "前".len(),
        head: "前代码\r\n😀".len(),
    });
    state.insert_code_block();
    assert_eq!(state.text(), "前\r\n```\r\n代码\r\n😀\r\n```\r\n后");
    assert_eq!(
        state.selection(),
        Selection::collapsed("前\r\n```\r\n".len())
    );
    assert!(matches!(
        state.ast().blocks[1].kind,
        BlockKind::CodeFence {
            close_fence_range: Some(_),
            ..
        }
    ));
}

#[test]
fn code_block_fence_does_not_close_at_a_selected_literal_fence_line() {
    let mut state = EditorState::new("```\r\nx\r\n```\r\n");
    state.select_all();
    state.insert_code_block();
    assert_eq!(state.text(), "````\r\n```\r\nx\r\n```\r\n````\r\n");
    assert_eq!(state.selection(), Selection::collapsed("````\r\n".len()));
}

#[test]
fn horizontal_rule_is_a_standalone_block_and_preserves_selected_text() {
    let mut empty = EditorState::new("");
    empty.insert_hr();
    assert_eq!(empty.text(), "---\n");
    assert_eq!(empty.selection(), Selection::collapsed(4));

    let text = "甲\r\n😀\r\n后";
    let mut state = EditorState::new(text);
    state.set_selection(Selection {
        anchor: 0,
        head: "甲\r\n😀".len(),
    });
    state.insert_hr();
    assert_eq!(state.text(), "甲\r\n😀\r\n---\r\n后");
    assert_eq!(
        state.selection(),
        Selection::collapsed("甲\r\n😀\r\n---\r\n".len())
    );
    assert!(matches!(
        state.ast().blocks[2].kind,
        BlockKind::ThematicBreak
    ));
}

#[test]
fn clear_format_removes_five_inline_styles_but_keeps_block_markers_and_crlf() {
    let mut state =
        EditorState::new("# **粗体** *斜体*\r\n> ~~删除~~ `代码` [链接](https://example.org)");
    state.select_all();
    state.clear_format();
    assert_eq!(state.text(), "# 粗体 斜体\r\n> 删除 代码 链接");
    assert_eq!(state.selection().range(), 0..state.text().len());
    let version = state.buffer().version();
    state.clear_format();
    assert_eq!(state.buffer().version(), version);
}

#[test]
fn clear_format_with_caret_clears_only_its_word() {
    let mut state = EditorState::new("**中文** ~~别动~~");
    state.set_selection(Selection::collapsed("**中".len()));
    state.clear_format();
    assert_eq!(state.text(), "中文 ~~别动~~");
    assert_eq!(state.selection(), Selection::collapsed("中".len()));
}
