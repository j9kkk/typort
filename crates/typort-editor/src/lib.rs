//! Typort's GPUI editor canvas.
//!
//! * [`view::EditorView`] hosts a `ropey::Rope`-backed document with
//!   seam-free Live Preview, instant `Mod+/` Source mode and virtualized
//!   `gpui::list` rendering.
//! * [`block_render`] renders projected blocks (headings, quotes, lists,
//!   task checkboxes, fenced code with `syntect` highlighting).
//! * [`source_render`] renders the raw Markdown source with line numbers.
//! * [`input`] implements GPUI's `EntityInputHandler` (UTF-16 <-> UTF-8
//!   conversion, Chinese IME marked text, selections and mouse hit-testing).
//! * [`actions`] defines the action set and platform keymap.

pub mod actions;
pub mod block_render;
pub mod context_menu;
pub mod highlight;
pub mod input;
pub mod source_render;
pub mod view;

pub use actions::{
    Backspace, Delete, EDITOR_CONTEXT, End, Enter, Home, IndentLine, InsertLink, MoveDown,
    MoveLeft, MoveRight, MoveUp, OutdentLine, Redo, SelectAll, SelectDown, SelectEnd, SelectHome,
    SelectLeft, SelectRight, SelectUp, SetHeading, SetParagraph, ToggleBold, ToggleFocusMode,
    ToggleItalic, ToggleSourceMode, ToggleTypewriterMode, Undo, key_bindings,
};
pub use block_render::{
    RowDecorations, RowElement, RowKind, RowVisual, SearchHighlights, VisualLine, VisualSpan,
    apply_focus_dim, build_block_row_visual, search_highlight_color, search_highlight_runs,
    search_highlights_for_block,
};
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
pub use source_render::{build_source_row_visual, search_highlights_for_source_line};
pub use view::{
    EditorEvent, EditorState, EditorView, ScrollAnchor, ViewMode, live_viewport_offset,
    typewriter_scroll_target,
};
