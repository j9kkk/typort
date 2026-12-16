//! Focus-routing classification for menu commands.
//!
//! GPUI dispatches an action to the focused node and its ancestors only. A
//! self-drawn dropdown keeps focus wherever it was, so commands owned by
//! `typort_editor::EditorView` must hand focus back to the editor before
//! dispatch — otherwise clicking a menu after focusing the sidebar, find bar
//! or status bar would silently drop the command. Shell commands stay on
//! `WorkspaceView`'s root listeners and need no focus move.

use crate::menu_spec::{MenuAction, MenuCommand};

/// Whether `action` is handled by `typort_editor::EditorView` listeners
/// instead of the `WorkspaceView` shell root. Mirrors where each GPUI
/// `on_action` handler is registered.
pub const fn action_is_editor_owned(action: MenuAction) -> bool {
    use MenuAction::*;
    matches!(
        action,
        Undo | Redo
            | Cut
            | Copy
            | Paste
            | SelectAll
            | SetParagraph
            | SetHeading(_)
            | InsertOrderedList
            | InsertBulletList
            | InsertTaskList
            | InsertQuote
            | InsertCodeBlock
            | InsertHr
            | ToggleBold
            | ToggleItalic
            | ToggleStrikethrough
            | ToggleInlineCode
            | InsertLink
            | ClearFormat
            | ToggleSourceMode
            | ToggleFocusMode
            | ToggleTypewriterMode
    )
}

/// Whether dispatching `command` requires moving focus to the editor first.
pub const fn requires_editor_focus(command: &MenuCommand) -> bool {
    match command {
        MenuCommand::Action(action) => action_is_editor_owned(*action),
        MenuCommand::OpenRecent(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn editor_owned_actions_are_classified_for_focus_routing() {
        for action in [
            MenuAction::Undo,
            MenuAction::Redo,
            MenuAction::Cut,
            MenuAction::Copy,
            MenuAction::Paste,
            MenuAction::SelectAll,
            MenuAction::SetParagraph,
            MenuAction::SetHeading(2),
            MenuAction::InsertOrderedList,
            MenuAction::InsertBulletList,
            MenuAction::InsertTaskList,
            MenuAction::InsertQuote,
            MenuAction::InsertCodeBlock,
            MenuAction::InsertHr,
            MenuAction::ToggleBold,
            MenuAction::ToggleItalic,
            MenuAction::ToggleStrikethrough,
            MenuAction::ToggleInlineCode,
            MenuAction::InsertLink,
            MenuAction::ClearFormat,
            MenuAction::ToggleSourceMode,
            MenuAction::ToggleFocusMode,
            MenuAction::ToggleTypewriterMode,
        ] {
            assert!(
                action_is_editor_owned(action),
                "{action:?} routes to editor"
            );
            assert!(requires_editor_focus(&MenuCommand::Action(action)));
        }
        for action in [
            MenuAction::FileNew,
            MenuAction::FileOpen,
            MenuAction::OpenFolder,
            MenuAction::FileSave,
            MenuAction::FileSaveAs,
            MenuAction::Quit,
            MenuAction::OpenFind,
            MenuAction::OpenReplace,
            MenuAction::CommandPalette,
            MenuAction::ToggleSidebar,
            MenuAction::ShowOutline,
            MenuAction::WorkspaceSearch,
            MenuAction::ToggleZenMode,
            MenuAction::ToggleTheme,
            MenuAction::OpenMarkdownGuide,
            MenuAction::OpenShortcutsGuide,
            MenuAction::CheckForUpdates,
            MenuAction::OpenLogDir,
            MenuAction::ShowAbout,
        ] {
            assert!(!action_is_editor_owned(action), "{action:?} is shell-owned");
            assert!(!requires_editor_focus(&MenuCommand::Action(action)));
        }
        assert!(!requires_editor_focus(&MenuCommand::OpenRecent(
            PathBuf::from("/ws/a.md")
        )));
    }
}
