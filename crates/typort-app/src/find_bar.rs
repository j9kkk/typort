//! Floating in-document find & replace bar anchored to the editor area's
//! top-right corner.
//!
//! [`FindBarState`] is the pure, GPUI-free state machine: query / replacement
//! text, `Aa` / `ab` / `.*` flags, the current match list with a wrapping
//! active index, regex error reporting and the single-replace / replace-all
//! flow backed by [`typort_core::search`]. It never touches an editor; callers
//! hand it the document text (or a scratch [`TextBuffer`]) and push the
//! resulting matches into `EditorView::set_search_highlights`. Rendering
//! consumes [`ThemeTokens`] only; text fields route native / IME input
//! through [`FieldInputElement`].

use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, CursorStyle, Div, Entity, FocusHandle, FontFallbacks,
    FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Rgba, Stateful,
    Window, div, font, px,
};
use typort_core::search::{find_all, replace_all, replace_match};
use typort_core::{SearchMatch, SearchOptions, TextBuffer};
use typort_theme::{Color, ThemeTokens};

use crate::text_field::FieldInputElement;
use crate::workspace::{OVERLAY_CONTEXT, WorkspaceView};

/// Fixed width of the floating find/replace bar in logical pixels.
pub const FIND_BAR_WIDTH: f32 = 480.0;
/// Previous-match button label.
pub const PREV_LABEL: &str = "↑";
/// Next-match button label.
pub const NEXT_LABEL: &str = "↓";
/// Case-sensitivity toggle label.
pub const CASE_LABEL: &str = "Aa";
/// Whole-word toggle label.
pub const WORD_LABEL: &str = "ab";
/// Regular-expression toggle label.
pub const REGEX_LABEL: &str = ".*";
/// Close button label.
pub const CLOSE_LABEL: &str = "×";
/// Single replace button label.
pub const REPLACE_ONE_LABEL: &str = "替换";
/// Replace-all button label.
pub const REPLACE_ALL_LABEL: &str = "全部替换";
/// Query field placeholder.
pub const QUERY_PLACEHOLDER: &str = "查找";
/// Replacement field placeholder.
pub const REPLACE_PLACEHOLDER: &str = "替换为";
/// Count text shown when there are no matches.
pub const EMPTY_COUNT_LABEL: &str = "0/0";

/// Outcome of replacing the active match in a scratch buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaceEdit {
    /// Byte range of the replaced match in the pre-replace text.
    pub range: Range<usize>,
    /// Byte offset just after the inserted replacement.
    pub cursor: usize,
    /// Active match index in the post-replace match list.
    pub next_active: Option<usize>,
}

/// Pure state of the find/replace bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindBarState {
    open: bool,
    replace_visible: bool,
    query: String,
    replacement: String,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    matches: Vec<SearchMatch>,
    active: Option<usize>,
    error: Option<String>,
}

impl Default for FindBarState {
    fn default() -> Self {
        Self::new()
    }
}

impl FindBarState {
    /// Closed bar with empty query/replacement and default search options.
    pub fn new() -> Self {
        Self {
            open: false,
            replace_visible: false,
            query: String::new(),
            replacement: String::new(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
            matches: Vec::new(),
            active: None,
            error: None,
        }
    }

    /// Shows the bar; `with_replace` reveals the replacement row (`Mod+H`).
    pub fn open(&mut self, with_replace: bool) {
        self.open = true;
        self.replace_visible = with_replace;
        self.active = None;
        self.error = None;
    }

    /// Hides the bar and drops every match/highlight/error while remembering
    /// the query, replacement and option flags for the next open.
    pub fn close(&mut self) {
        self.open = false;
        self.replace_visible = false;
        self.matches.clear();
        self.active = None;
        self.error = None;
    }

    /// Whether the bar is visible.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the replacement row is revealed.
    pub fn replace_visible(&self) -> bool {
        self.replace_visible
    }

    /// Current query text.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Current replacement text.
    pub fn replacement(&self) -> &str {
        &self.replacement
    }

    /// Replaces the query text and resets the active match to the first one
    /// found by the next [`Self::refresh`].
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.active = None;
    }

    /// Replaces the replacement text.
    pub fn set_replacement(&mut self, replacement: impl Into<String>) {
        self.replacement = replacement.into();
    }

    /// `Aa` state.
    pub fn case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    /// `ab` state.
    pub fn whole_word(&self) -> bool {
        self.whole_word
    }

    /// `.*` state.
    pub fn regex(&self) -> bool {
        self.regex
    }

    /// Search options handed to `typort_core::search`.
    pub fn options(&self) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
        }
    }

    /// Flips `Aa`, resetting the active match to the first match.
    pub fn toggle_case_sensitive(&mut self) -> bool {
        self.case_sensitive = !self.case_sensitive;
        self.active = None;
        self.case_sensitive
    }

    /// Flips `ab`, resetting the active match to the first match.
    pub fn toggle_whole_word(&mut self) -> bool {
        self.whole_word = !self.whole_word;
        self.active = None;
        self.whole_word
    }

    /// Flips `.*`, resetting the active match to the first match.
    pub fn toggle_regex(&mut self) -> bool {
        self.regex = !self.regex;
        self.active = None;
        self.regex
    }

    /// Recomputes matches against `text`, keeping the active index clamped
    /// into the new match list (first match when none was active).
    pub fn refresh(&mut self, text: &str) {
        self.recompute(text, None);
    }

    /// Recomputes matches after a document swap: the active slot from the
    /// previous document is dropped so the first match of `text` becomes
    /// active and no stale byte range survives the switch.
    pub fn reset_for_document(&mut self, text: &str) {
        self.active = None;
        self.recompute(text, None);
    }

    fn recompute(&mut self, text: &str, prefer_from_byte: Option<usize>) {
        match find_all(text, &self.query, self.options()) {
            Ok(matches) => {
                self.error = None;
                self.matches = matches;
                self.active = if self.matches.is_empty() {
                    None
                } else {
                    let index = match prefer_from_byte {
                        Some(byte) => self
                            .matches
                            .iter()
                            .position(|m| m.range.start >= byte)
                            .unwrap_or(0),
                        None => self.active.unwrap_or(0),
                    };
                    Some(index.min(self.matches.len() - 1))
                };
            }
            Err(err) => {
                self.error = Some(err);
                self.matches.clear();
                self.active = None;
            }
        }
    }

    /// Current matches in document order.
    pub fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    /// Index of the active match in [`Self::matches`].
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// The active match, if any.
    pub fn active_match(&self) -> Option<&SearchMatch> {
        self.active.and_then(|index| self.matches.get(index))
    }

    /// Invalid regular-expression error, if the query failed to compile.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Total number of matches.
    pub fn total(&self) -> usize {
        self.matches.len()
    }

    /// One-based number of the active match.
    pub fn current_number(&self) -> Option<usize> {
        self.active.map(|index| index + 1)
    }

    /// `current/total` label (`3/12`, or `0/0` without matches).
    pub fn count_label(&self) -> String {
        match self.current_number() {
            Some(current) => format!("{current}/{}", self.total()),
            None => EMPTY_COUNT_LABEL.to_owned(),
        }
    }

    /// Advances to the next match, wrapping around; returns the new index.
    pub fn next(&mut self) -> Option<usize> {
        let len = self.matches.len();
        if len == 0 {
            self.active = None;
            return None;
        }
        let next = self.active.map_or(0, |index| (index + 1) % len);
        self.active = Some(next);
        Some(next)
    }

    /// Moves to the previous match, wrapping around; returns the new index.
    pub fn prev(&mut self) -> Option<usize> {
        let len = self.matches.len();
        if len == 0 {
            self.active = None;
            return None;
        }
        let prev = self.active.map_or(len - 1, |index| (index + len - 1) % len);
        self.active = Some(prev);
        Some(prev)
    }

    /// Replaces the active match in `buffer` via
    /// [`typort_core::search::replace_match`].
    ///
    /// The active match is first re-validated against `buffer`'s live text
    /// (so a stale match list captured before an external edit can never
    /// address an invalid range), and the match list is refreshed exactly
    /// once against the post-replace text. The new active match is the first
    /// one at or after the end of the inserted replacement (wrapping to the
    /// first match), so a replacement that itself contains the query text
    /// does not trap the cursor on the inserted text.
    ///
    /// Returns `None` when nothing is active.
    pub fn replace_current(&mut self, buffer: &mut TextBuffer) -> Option<ReplaceEdit> {
        // Re-derive matches from the live buffer text; the stored active
        // slot is kept when it still exists in the refreshed list.
        {
            let text = buffer.text();
            self.recompute(&text, None);
        }
        let index = self.active?;
        let matched = self.matches.get(index)?.clone();
        let replacement = self.replacement.clone();
        replace_match(buffer, &matched, &replacement);
        let cursor = matched.range.start + replacement.len();
        let post = buffer.text();
        self.recompute(&post, Some(cursor));
        Some(ReplaceEdit {
            range: matched.range,
            cursor,
            next_active: self.active,
        })
    }

    /// Replaces every match in `buffer` as one undoable core transaction
    /// ([`typort_core::search::replace_all`]) and refreshes state against the
    /// resulting text.
    pub fn replace_all(&mut self, buffer: &mut TextBuffer) -> Result<usize, String> {
        match replace_all(buffer, &self.query, &self.replacement, self.options()) {
            Ok(count) => {
                self.active = None;
                let text = buffer.text();
                self.recompute(&text, None);
                Ok(count)
            }
            Err(err) => {
                self.error = Some(err.clone());
                self.matches.clear();
                self.active = None;
                Err(err)
            }
        }
    }
}

/// Seeds the find query from a non-empty single-line editor selection,
/// trimming surrounding whitespace. Multi-line selections return `None`.
pub fn selection_query(text: &str, selection: Range<usize>) -> Option<String> {
    let slice = text.get(selection)?;
    if slice.contains('\n') || slice.contains('\r') {
        return None;
    }
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Focus handles for the find bar controls so the shared focus-ring tokens
/// apply uniformly.
#[derive(Debug, Clone)]
pub struct FindBarFocusHandles {
    /// Query text field.
    pub query: FocusHandle,
    /// Replacement text field.
    pub replace: FocusHandle,
    /// Previous-match button.
    pub prev: FocusHandle,
    /// Next-match button.
    pub next: FocusHandle,
    /// `Aa` case-sensitivity toggle.
    pub case_toggle: FocusHandle,
    /// `ab` whole-word toggle.
    pub word_toggle: FocusHandle,
    /// `.*` regex toggle.
    pub regex_toggle: FocusHandle,
    /// `替换` button.
    pub replace_one: FocusHandle,
    /// `全部替换` button.
    pub replace_all: FocusHandle,
    /// `×` close button.
    pub close: FocusHandle,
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

struct FieldSpec<'a> {
    id: &'static str,
    text: &'a str,
    placeholder: &'static str,
}

fn find_field(
    theme: &ThemeTokens,
    spec: FieldSpec<'_>,
    focus: &FocusHandle,
    view: &Entity<WorkspaceView>,
    on_focus: impl Fn(&mut WorkspaceView, &mut Window, &mut Context<WorkspaceView>) + 'static,
    on_key: impl Fn(&mut WorkspaceView, &KeyDownEvent, &mut Window, &mut Context<WorkspaceView>)
    + 'static,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let (display, color) = if spec.text.is_empty() {
        (spec.placeholder.to_owned(), hsla(theme.text_tertiary))
    } else {
        (spec.text.to_owned(), hsla(theme.text_primary))
    };

    let field = div()
        .id(spec.id)
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .flex()
        .items_center()
        .flex_1()
        .min_w(px(0.0))
        .h(px(spacing.xl))
        .px(px(spacing.sm))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .rounded(px(theme.radius_control))
        .bg(hsla(theme.bg))
        .text_color(color)
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, typo.font_weight_regular))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor(CursorStyle::IBeam)
        .on_mouse_down(
            MouseButton::Left,
            view_handler(view, move |this, _: &MouseDownEvent, window, cx| {
                on_focus(this, window, cx);
            }),
        )
        .on_key_down(view_handler(
            view,
            move |this, event: &KeyDownEvent, window, cx| {
                on_key(this, event, window, cx);
            },
        ))
        .child(display);

    FieldInputElement {
        view: view.clone(),
        focus: focus.clone(),
        child: field.into_any_element(),
    }
    .into_any_element()
}

fn find_button(
    theme: &ThemeTokens,
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    view: &Entity<WorkspaceView>,
    active: bool,
    on_click: impl Fn(&mut WorkspaceView, &ClickEvent, &mut Window, &mut Context<WorkspaceView>)
    + 'static,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let idle_bg = hsla(if active {
        theme.accent_subtle
    } else {
        theme.bg_secondary
    });
    let hover_bg = hsla(theme.bg_hover);
    let active_bg = hsla(theme.bg_active);
    let idle_text = hsla(if active {
        theme.accent
    } else {
        theme.text_secondary
    });
    let hover_text = hsla(theme.text_primary);
    let border = hsla(if active { theme.accent } else { theme.border });
    let font = ui_font(theme, typo.font_weight_medium);
    let font_size = px(typo.font_size_caption);

    div()
        .id(id)
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        // Keep text focus inside the find bar: clicking a control must not
        // steal keyboard focus from the query field.
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(spacing.xl))
        .min_w(px(spacing.xl))
        .px(px(spacing.xs))
        .border(px(theme.border_width))
        .border_color(border)
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(font_size)
        .font(font)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(
            view,
            move |this, event: &ClickEvent, window, cx| {
                on_click(this, event, window, cx);
            },
        ))
        .child(label)
}

/// Renders the floating find/replace bar anchored at the top-right of the
/// editor area. Returns `None` when the bar is closed.
pub fn render_find_bar(
    theme: &ThemeTokens,
    state: &FindBarState,
    view: &Entity<WorkspaceView>,
    focus: &FindBarFocusHandles,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;

    let query_field = find_field(
        theme,
        FieldSpec {
            id: "find-query-field",
            text: state.query(),
            placeholder: QUERY_PLACEHOLDER,
        },
        &focus.query,
        view,
        |this, window, cx| this.on_find_query_focus(window, cx),
        |this, event, window, cx| this.on_find_query_key_down(event, window, cx),
    );

    let count_color = hsla(if state.error().is_some() {
        theme.danger
    } else {
        theme.text_secondary
    });
    let query_row = div()
        .flex()
        .items_center()
        .gap(px(spacing.xs))
        .child(query_field)
        .child(
            div()
                .flex_shrink_0()
                .min_w(px(spacing.xxxl))
                .text_center()
                .text_size(px(typo.font_size_caption))
                .font(ui_font(theme, typo.font_weight_medium))
                .text_color(count_color)
                .child(state.count_label()),
        )
        .child(find_button(
            theme,
            "find-prev",
            PREV_LABEL,
            &focus.prev,
            view,
            false,
            |this, _, window, cx| this.on_find_prev_clicked(window, cx),
        ))
        .child(find_button(
            theme,
            "find-next",
            NEXT_LABEL,
            &focus.next,
            view,
            false,
            |this, _, window, cx| this.on_find_next_clicked(window, cx),
        ))
        .child(find_button(
            theme,
            "find-case-toggle",
            CASE_LABEL,
            &focus.case_toggle,
            view,
            state.case_sensitive(),
            |this, _, _window, cx| {
                this.on_find_case_toggled(cx);
            },
        ))
        .child(find_button(
            theme,
            "find-word-toggle",
            WORD_LABEL,
            &focus.word_toggle,
            view,
            state.whole_word(),
            |this, _, _window, cx| {
                this.on_find_word_toggled(cx);
            },
        ))
        .child(find_button(
            theme,
            "find-regex-toggle",
            REGEX_LABEL,
            &focus.regex_toggle,
            view,
            state.regex(),
            |this, _, _window, cx| {
                this.on_find_regex_toggled(cx);
            },
        ))
        .child(find_button(
            theme,
            "find-close",
            CLOSE_LABEL,
            &focus.close,
            view,
            false,
            |this, _, window, cx| this.on_find_close_clicked(window, cx),
        ));

    let mut bar = div()
        .id("typort-find-bar")
        .key_context(OVERLAY_CONTEXT)
        .occlude()
        .w(px(FIND_BAR_WIDTH))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(spacing.xs))
        .p(px(spacing.sm))
        .rounded(px(theme.radius_panel))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .bg(hsla(theme.bg_elevated))
        .text_color(hsla(theme.text_primary))
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_regular))
        .child(query_row);

    if state.replace_visible() {
        let replace_field = find_field(
            theme,
            FieldSpec {
                id: "find-replace-field",
                text: state.replacement(),
                placeholder: REPLACE_PLACEHOLDER,
            },
            &focus.replace,
            view,
            |this, window, cx| this.on_find_replace_focus(window, cx),
            |this, event, window, cx| this.on_find_replace_key_down(event, window, cx),
        );
        bar = bar.child(
            div()
                .flex()
                .items_center()
                .gap(px(spacing.xs))
                .child(replace_field)
                .child(find_button(
                    theme,
                    "find-replace-one",
                    REPLACE_ONE_LABEL,
                    &focus.replace_one,
                    view,
                    false,
                    |this, _, window, cx| this.on_find_replace_one_clicked(window, cx),
                ))
                .child(find_button(
                    theme,
                    "find-replace-all",
                    REPLACE_ALL_LABEL,
                    &focus.replace_all,
                    view,
                    false,
                    |this, _, window, cx| this.on_find_replace_all_clicked(window, cx),
                )),
        );
    }

    if let Some(error) = state.error() {
        bar = bar.child(
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(typo.font_size_caption))
                .text_color(hsla(theme.danger))
                .child(format!("正则错误：{error}")),
        );
    }

    // Full-width inset row anchors the bar to the top-right of the editor
    // area; the bar's `max_w_full()` width shrinks inside narrow canvases so
    // the query field is never clipped by the column's `overflow_hidden()`.
    div()
        .id("typort-find-bar-layer")
        .absolute()
        .top(px(spacing.sm))
        .left(px(spacing.sm))
        .right(px(spacing.sm))
        .flex()
        .justify_end()
        .child(bar)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_buffer(text: &str) -> TextBuffer {
        TextBuffer::from_str(text)
    }

    #[test]
    fn open_closes_replace_row_and_close_clears_matches() {
        let mut state = FindBarState::new();
        assert!(!state.is_open());
        state.open(false);
        assert!(state.is_open());
        assert!(!state.replace_visible());
        state.refresh("foo foo");
        state.set_query("foo");
        state.refresh("foo foo");
        assert_eq!(state.total(), 2);

        state.close();
        assert!(!state.is_open());
        assert!(!state.replace_visible());
        assert!(state.matches().is_empty());
        assert_eq!(state.active_index(), None);
        assert_eq!(state.count_label(), "0/0");
        assert_eq!(state.query(), "foo");

        state.open(true);
        assert!(state.replace_visible());
        assert_eq!(state.total(), 0, "reopening starts without stale matches");
        state.refresh("foo foo");
        assert_eq!(state.count_label(), "1/2");
    }

    #[test]
    fn refresh_finds_matches_and_reports_current_over_total() {
        let mut state = FindBarState::new();
        state.open(false);
        assert_eq!(state.count_label(), "0/0");
        state.set_query("cat");
        state.refresh("Cat cat catalog");
        assert_eq!(state.total(), 3);
        assert_eq!(state.count_label(), "1/3");
        assert_eq!(state.next(), Some(1));
        assert_eq!(state.count_label(), "2/3");
        assert_eq!(state.next(), Some(2));
        assert_eq!(state.count_label(), "3/3");
        assert_eq!(state.active_match(), state.matches().get(2));
    }

    #[test]
    fn case_word_and_regex_toggles_change_matches() {
        let mut state = FindBarState::new();
        state.open(false);
        let text = "Cat cat catalog";
        state.set_query("cat");
        state.refresh(text);
        assert_eq!(state.total(), 3, "default is case-insensitive substring");

        assert!(state.toggle_whole_word());
        assert_eq!(state.total(), 3, "toggle alone recomputes on next refresh");
        state.refresh(text);
        assert_eq!(state.total(), 2, "catalog is not a whole word");
        assert_eq!(state.count_label(), "1/2");

        assert!(state.toggle_case_sensitive());
        state.refresh(text);
        assert_eq!(state.total(), 1);
        assert_eq!(state.matches()[0].range, 4..7);

        assert!(!state.toggle_case_sensitive());
        assert!(!state.toggle_whole_word());
        assert!(state.toggle_regex());
        state.set_query("c.t");
        state.refresh(text);
        assert_eq!(
            state.total(),
            3,
            "regex c.t matches Cat, cat and the cat in catalog"
        );
        assert_eq!(state.error(), None);
        assert_eq!(
            state.options(),
            SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex: true,
            }
        );
    }

    #[test]
    fn next_and_prev_wrap_and_ignore_empty_matches() {
        let mut state = FindBarState::new();
        state.open(false);
        assert_eq!(state.next(), None);
        assert_eq!(state.prev(), None);
        assert_eq!(state.active_index(), None);

        state.set_query("a");
        state.refresh("a a a");
        assert_eq!(state.active_index(), Some(0));
        assert_eq!(state.next(), Some(1));
        assert_eq!(state.next(), Some(2));
        assert_eq!(state.next(), Some(0), "next wraps to the first match");
        assert_eq!(state.prev(), Some(2), "prev wraps to the last match");
        assert_eq!(state.prev(), Some(1));
        assert_eq!(state.count_label(), "2/3");
    }

    #[test]
    fn invalid_regex_sets_error_clears_matches_and_recovers() {
        let mut state = FindBarState::new();
        state.open(false);
        state.toggle_regex();
        state.set_query("(");
        state.refresh("text");
        assert!(state.error().is_some());
        assert!(state.matches().is_empty());
        assert_eq!(state.active_index(), None);
        assert_eq!(state.count_label(), "0/0");

        state.toggle_regex();
        state.refresh("a ( b");
        assert_eq!(state.error(), None);
        assert_eq!(state.total(), 1);
        assert_eq!(state.count_label(), "1/1");
    }

    #[test]
    fn query_and_toggle_changes_reset_active_match_to_first() {
        let mut state = FindBarState::new();
        state.open(false);
        state.set_query("a");
        state.refresh("a a a");
        state.next();
        state.next();
        assert_eq!(state.active_index(), Some(2));

        state.set_query("a");
        state.refresh("a a a");
        assert_eq!(state.active_index(), Some(0), "new query starts at first");

        state.next();
        assert_eq!(state.active_index(), Some(1));
        state.toggle_whole_word();
        state.refresh("a a a");
        assert_eq!(state.active_index(), Some(0), "flag toggle starts at first");
    }

    #[test]
    fn replace_current_advances_past_inserted_text_with_core_offsets() {
        let mut state = FindBarState::new();
        state.open(true);
        state.set_query("foo");
        state.set_replacement("foo2");
        state.refresh("foo foo foo");
        let mut buffer = text_buffer("foo foo foo");

        let edit = state.replace_current(&mut buffer).expect("active match");
        assert_eq!(edit.range, 0..3);
        assert_eq!(edit.cursor, 4);
        assert_eq!(edit.next_active, Some(1));
        assert_eq!(buffer.text(), "foo2 foo foo");
        assert_eq!(state.active_index(), Some(1));
        assert_eq!(state.active_match().unwrap().range, 5..8);
        assert_eq!(state.count_label(), "2/3");

        let edit = state.replace_current(&mut buffer).expect("second match");
        assert_eq!(edit.range, 5..8);
        assert_eq!(edit.cursor, 9);
        assert_eq!(edit.next_active, Some(2));
        assert_eq!(buffer.text(), "foo2 foo2 foo");
        assert_eq!(state.active_match().unwrap().range, 10..13);

        let edit = state.replace_current(&mut buffer).expect("third match");
        assert_eq!(edit.range, 10..13);
        assert_eq!(edit.cursor, 14);
        assert_eq!(edit.next_active, Some(0), "wraps when nothing follows");
        assert_eq!(buffer.text(), "foo2 foo2 foo2");
        assert_eq!(state.active_match().unwrap().range, 0..3);
    }

    #[test]
    fn replace_current_without_matches_is_a_noop() {
        let mut state = FindBarState::new();
        state.open(true);
        state.set_query("zzz");
        state.refresh("abc");
        let mut buffer = text_buffer("abc");
        let version = buffer.version();
        assert_eq!(state.replace_current(&mut buffer), None);
        assert_eq!(buffer.text(), "abc");
        assert_eq!(buffer.version(), version);
    }

    #[test]
    fn replace_all_rewrites_matches_and_undoes_in_one_step() {
        let mut state = FindBarState::new();
        state.open(true);
        state.set_query("a");
        state.set_replacement("b");
        state.refresh("a a a");
        let mut buffer = text_buffer("a a a");

        let count = state.replace_all(&mut buffer).expect("replace all");
        assert_eq!(count, 3);
        assert_eq!(buffer.text(), "b b b");
        assert_eq!(state.total(), 0);
        assert_eq!(state.count_label(), "0/0");
        assert_eq!(state.error(), None);

        assert!(buffer.undo().is_some());
        assert_eq!(buffer.text(), "a a a", "replace-all is a single undo step");
    }

    #[test]
    fn replace_all_reports_invalid_regex_and_zero_matches() {
        let mut state = FindBarState::new();
        state.open(true);
        state.toggle_regex();
        state.set_query("(");
        let mut buffer = text_buffer("abc");
        assert!(state.replace_all(&mut buffer).is_err());
        assert!(state.error().is_some());
        assert_eq!(state.total(), 0);
        assert_eq!(buffer.text(), "abc");

        state.toggle_regex();
        state.set_query("zzz");
        state.refresh("abc");
        let version = buffer.version();
        assert_eq!(state.replace_all(&mut buffer), Ok(0));
        assert_eq!(buffer.text(), "abc");
        assert_eq!(buffer.version(), version);
        assert_eq!(state.count_label(), "0/0");
    }

    #[test]
    fn selection_query_accepts_single_line_selection_only() {
        let text = "hello world\nsecond line";
        assert_eq!(selection_query(text, 0..5), Some("hello".to_owned()));
        assert_eq!(selection_query(text, 5..11), Some("world".to_owned()));
        assert_eq!(selection_query(text, 0..17), None, "multi-line rejected");
        assert_eq!(selection_query(text, 2..2), None, "empty rejected");
        assert_eq!(selection_query(text, 5..11), Some("world".to_owned()));
        assert_eq!(
            selection_query("  spaced  ", 0..10),
            Some("spaced".to_owned()),
            "surrounding whitespace is trimmed"
        );
        assert_eq!(selection_query(" \n ", 0..3), None);
        assert_eq!(selection_query(text, 6..11), Some("world".to_owned()));
    }

    #[test]
    fn count_label_formats_zero_and_active_matches() {
        let mut state = FindBarState::new();
        assert_eq!(state.count_label(), "0/0");
        state.open(false);
        state.set_query("x");
        state.refresh("x x x x x x x x x x x x");
        assert_eq!(state.count_label(), "1/12");
        for _ in 0..2 {
            state.next();
        }
        assert_eq!(state.count_label(), "3/12");
        state.refresh("x");
        assert_eq!(state.count_label(), "1/1", "clamps active into smaller set");
    }

    #[test]
    fn reset_for_document_drops_stale_offsets_and_restarts_at_first_match() {
        let mut state = FindBarState::new();
        state.open(false);
        state.set_query("foo");
        state.refresh("foo foo foo foo foo");
        state.next();
        state.next();
        assert_eq!(state.count_label(), "3/5");

        // Document swap: old byte ranges must vanish and active restarts.
        state.reset_for_document("xx foo");
        assert_eq!(state.total(), 1);
        assert_eq!(state.active_index(), Some(0));
        assert_eq!(state.count_label(), "1/1");
        assert_eq!(state.matches()[0].range, 3..6);
        assert!(
            state
                .matches()
                .iter()
                .all(|m| m.range.end <= "xx foo".len()),
            "no stale range from the previous document"
        );

        // A new document without matches leaves the bar open at 0/0.
        state.reset_for_document("nothing here");
        assert!(state.matches().is_empty());
        assert_eq!(state.active_index(), None);
        assert_eq!(state.count_label(), "0/0");
        assert_eq!(state.query(), "foo", "query survives the document swap");
    }

    #[test]
    fn replace_current_revalidates_stale_matches_against_live_buffer() {
        let mut state = FindBarState::new();
        state.open(true);
        state.set_query("foo");
        state.set_replacement("baz");
        state.refresh("foo foo");
        assert_eq!(state.matches()[0].range, 0..3);

        // The buffer was edited elsewhere: the stored range 0..3 no longer
        // matches "foo". Revalidation must replace the real match instead of
        // corrupting the first three bytes.
        let mut buffer = text_buffer("bar foo");
        let edit = state.replace_current(&mut buffer).expect("live match");
        assert_eq!(edit.range, 4..7);
        assert_eq!(buffer.text(), "bar baz");
        assert_eq!(state.total(), 0);
        assert_eq!(state.count_label(), "0/0");
    }

    #[test]
    fn replace_current_tail_match_wraps_and_survives_external_refresh() {
        let mut state = FindBarState::new();
        state.open(true);
        state.set_query("a");
        state.set_replacement("x");
        state.refresh("a b a");
        assert_eq!(state.next(), Some(1));
        assert_eq!(state.active_match().unwrap().range, 4..5);

        let mut buffer = text_buffer("a b a");
        let edit = state.replace_current(&mut buffer).expect("tail match");
        assert_eq!(edit.range, 4..5);
        assert_eq!(edit.cursor, 5);
        assert_eq!(edit.next_active, Some(0), "wraps to the first match");
        assert_eq!(buffer.text(), "a b x");
        assert_eq!(state.active_index(), Some(0));
        assert_eq!(state.count_label(), "1/1");

        // Simulate `EditorEvent::Changed` refreshing after the replace: the
        // active slot must not drift off the wrapped match.
        let expected = state.active_match().unwrap().range.clone();
        state.refresh(&buffer.text());
        assert_eq!(state.active_index(), Some(0));
        assert_eq!(state.active_match().unwrap().range, expected);
        assert_eq!(expected, 0..1);
    }

    #[test]
    fn replace_current_after_direct_editor_edit_advances_after_replacement() {
        let mut state = FindBarState::new();
        state.open(true);
        state.set_query("a");
        state.set_replacement("zz");
        state.refresh("a a");
        assert_eq!(state.active_index(), Some(0));

        // Direct edit in the editor (a third match appended) refreshed the
        // state through the regular Changed path.
        let mut buffer = text_buffer("a a a");
        state.refresh(&buffer.text());
        assert_eq!(state.total(), 3);

        let edit = state.replace_current(&mut buffer).expect("first match");
        assert_eq!(edit.range, 0..1);
        assert_eq!(edit.cursor, 2);
        assert_eq!(buffer.text(), "zz a a");
        assert_eq!(
            state.active_match().unwrap().range,
            3..4,
            "active sits at the first match after the inserted replacement"
        );
        assert_eq!(state.count_label(), "1/2");

        // External refresh after the replace keeps the same slot.
        state.refresh(&buffer.text());
        assert_eq!(state.active_match().unwrap().range, 3..4);
        assert_eq!(state.count_label(), "1/2");
    }
}
