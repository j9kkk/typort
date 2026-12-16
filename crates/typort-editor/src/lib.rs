//! Typort's GPUI editor canvas.
//!
//! * [`view::EditorView`] hosts a `ropey::Rope`-backed document with
//!   seam-free Live Preview, instant `Mod+/` Source mode and virtualized
//!   `gpui::list` rendering.
//! * [`block_render`] builds pure visuals for projected blocks (headings,
//!   quotes, lists, task checkboxes).
//! * [`code_block`] builds fenced code block visuals with an independent
//!   language info bar above the soft-wrapped code body.
//! * [`source_render`] renders the raw Markdown source with line numbers.
//! * [`wrapped_text`] shapes every row's logical lines with GPUI's
//!   `shape_text` soft wrapping and paints/records wrapped geometry shared by
//!   Live Preview and Source mode.
//! * [`input`] implements GPUI's `EntityInputHandler` (UTF-16 <-> UTF-8
//!   conversion, Chinese IME marked text, selections and mouse hit-testing).
//! * [`actions`] defines the action set and platform keymap.

pub mod actions;
pub mod block_render;
pub mod code_block;
pub mod context_menu;
mod format_cmds;
pub mod highlight;
pub mod input;
pub mod source_render;
pub mod view;
pub mod wrapped_row;
pub mod wrapped_text;

pub use actions::{
    Backspace, ClearFormat, Copy, Cut, Delete, EDITOR_CONTEXT, End, Enter, Home, IndentLine,
    InsertBulletList, InsertCodeBlock, InsertHr, InsertLink, InsertOrderedList, InsertQuote,
    InsertTaskList, MoveDown, MoveLeft, MoveRight, MoveUp, OutdentLine, Paste, Redo, SelectAll,
    SelectDown, SelectEnd, SelectHome, SelectLeft, SelectRight, SelectUp, SetHeading, SetParagraph,
    ToggleBold, ToggleFocusMode, ToggleInlineCode, ToggleItalic, ToggleSourceMode,
    ToggleStrikethrough, ToggleTypewriterMode, Undo, key_bindings,
};
pub use block_render::{
    RowDecorations, RowGutter, RowKind, RowVisual, SearchHighlights, VisualLine, VisualSpan,
    apply_focus_dim, build_block_row_visual, search_highlight_color, search_highlight_runs,
    search_highlights_for_block,
};
pub use code_block::{CodeBlockHeader, build_code_block_visual};
pub use context_menu::{
    CONTEXT_MENU_MIN_WIDTH, ContextMenuAction, ContextMenuChecked, ContextMenuController,
    ContextMenuState, ContextMenuStyle, MenuEntry, context_menu_checked, context_menu_entries,
    context_menu_shortcut, context_menu_style, render_context_menu,
};
pub use highlight::{HighlightSpan, SyntaxClass, highlight_code};
pub use input::{
    ImeState, bytes_range_to_utf16, marked_text_utf16, paste_text, replace_and_mark_text,
    replace_text, replace_text_input, selected_text_utf16, text_for_utf16_range, unmark_text,
    utf16_range_to_bytes,
};
pub use source_render::{
    build_source_row_visual, search_highlights_for_source_line, source_gutter_width,
};
pub use view::{
    EditorEvent, EditorState, EditorView, ScrollAnchor, ViewMode, live_viewport_offset,
    typewriter_scroll_target,
};
pub use wrapped_text::{
    MIN_WRAP_WIDTH, RowElement, WrappedTextLine, row_wrap_width, source_text_width,
    text_wrap_width, visual_line_for_offset, visual_segments, wrapped_row_height,
    wrapped_visual_ranges,
};
