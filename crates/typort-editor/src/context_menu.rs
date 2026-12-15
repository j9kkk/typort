//! Canvas right-click context menu.
//!
//! The menu is a minimal native-style floating layer: global `1px` border +
//! `ThemeTokens::radius_panel` (8px) corners, and every color / spacing /
//! font value comes from [`ThemeTokens`] through [`ContextMenuStyle`]. It
//! groups the common formatting commands, clipboard actions and view toggles;
//! clicking outside or pressing `Esc` closes it and returns focus to the
//! canvas.

use gpui::prelude::*;
use gpui::{
    Entity, FontFallbacks, FontWeight, Hsla, MouseButton, Pixels, Point, Rgba, div, font, px,
};
use typort_theme::{Color, ThemeTokens};

use crate::view::{EditorView, ViewMode};

/// Minimum menu width in logical pixels (layout constant, not a style token).
pub const CONTEXT_MENU_MIN_WIDTH: f32 = 220.0;

/// Commands reachable from the canvas context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContextMenuAction {
    Bold,
    Italic,
    Link,
    Heading(u8),
    Paragraph,
    Cut,
    Copy,
    Paste,
    ToggleSourceMode,
    ToggleFocusMode,
    ToggleTypewriterMode,
}

/// One row of the context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        action: ContextMenuAction,
        label: &'static str,
    },
    Separator,
}

const ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item {
        action: ContextMenuAction::Bold,
        label: "Bold",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Italic,
        label: "Italic",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Link,
        label: "Link",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Heading(1),
        label: "Heading 1",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Heading(2),
        label: "Heading 2",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Heading(3),
        label: "Heading 3",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Paragraph,
        label: "Paragraph",
    },
    MenuEntry::Separator,
    MenuEntry::Item {
        action: ContextMenuAction::Cut,
        label: "Cut",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Copy,
        label: "Copy",
    },
    MenuEntry::Item {
        action: ContextMenuAction::Paste,
        label: "Paste",
    },
    MenuEntry::Separator,
    MenuEntry::Item {
        action: ContextMenuAction::ToggleSourceMode,
        label: "Source Mode",
    },
    MenuEntry::Item {
        action: ContextMenuAction::ToggleFocusMode,
        label: "Focus Mode",
    },
    MenuEntry::Item {
        action: ContextMenuAction::ToggleTypewriterMode,
        label: "Typewriter Mode",
    },
];

/// Entries of the canvas context menu in display order.
pub fn context_menu_entries() -> &'static [MenuEntry] {
    ENTRIES
}

/// Shortcut hint rendered on the right edge of a menu row.
pub fn context_menu_shortcut(action: ContextMenuAction, macos: bool) -> Option<String> {
    let prefix = if macos { "⌘" } else { "Ctrl+" };
    match action {
        ContextMenuAction::Bold => Some(format!("{prefix}B")),
        ContextMenuAction::Italic => Some(format!("{prefix}I")),
        ContextMenuAction::Link => Some(format!("{prefix}K")),
        ContextMenuAction::Heading(level) => Some(format!("{prefix}{level}")),
        ContextMenuAction::Paragraph => Some(format!("{prefix}0")),
        ContextMenuAction::Cut => Some(format!("{prefix}X")),
        ContextMenuAction::Copy => Some(format!("{prefix}C")),
        ContextMenuAction::Paste => Some(format!("{prefix}V")),
        ContextMenuAction::ToggleSourceMode => Some(format!("{prefix}/")),
        ContextMenuAction::ToggleFocusMode => Some("F8".to_owned()),
        ContextMenuAction::ToggleTypewriterMode => Some("F9".to_owned()),
    }
}

/// Checked-state of a menu row for the current editor state (`None` for
/// non-toggle commands).
pub fn context_menu_checked(
    action: ContextMenuAction,
    mode: ViewMode,
    focus_mode: bool,
    typewriter_mode: bool,
) -> Option<bool> {
    match action {
        ContextMenuAction::ToggleSourceMode => Some(mode == ViewMode::Source),
        ContextMenuAction::ToggleFocusMode => Some(focus_mode),
        ContextMenuAction::ToggleTypewriterMode => Some(typewriter_mode),
        _ => None,
    }
}

/// Snapshot of the editor toggles needed while rendering the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextMenuChecked {
    pub mode: ViewMode,
    pub focus_mode: bool,
    pub typewriter_mode: bool,
}

impl ContextMenuChecked {
    pub fn is_checked(&self, action: ContextMenuAction) -> Option<bool> {
        context_menu_checked(action, self.mode, self.focus_mode, self.typewriter_mode)
    }
}

/// All visual values used by the context menu, derived from [`ThemeTokens`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextMenuStyle {
    pub background: Color,
    pub border: Color,
    pub border_width: f32,
    pub radius: f32,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub accent: Color,
    pub hover_bg: Color,
    pub active_bg: Color,
    pub separator: Color,
    pub padding: f32,
    pub item_padding_x: f32,
    pub item_padding_y: f32,
    pub font_size: f32,
    pub font_weight: u16,
}

/// Build the context-menu style from the global theme token set.
pub fn context_menu_style(theme: &ThemeTokens) -> ContextMenuStyle {
    ContextMenuStyle {
        background: theme.bg_elevated,
        border: theme.border,
        border_width: theme.border_width,
        radius: theme.radius_panel,
        text_primary: theme.text_primary,
        text_secondary: theme.text_tertiary,
        accent: theme.accent,
        hover_bg: theme.bg_hover,
        active_bg: theme.bg_active,
        separator: theme.border_subtle,
        padding: theme.spacing.xs,
        item_padding_x: theme.spacing.sm,
        item_padding_y: theme.spacing.xs + theme.spacing.xxs,
        font_size: theme.typography.font_size_ui,
        font_weight: theme.typography.font_weight_regular,
    }
}

/// Open/close bookkeeping for the canvas context menu.
///
/// `close` reports whether a menu was actually open so the view knows it must
/// hand focus back to the canvas focus handle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContextMenuController {
    open: Option<ContextMenuState>,
}

impl ContextMenuController {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn state(&self) -> Option<&ContextMenuState> {
        self.open.as_ref()
    }

    pub fn open_at(&mut self, position: Point<Pixels>) {
        self.open = Some(ContextMenuState { position });
    }

    /// Close the menu; returns `true` when it was open (focus restore needed).
    pub fn close(&mut self) -> bool {
        self.open.take().is_some()
    }
}

/// Where the floating menu is anchored in window coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextMenuState {
    position: Point<Pixels>,
}

impl ContextMenuState {
    pub fn new(position: Point<Pixels>) -> Self {
        Self { position }
    }

    pub fn position(&self) -> Point<Pixels> {
        self.position
    }
}

fn hsla(color: Color) -> Hsla {
    let [r, g, b, a] = color.to_rgba_f32();
    Rgba { r, g, b, a }.into()
}

fn menu_font(theme: &ThemeTokens, weight: u16) -> gpui::Font {
    let typo = &theme.typography;
    let mut font = font(typo.ui_font);
    font.weight = FontWeight(f32::from(weight));
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![
        typo.ui_fallback_font.to_owned(),
    ]));
    font
}

fn render_item(
    theme: &ThemeTokens,
    style: &ContextMenuStyle,
    checked: ContextMenuChecked,
    action: ContextMenuAction,
    label: &'static str,
    view: Entity<EditorView>,
) -> impl IntoElement {
    let label_font = menu_font(theme, style.font_weight);
    let shortcut_font = menu_font(theme, theme.typography.font_weight_regular);
    let text_color = hsla(style.text_primary);
    let shortcut_color = hsla(style.text_secondary);
    let accent_color = hsla(style.accent);
    let hover_bg = hsla(style.hover_bg);
    let active_bg = hsla(style.active_bg);
    let font_size = px(style.font_size);
    let is_checked = checked.is_checked(action) == Some(true);
    let shortcut = context_menu_shortcut(action, cfg!(target_os = "macos"));
    let click_view = view.clone();

    div()
        .id(label)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(style.item_padding_x))
        .w_full()
        .px(px(style.item_padding_x))
        .py(px(style.item_padding_y))
        .rounded(px(theme.radius_control))
        .text_color(text_color)
        .text_size(font_size)
        .font(label_font)
        .cursor_pointer()
        .hover(move |hover| hover.bg(hover_bg))
        .active(move |active| active.bg(active_bg))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_event, window, cx| {
            click_view.update(cx, |this, cx| {
                this.activate_context_menu_action(action, window, cx);
            });
        })
        .child(
            div()
                .w(px(style.font_size))
                .flex_shrink_0()
                .text_color(accent_color)
                .child(if is_checked { "✓" } else { "" }),
        )
        .child(div().flex().flex_grow(1.0).child(label.to_owned()))
        .when_some(shortcut, |row, hint| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_color(shortcut_color)
                    .text_size(px(theme.typography.font_size_caption))
                    .font(shortcut_font)
                    .child(hint),
            )
        })
}

/// Render the floating right-click menu. The caller positions it with
/// `anchored()` at [`ContextMenuState::position`].
pub fn render_context_menu(
    theme: &ThemeTokens,
    checked: ContextMenuChecked,
    view: Entity<EditorView>,
) -> impl IntoElement {
    let style = context_menu_style(theme);
    let out_view = view.clone();
    let key_view = view.clone();
    let separator_color = hsla(style.separator);
    let separator_height = px(style.border_width);

    div()
        .id("typort-context-menu")
        .occlude()
        .flex()
        .flex_col()
        .w(px(CONTEXT_MENU_MIN_WIDTH))
        .p(px(style.padding))
        .bg(hsla(style.background))
        .border(px(style.border_width))
        .border_color(hsla(style.border))
        .rounded(px(style.radius))
        .font(menu_font(theme, style.font_weight))
        .text_size(px(style.font_size))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_mouse_down_out(move |_, window, cx| {
            out_view.update(cx, |this, cx| this.close_context_menu(window, cx));
        })
        .on_key_down(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                key_view.update(cx, |this, cx| this.close_context_menu(window, cx));
            }
        })
        .children(context_menu_entries().iter().map(|entry| {
            match entry {
                MenuEntry::Separator => div()
                    .my(px(style.padding))
                    .h(separator_height)
                    .w_full()
                    .bg(separator_color)
                    .into_any_element(),
                MenuEntry::Item { action, label } => {
                    render_item(theme, &style, checked, *action, label, view.clone())
                        .into_any_element()
                }
            }
        }))
}
