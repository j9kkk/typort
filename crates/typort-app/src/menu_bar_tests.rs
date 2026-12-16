use super::*;

#[test]
fn initial_state_is_closed() {
    let state = MenuBarState::new();
    assert!(!state.is_open());
    assert_eq!(state.open_index(), None);
    assert_eq!(state.submenu_index(), None);
}

#[test]
fn click_toggles_open_and_switches_menus() {
    let mut state = MenuBarState::default();
    assert!(state.toggle(TopMenu::File.index()));
    assert!(state.is_open());
    assert_eq!(state.open_index(), Some(TopMenu::File.index()));
    assert!(state.toggle(TopMenu::File.index()));
    assert!(!state.is_open());
    assert!(state.toggle(TopMenu::Edit.index()));
    assert!(state.toggle(TopMenu::Help.index()));
    assert_eq!(state.open_index(), Some(TopMenu::Help.index()));
    // Out-of-range indices are ignored.
    assert!(!state.toggle(menu_spec::MENU_COUNT));
    assert_eq!(state.open_index(), Some(TopMenu::Help.index()));
}

#[test]
fn hover_switches_adjacent_menu_only_while_open() {
    let mut state = MenuBarState::new();
    assert!(!state.hover_top(TopMenu::Paragraph.index()));
    assert!(!state.is_open());

    state.toggle(TopMenu::File.index());
    assert!(state.hover_top(TopMenu::Edit.index()));
    assert_eq!(state.open_index(), Some(TopMenu::Edit.index()));
    // Hovering the already-open menu is a no-op.
    assert!(!state.hover_top(TopMenu::Edit.index()));
    assert!(state.hover_top(TopMenu::Help.index()));
    assert_eq!(state.open_index(), Some(TopMenu::Help.index()));
    assert!(!state.hover_top(menu_spec::MENU_COUNT));
    assert_eq!(state.open_index(), Some(TopMenu::Help.index()));
}

#[test]
fn submenu_opens_on_trigger_row_and_closes_on_plain_row_or_switch() {
    let mut state = MenuBarState::default();
    assert!(!state.hover_row(4, true));

    state.toggle(TopMenu::File.index());
    assert!(state.hover_row(4, true));
    assert_eq!(state.submenu_index(), Some(4));
    assert!(!state.hover_row(4, true));
    assert!(state.hover_row(0, false));
    assert_eq!(state.submenu_index(), None);

    assert!(state.hover_row(4, true));
    assert!(state.hover_top(TopMenu::View.index()));
    assert_eq!(state.open_index(), Some(TopMenu::View.index()));
    assert_eq!(state.submenu_index(), None);

    assert!(state.hover_row(2, true));
    assert!(state.close());
    assert!(!state.is_open());
    assert_eq!(state.submenu_index(), None);
    assert!(!state.close());
}

#[test]
fn recent_slot_index_tracks_menu_spec_rows() {
    let rows = menu_spec::rows_for(TopMenu::File, &[], ShortcutPlatform::WindowsLinux);
    let submenu_index = rows
        .iter()
        .position(|row| matches!(row, MenuRow::Submenu { .. }))
        .expect("recent files slot");
    assert_eq!(submenu_index, 4);
    let mut state = MenuBarState::new();
    state.toggle(TopMenu::File.index());
    assert!(state.hover_row(submenu_index, true));
    assert_eq!(state.submenu_index(), Some(submenu_index));
    assert!(state.hover_row(submenu_index, false));
    assert_eq!(state.submenu_index(), None);
}

#[test]
fn escape_close_clears_open_and_submenu_state() {
    let mut state = MenuBarState::new();
    state.toggle(TopMenu::View.index());
    state.hover_row(1, true);
    assert!(state.is_open());
    assert!(state.submenu_index().is_some());
    assert!(state.close());
    assert!(!state.is_open());
    assert_eq!(state.submenu_index(), None);
}

#[test]
fn forwarded_events_drive_the_state_machine() {
    let mut state = MenuBarState::new();
    assert!(state.apply(MenuBarEvent::ToggleTop(TopMenu::Paragraph.index())));
    assert_eq!(state.open_index(), Some(TopMenu::Paragraph.index()));
    assert!(state.apply(MenuBarEvent::HoverTop(TopMenu::Format.index())));
    assert_eq!(state.open_index(), Some(TopMenu::Format.index()));
    assert!(!state.apply(MenuBarEvent::HoverRow {
        index: 0,
        has_submenu: false,
    }));
    assert!(state.apply(MenuBarEvent::Dismiss));
    assert!(!state.is_open());
}

#[test]
fn titlebar_press_or_backdrop_click_dismisses_any_open_dropdown() {
    // Titlebar blank-area press and the outside-click backdrop both forward
    // `Dismiss` (backdrop listens to every pointer button). Any open top-level
    // menu with an expanded submenu must close completely.
    for top in TopMenu::ALL {
        let mut state = MenuBarState::new();
        assert!(state.apply(MenuBarEvent::ToggleTop(top.index())));
        assert!(state.apply(MenuBarEvent::HoverRow {
            index: 4,
            has_submenu: true,
        }));
        assert!(state.apply(MenuBarEvent::Dismiss));
        assert!(!state.is_open(), "{top:?} dropdown stayed open");
        assert_eq!(state.submenu_index(), None);
    }
}

#[test]
fn backdrop_listens_to_any_pointer_button() {
    let source = include_str!("menu_bar.rs");
    assert!(
        source.contains("on_any_mouse_down"),
        "backdrop must dismiss on left/right/middle presses"
    );
    assert!(
        !source.contains("on_mouse_down"),
        "backdrop must not be restricted to a single pointer button"
    );
}

#[test]
fn chosen_row_runs_through_workspace_menu_command() {
    let source = include_str!("menu_bar.rs");
    assert!(
        source.contains("this.on_menu_command(command"),
        "dropdown clicks must route through WorkspaceView::on_menu_command"
    );
    assert!(
        !source.contains("window.dispatch_action("),
        "dropdown must not bypass editor focus routing"
    );
}
