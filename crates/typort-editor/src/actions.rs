//! GPUI actions and the default keymap for the Typort editor canvas.

use gpui::{Action, KeyBinding, actions};

actions!(
    typort_editor,
    [
        ToggleSourceMode,
        Undo,
        Redo,
        ToggleBold,
        ToggleItalic,
        InsertLink,
        SetParagraph,
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Backspace,
        Delete,
        Enter,
        SelectAll,
        ToggleFocusMode,
        ToggleTypewriterMode,
        IndentLine,
        OutdentLine,
    ]
);

/// Set the current line to a heading of `level` (`1..=6`).
#[derive(Clone, PartialEq, Action)]
#[action(namespace = typort_editor, no_json)]
pub struct SetHeading {
    pub level: u8,
}

/// Key context used by [`crate::EditorView`] so bindings only fire while the
/// editor canvas owns focus.
pub const EDITOR_CONTEXT: &str = "TyportEditor";

/// Platform primary modifier per `docs/ARCHITECTURE.md` §5: Cmd on macOS,
/// Ctrl on Windows/Linux. GPUI's `KeyBinding::new` takes a literal modifier
/// prefix (`cmd-` / `ctrl-`), so the tables are selected at compile time.
macro_rules! primary_bindings {
    ($prefix:literal, $ctx:expr) => {
        vec![
            KeyBinding::new(concat!($prefix, "/"), ToggleSourceMode, $ctx),
            KeyBinding::new(concat!($prefix, "z"), Undo, $ctx),
            KeyBinding::new(concat!($prefix, "shift-z"), Redo, $ctx),
            KeyBinding::new(concat!($prefix, "b"), ToggleBold, $ctx),
            KeyBinding::new(concat!($prefix, "i"), ToggleItalic, $ctx),
            KeyBinding::new(concat!($prefix, "k"), InsertLink, $ctx),
            KeyBinding::new(concat!($prefix, "0"), SetParagraph, $ctx),
            KeyBinding::new(concat!($prefix, "1"), SetHeading { level: 1 }, $ctx),
            KeyBinding::new(concat!($prefix, "2"), SetHeading { level: 2 }, $ctx),
            KeyBinding::new(concat!($prefix, "3"), SetHeading { level: 3 }, $ctx),
            KeyBinding::new(concat!($prefix, "4"), SetHeading { level: 4 }, $ctx),
            KeyBinding::new(concat!($prefix, "5"), SetHeading { level: 5 }, $ctx),
            KeyBinding::new(concat!($prefix, "6"), SetHeading { level: 6 }, $ctx),
            KeyBinding::new(concat!($prefix, "a"), SelectAll, $ctx),
        ]
    };
}

/// Keymap installed by the desktop shell.
pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(EDITOR_CONTEXT);
    let mut bindings = if cfg!(target_os = "macos") {
        primary_bindings!("cmd-", ctx)
    } else {
        primary_bindings!("ctrl-", ctx)
    };
    if !cfg!(target_os = "macos") {
        // Windows/Linux secondary redo shortcut.
        bindings.push(KeyBinding::new("ctrl-y", Redo, ctx));
    }
    bindings.extend([
        KeyBinding::new("left", MoveLeft, ctx),
        KeyBinding::new("right", MoveRight, ctx),
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("f8", ToggleFocusMode, ctx),
        KeyBinding::new("f9", ToggleTypewriterMode, ctx),
        KeyBinding::new("tab", IndentLine, ctx),
        KeyBinding::new("shift-tab", OutdentLine, ctx),
    ]);
    bindings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_covers_source_toggle_format_and_navigation_shortcuts() {
        let bindings = key_bindings();
        // 14 primary-modifier bindings + 15 navigation/edit bindings + 4
        // immersion/smart-edit bindings (+1 Ctrl+Y redo on Windows/Linux).
        let expected = if cfg!(target_os = "macos") { 33 } else { 34 };
        assert_eq!(bindings.len(), expected);
    }
}
