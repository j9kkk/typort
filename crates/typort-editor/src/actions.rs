//! GPUI actions and the default keymap for the Typort editor canvas.

use gpui::{Action, KeyBinding, actions};

actions!(
    typort_editor,
    [
        ToggleSourceMode,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        ToggleBold,
        ToggleItalic,
        ToggleStrikethrough,
        ToggleInlineCode,
        ClearFormat,
        InsertLink,
        SetParagraph,
        InsertCodeBlock,
        InsertQuote,
        InsertBulletList,
        InsertOrderedList,
        InsertTaskList,
        InsertHr,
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
            KeyBinding::new(concat!($prefix, "x"), Cut, $ctx),
            KeyBinding::new(concat!($prefix, "c"), Copy, $ctx),
            KeyBinding::new(concat!($prefix, "v"), Paste, $ctx),
            KeyBinding::new(concat!($prefix, "shift-x"), ToggleStrikethrough, $ctx),
            KeyBinding::new(concat!($prefix, "e"), ToggleInlineCode, $ctx),
            KeyBinding::new(concat!($prefix, "shift-k"), InsertCodeBlock, $ctx),
        ]
    };
}

/// Keymap installed by the desktop shell.
pub fn key_bindings() -> Vec<KeyBinding> {
    key_bindings_for(cfg!(target_os = "macos"))
}

fn key_bindings_for(macos: bool) -> Vec<KeyBinding> {
    let ctx = Some(EDITOR_CONTEXT);
    let mut bindings = if macos {
        primary_bindings!("cmd-", ctx)
    } else {
        primary_bindings!("ctrl-", ctx)
    };
    if !macos {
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
    fn keymap_counts_and_keystrokes_are_unique_on_both_platform_variants() {
        use std::collections::HashSet;

        for (macos, expected) in [(true, 39), (false, 40)] {
            let bindings = key_bindings_for(macos);
            assert_eq!(bindings.len(), expected);
            let mut seen = HashSet::new();
            for binding in &bindings {
                assert!(
                    seen.insert(binding.keystrokes()),
                    "duplicate editor binding: {binding:?}"
                );
            }
        }
    }
}
