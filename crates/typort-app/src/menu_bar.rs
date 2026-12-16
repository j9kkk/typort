//! Windows/Linux in-titlebar horizontal menu bar and dropdown panels.
//!
//! The menu data (labels, ordering, shortcuts, dynamic "最近文件" slot) comes
//! exclusively from [`crate::menu_spec`]; this module only owns the dropdown
//! state machine and its theme-token styling (global 1px border, control /
//! panel radii from [`ThemeTokens`]). Every interactive row forwards its event
//! to `WorkspaceView`, which closes the menu and runs the command through
//! [`WorkspaceView::on_menu_command`]: focus returns to the editor for
//! editor-owned commands, then the shared GPUI action is dispatched through
//! the same window dispatch path used by the native macOS menu.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FontFallbacks, FontWeight, Hsla,
    IntoElement, MouseDownEvent, MouseMoveEvent, PathBuilder, Rgba, Stateful, Window, anchored,
    canvas, deferred, div, font, point, px,
};
use typort_theme::{Color, ThemeTokens};

use crate::menu_spec::{self, MenuRow, MenuRowItem, RecentFile, ShortcutPlatform, TopMenu};
use crate::workspace::WorkspaceView;

/// Identifier of the menu bar row (anchors the anchored dropdown panels).
pub const MENU_BAR_ID: &str = "typort-menu-bar";
/// Identifier of the transparent outside-click backdrop below the titlebar.
pub const MENU_BACKDROP_ID: &str = "typort-menu-backdrop";
/// Width of every dropdown panel (main dropdown and the "最近文件" submenu).
pub const MENU_PANEL_WIDTH: f32 = 240.0;
/// Width of the submenu chevron glyph.
pub const CHEVRON_WIDTH: f32 = 6.0;
/// Height of the submenu chevron glyph.
pub const CHEVRON_HEIGHT: f32 = 10.0;

/// Pure dropdown state machine: which top-level menu is open and which row
/// currently shows its submenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuBarState {
    open: Option<usize>,
    submenu: Option<usize>,
}

impl MenuBarState {
    /// Closed state (no menu, no submenu).
    pub const fn new() -> Self {
        Self {
            open: None,
            submenu: None,
        }
    }

    /// Whether any dropdown is open.
    pub const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Currently open top-level menu index.
    pub const fn open_index(&self) -> Option<usize> {
        self.open
    }

    /// Row index (inside the open menu) whose submenu is expanded.
    pub const fn submenu_index(&self) -> Option<usize> {
        self.submenu
    }

    /// Click on a top-level menu button: toggles it closed when already open,
    /// otherwise opens it (and resets any submenu). Out-of-range indices are
    /// ignored.
    pub fn toggle(&mut self, index: usize) -> bool {
        if index >= menu_spec::MENU_COUNT {
            return false;
        }
        if self.open == Some(index) {
            self.open = None;
            self.submenu = None;
        } else {
            self.open = Some(index);
            self.submenu = None;
        }
        true
    }

    /// Hover over another top-level menu button while one is open: switches
    /// the open dropdown to `index`. Closed menu bars do not open on hover.
    pub fn hover_top(&mut self, index: usize) -> bool {
        if index >= menu_spec::MENU_COUNT {
            return false;
        }
        match self.open {
            Some(current) if current != index => {
                self.open = Some(index);
                self.submenu = None;
                true
            }
            _ => false,
        }
    }

    /// Hover over a dropdown row: opens the submenu when the row owns one,
    /// clears it when hovering a plain row.
    pub fn hover_row(&mut self, index: usize, has_submenu: bool) -> bool {
        if self.open.is_none() {
            return false;
        }
        let next = has_submenu.then_some(index);
        if self.submenu == next {
            false
        } else {
            self.submenu = next;
            true
        }
    }

    /// Closes the whole dropdown (backdrop click, `Esc`, titlebar press).
    pub fn close(&mut self) -> bool {
        let was_open = self.open.is_some() || self.submenu.is_some();
        self.open = None;
        self.submenu = None;
        was_open
    }

    /// Applies one forwarded menu-bar interaction, returning whether the
    /// rendered state changed and the workspace should notify.
    pub fn apply(&mut self, event: MenuBarEvent) -> bool {
        match event {
            MenuBarEvent::ToggleTop(index) => self.toggle(index),
            MenuBarEvent::HoverTop(index) => self.hover_top(index),
            MenuBarEvent::HoverRow { index, has_submenu } => self.hover_row(index, has_submenu),
            MenuBarEvent::Dismiss => self.close(),
        }
    }
}

/// Interaction forwarded from a menu-bar element to [`MenuBarState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuBarEvent {
    /// Click on a top-level menu label.
    ToggleTop(usize),
    /// Hover over a top-level menu label.
    HoverTop(usize),
    /// Hover/click on a dropdown row (opens/clears its submenu).
    HoverRow {
        /// Row index inside the open dropdown.
        index: usize,
        /// Whether that row owns a submenu.
        has_submenu: bool,
    },
    /// Dismiss the entire dropdown.
    Dismiss,
}

fn view_handler<E, F>(
    view: &Entity<WorkspaceView>,
    callback: F,
) -> impl Fn(&E, &mut Window, &mut App) + 'static
where
    E: 'static,
    F: Fn(&mut WorkspaceView, &E, &mut Window, &mut Context<WorkspaceView>) + 'static,
{
    let view = view.clone();
    move |event, window, cx| {
        view.update(cx, |this, cx| callback(this, event, window, cx));
    }
}

fn hsla(color: Color) -> Hsla {
    let [r, g, b, a] = color.to_rgba_f32();
    Rgba { r, g, b, a }.into()
}

fn ui_font(theme: &ThemeTokens, weight: u16) -> gpui::Font {
    let typo = &theme.typography;
    let mut font = font(typo.ui_font);
    font.weight = FontWeight(f32::from(weight));
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![
        typo.ui_fallback_font.to_owned(),
    ]));
    font
}

/// Renders the horizontal menu bar (six Chinese top-level labels) plus, when
/// open, the active dropdown panel, an optional submenu panel and a backdrop
/// covering the content below the titlebar.
pub fn render_menu_bar(
    theme: &ThemeTokens,
    state: &MenuBarState,
    recent: &[RecentFile],
    view: &Entity<WorkspaceView>,
    window: &Window,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let hover_bg = hsla(theme.bg_hover);
    let active_bg = hsla(theme.bg_active);
    let idle_text = hsla(theme.text_secondary);
    let active_text = hsla(theme.text_primary);
    // Top labels sit vertically centered inside the titlebar row: the anchored
    // offset compensates for the centering gap so the panel starts right under
    // the titlebar border.
    let panel_offset_y = spacing.titlebar_height - (spacing.titlebar_height - spacing.xxl) * 0.5;

    let mut bar = div()
        .id(MENU_BAR_ID)
        .flex()
        .items_center()
        .h_full()
        .flex_shrink_0()
        .pl(px(spacing.xs));

    for (index, top) in TopMenu::ALL.iter().enumerate() {
        let open = state.open_index() == Some(index);
        let item_hover_bg = if open { active_bg } else { hover_bg };
        let mut item = div()
            .id(("typort-menu-top", index))
            .occlude()
            .relative()
            .flex()
            .items_center()
            .h(px(spacing.xxl))
            .flex_shrink_0()
            .rounded(px(theme.radius_control))
            .text_size(px(typo.font_size_ui))
            .font(ui_font(
                theme,
                if open {
                    typo.font_weight_medium
                } else {
                    typo.font_weight_regular
                },
            ))
            .text_color(if open { active_text } else { idle_text })
            .when(open, |item| item.bg(active_bg))
            .cursor_pointer()
            .hover(move |style| style.bg(item_hover_bg).text_color(active_text))
            .on_mouse_move(view_handler(
                view,
                move |this, _: &MouseMoveEvent, _window, cx| {
                    this.on_menu_bar_event(MenuBarEvent::HoverTop(index), cx);
                },
            ))
            .on_click(view_handler(
                view,
                move |this, _: &ClickEvent, _window, cx| {
                    this.on_menu_bar_event(MenuBarEvent::ToggleTop(index), cx);
                },
            ))
            // Padding lives on the label child (not the anchored outer box) so
            // the anchored panel's in-place origin is the button's top-left.
            .child(div().px(px(spacing.sm)).child(top.title()));
        if open {
            let rows = menu_spec::rows_for(*top, recent, ShortcutPlatform::current());
            let dropdown = panel(
                theme,
                ("typort-menu-panel", index),
                &rows,
                state,
                view,
                true,
            );
            item = item.child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(spacing.sm))
                        .offset(point(px(0.0), px(panel_offset_y)))
                        .child(dropdown),
                )
                .with_priority(2),
            );
        }
        bar = bar.child(item);
    }

    if state.is_open() {
        let viewport = window.viewport_size();
        let backdrop_height = px((viewport.height.as_f32() - spacing.titlebar_height).max(0.0));
        bar = bar.child(
            deferred(
                anchored()
                    .position(point(px(0.0), px(spacing.titlebar_height)))
                    .child(
                        div()
                            .id(MENU_BACKDROP_ID)
                            .occlude()
                            .w(viewport.width)
                            .h(backdrop_height)
                            // Any pointer button dismisses: right/middle clicks
                            // on blank chrome must close the dropdown too.
                            .on_any_mouse_down(view_handler(
                                view,
                                |this, _: &MouseDownEvent, _window, cx| {
                                    this.on_menu_bar_event(MenuBarEvent::Dismiss, cx);
                                },
                            )),
                    ),
            )
            .with_priority(1),
        );
    }

    bar.into_any_element()
}

fn panel(
    theme: &ThemeTokens,
    id: (&'static str, usize),
    rows: &[MenuRow],
    state: &MenuBarState,
    view: &Entity<WorkspaceView>,
    main_panel: bool,
) -> Stateful<Div> {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    div()
        .id(id)
        .occlude()
        .w(px(MENU_PANEL_WIDTH))
        .py(px(spacing.xs))
        .flex()
        .flex_col()
        .rounded(px(theme.radius_panel))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .bg(hsla(theme.bg_elevated))
        .text_color(hsla(theme.text_primary))
        .font(ui_font(theme, typo.font_weight_regular))
        .children(row_elements(theme, rows, state, view, main_panel))
}

fn row_elements(
    theme: &ThemeTokens,
    rows: &[MenuRow],
    state: &MenuBarState,
    view: &Entity<WorkspaceView>,
    main_panel: bool,
) -> Vec<AnyElement> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| match row {
            MenuRow::Separator => separator_row(theme),
            MenuRow::Item(item) => item_row(theme, item, index, main_panel.then_some(index), view),
            MenuRow::Submenu { label, rows } => submenu_row(
                theme,
                index,
                label,
                rows,
                state.submenu_index() == Some(index),
                state,
                view,
            ),
        })
        .collect()
}

fn separator_row(theme: &ThemeTokens) -> AnyElement {
    let spacing = &theme.spacing;
    div()
        .mx(px(spacing.xs))
        .my(px(spacing.xs))
        .h(px(theme.border_width))
        .bg(hsla(theme.border_subtle))
        .into_any_element()
}

fn item_row(
    theme: &ThemeTokens,
    item: &MenuRowItem,
    index: usize,
    main_index: Option<usize>,
    view: &Entity<WorkspaceView>,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let enabled = item.enabled && item.command.is_some();
    let text_color = hsla(if enabled {
        theme.text_primary
    } else {
        theme.text_disabled
    });
    let shortcut_color = hsla(if enabled {
        theme.text_tertiary
    } else {
        theme.text_disabled
    });
    let hover_bg = hsla(theme.bg_hover);
    let row_height = px(spacing.xl + spacing.xs);
    let tag = if main_index.is_some() {
        "typort-menu-row"
    } else {
        "typort-submenu-row"
    };
    let command = item.command.clone();

    let mut row = div()
        .id((tag, index))
        .occlude()
        .relative()
        .flex()
        .items_center()
        .justify_between()
        .h(row_height)
        .mx(px(spacing.xs))
        .px(px(spacing.sm))
        .rounded(px(theme.radius_control))
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, typo.font_weight_regular))
        .text_color(text_color)
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(item.label.clone()),
        );
    if let Some(shortcut) = item.shortcut.clone() {
        row = row.child(
            div()
                .flex_shrink_0()
                .ml(px(spacing.md))
                .text_size(px(typo.font_size_caption))
                .text_color(shortcut_color)
                .child(shortcut),
        );
    }
    if enabled {
        if let Some(menu_row) = main_index {
            row = row.on_mouse_move(view_handler(
                view,
                move |this, _: &MouseMoveEvent, _window, cx| {
                    this.on_menu_bar_event(
                        MenuBarEvent::HoverRow {
                            index: menu_row,
                            has_submenu: false,
                        },
                        cx,
                    );
                },
            ));
        }
        row = row
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(view_handler(
                view,
                move |this, _: &ClickEvent, window, cx| {
                    if let Some(command) = command.clone() {
                        this.on_menu_command(command, window, cx);
                    }
                },
            ));
    }
    row.into_any_element()
}

fn submenu_row(
    theme: &ThemeTokens,
    index: usize,
    label: &str,
    rows: &[MenuRow],
    open: bool,
    state: &MenuBarState,
    view: &Entity<WorkspaceView>,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let hover_bg = hsla(if open {
        theme.bg_active
    } else {
        theme.bg_hover
    });
    let text_color = hsla(if open {
        theme.text_primary
    } else {
        theme.text_secondary
    });
    let row_height = px(spacing.xl + spacing.xs);
    let mut row = div()
        .id(("typort-menu-submenu", index))
        .occlude()
        .relative()
        .flex()
        .items_center()
        .h(row_height)
        .mx(px(spacing.xs))
        .rounded(px(theme.radius_control))
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, typo.font_weight_regular))
        .text_color(text_color)
        .cursor_pointer()
        .when(open, |row| row.bg(hsla(theme.bg_active)))
        .hover(move |style| style.bg(hover_bg))
        .on_mouse_move(view_handler(
            view,
            move |this, _: &MouseMoveEvent, _window, cx| {
                this.on_menu_bar_event(
                    MenuBarEvent::HoverRow {
                        index,
                        has_submenu: true,
                    },
                    cx,
                );
            },
        ))
        .on_click(view_handler(
            view,
            move |this, _: &ClickEvent, _window, cx| {
                this.on_menu_bar_event(
                    MenuBarEvent::HoverRow {
                        index,
                        has_submenu: true,
                    },
                    cx,
                );
            },
        ))
        // Keep padding on the inner row so the anchored submenu's in-place
        // origin is the row's outer left edge.
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .px(px(spacing.sm))
                .child(label.to_owned())
                .child(submenu_chevron(theme)),
        );
    if open {
        let submenu = panel(
            theme,
            ("typort-submenu-panel", index),
            rows,
            state,
            view,
            false,
        );
        row = row.child(
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(spacing.sm))
                    .offset(point(px(MENU_PANEL_WIDTH - spacing.xs * 2.0), px(0.0)))
                    .child(submenu),
            )
            .with_priority(3),
        );
    }
    row.into_any_element()
}

fn submenu_chevron(theme: &ThemeTokens) -> AnyElement {
    let color = hsla(theme.text_tertiary);
    let stroke = px(theme.border_width);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut builder = PathBuilder::stroke(stroke);
            let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            builder.move_to(at(1.5, 1.0));
            builder.line_to(at(4.5, CHEVRON_HEIGHT / 2.0));
            builder.line_to(at(1.5, CHEVRON_HEIGHT - 1.0));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(CHEVRON_WIDTH))
    .h(px(CHEVRON_HEIGHT))
    .into_any_element()
}

#[cfg(test)]
#[path = "menu_bar_tests.rs"]
mod tests;
