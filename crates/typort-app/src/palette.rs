//! Single top-centered overlay for Quick Open (`Mod+P`) and the Command
//! Palette (`Mod+Shift+P`, or typing `>` in the palette field).
//!
//! [`PaletteState`] is the pure, GPUI-free model: mode, raw query, selection
//! index, workspace `.md` snapshot, fuzzy subsequence scoring / ranking and
//! command list. Rendering consumes [`ThemeTokens`] only and routes text input
//! through [`FieldInputElement`].

use std::ops::Range;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, CursorStyle, Entity, FocusHandle, FontFallbacks,
    FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Rgba, Window, div,
    font, px,
};
use typort_theme::{Color, ThemeTokens};

use crate::text_field::FieldInputElement;
use crate::workspace::{OVERLAY_CONTEXT, WorkspaceView};

/// Panel width in logical pixels.
pub const PALETTE_WIDTH: f32 = 560.0;
/// Maximum number of rows rendered at once.
pub const PALETTE_VISIBLE_ROWS: usize = 8;
/// Height of one result row in logical pixels.
pub const PALETTE_ROW_HEIGHT: f32 = 32.0;
/// Placeholder while matching workspace files.
pub const FILES_PLACEHOLDER: &str = "快速打开：输入文件名…";
/// Placeholder while matching commands.
pub const COMMANDS_PLACEHOLDER: &str = "命令面板：输入命令…";
/// Mode chip label for file mode.
pub const FILES_MODE_LABEL: &str = "文件";
/// Mode chip label for command mode.
pub const COMMANDS_MODE_LABEL: &str = "命令";
/// Empty-list hint when no folder is open.
pub const NO_FILES_HINT: &str = "当前工作区没有 Markdown 文件";
/// Empty-list hint when a file query matches nothing.
pub const NO_MATCHING_FILES_HINT: &str = "没有匹配的文件";
/// Empty-list hint when a command query matches nothing.
pub const NO_MATCHING_COMMANDS_HINT: &str = "没有匹配的命令";

/// Character weights used by [`fuzzy_score`].
const MATCH_SCORE: i32 = 10;
const BOUNDARY_BONUS: i32 = 14;
const BASENAME_BONUS: i32 = 4;
const CONSECUTIVE_BONUS: i32 = 14;
const NO_SCORE: i32 = i32::MIN / 4;

/// Which item family the palette is currently listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteMode {
    /// Quick open: workspace Markdown files.
    #[default]
    Files,
    /// Command palette: shell/editor actions.
    Commands,
}

/// One workspace Markdown file offered by Quick Open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteFile {
    /// Absolute path opened on execution.
    pub path: PathBuf,
    /// Workspace-relative display path with `/` separators.
    pub relative: String,
}

impl PaletteFile {
    /// Creates a palette file entry.
    pub fn new(path: impl Into<PathBuf>, relative: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            relative: relative.into(),
        }
    }

    /// Row label (the workspace-relative path).
    pub fn label(&self) -> &str {
        &self.relative
    }
}

/// Actions exposed by the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteCommand {
    ToggleSourceMode,
    ToggleFocusMode,
    ToggleTypewriterMode,
    ToggleZenMode,
    ToggleSidebar,
    ToggleTheme,
    FileNew,
    FileOpen,
    OpenFolder,
    FileSave,
    /// Open the built-in Markdown syntax manual in the editor.
    OpenMarkdownGuide,
    /// Open the built-in shortcuts cheat sheet in the editor.
    OpenShortcutsGuide,
    /// Copy the platform crash-log path to the clipboard (low-frequency
    /// diagnostic entry; lives in the command palette rather than chrome).
    CopyCrashLogPath,
    /// Check GitHub Releases for a newer version.
    CheckForUpdates,
    /// Download, verify and install the available update in place.
    InstallUpdate,
}

impl PaletteCommand {
    /// Canonical listing order (also used as the tie-break for equal scores).
    pub const ALL: [Self; 15] = [
        Self::ToggleSourceMode,
        Self::ToggleFocusMode,
        Self::ToggleTypewriterMode,
        Self::ToggleZenMode,
        Self::ToggleSidebar,
        Self::ToggleTheme,
        Self::FileNew,
        Self::FileOpen,
        Self::OpenFolder,
        Self::FileSave,
        Self::OpenMarkdownGuide,
        Self::OpenShortcutsGuide,
        Self::CopyCrashLogPath,
        Self::CheckForUpdates,
        Self::InstallUpdate,
    ];

    /// Chinese command label shown in the palette.
    pub const fn label(self) -> &'static str {
        match self {
            Self::ToggleSourceMode => "切换源码模式",
            Self::ToggleFocusMode => "专注模式",
            Self::ToggleTypewriterMode => "打字机模式",
            Self::ToggleZenMode => "禅模式",
            Self::ToggleSidebar => "切换侧边栏",
            Self::ToggleTheme => "切换主题",
            Self::FileNew => "新建文档",
            Self::FileOpen => "打开文件…",
            Self::OpenFolder => "打开文件夹…",
            Self::FileSave => "保存",
            Self::OpenMarkdownGuide => "Markdown 语法指南",
            Self::OpenShortcutsGuide => "快捷键速查",
            Self::CopyCrashLogPath => "复制崩溃日志路径",
            Self::CheckForUpdates => "检查更新",
            Self::InstallUpdate => "安装更新",
        }
    }
}

/// A row in the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteItem {
    File(PaletteFile),
    Command(PaletteCommand),
}

impl PaletteItem {
    /// Row label.
    pub fn label(&self) -> &str {
        match self {
            Self::File(file) => file.label(),
            Self::Command(command) => command.label(),
        }
    }
}

fn is_separator(ch: char) -> bool {
    matches!(ch, '/' | '\\' | '.' | '-' | '_' | ' ')
}

fn boundary(ch: char) -> bool {
    is_separator(ch)
}

fn cell_bonus((_ch, is_boundary, in_basename): (char, bool, bool)) -> i32 {
    let mut bonus = 0;
    if is_boundary {
        bonus += BOUNDARY_BONUS;
    }
    if in_basename {
        bonus += BASENAME_BONUS;
    }
    bonus
}

/// Scores `candidate` against `query` as a case-insensitive subsequence.
///
/// Returns `None` when `query` is not a subsequence of `candidate`. Every
/// matched character earns [`MATCH_SCORE`]; matches at word/path boundaries,
/// inside the basename and consecutive with the previous match earn bonuses;
/// skipped characters cost `-1`.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    if query.is_empty() {
        return Some(0);
    }
    let original: Vec<char> = candidate.chars().collect();
    let basename_start = original
        .iter()
        .rposition(|ch| *ch == '/' || *ch == '\\')
        .map_or(0, |index| index + 1);

    // (folded char, boundary, in_basename) for every folded candidate char.
    let mut cells: Vec<(char, bool, bool)> = Vec::new();
    for (index, ch) in original.iter().enumerate() {
        let at_boundary = index == 0 || boundary(original[index - 1]);
        let in_basename = index >= basename_start;
        for (offset, folded) in ch.to_lowercase().enumerate() {
            cells.push((folded, at_boundary && offset == 0, in_basename));
        }
    }

    let len = cells.len();
    if query.len() > len {
        return None;
    }

    let mut prev = vec![NO_SCORE; len];
    for (index, cell) in cells.iter().enumerate() {
        if cell.0 == query[0] {
            prev[index] = MATCH_SCORE + cell_bonus(*cell);
        }
    }

    for &wanted in &query[1..] {
        let mut cur = vec![NO_SCORE; len];
        // max(prev[k] + k) over k <= index - 2, so a gap transition costs
        // (index - 1) here and `-1` per skipped character overall.
        let mut gap_best = NO_SCORE;
        for index in 0..len {
            if index >= 2 && prev[index - 2] > NO_SCORE {
                gap_best = gap_best.max(prev[index - 2] + (index as i32 - 2));
            }
            if cells[index].0 != wanted {
                continue;
            }
            let mut best = NO_SCORE;
            if index >= 1 && prev[index - 1] > NO_SCORE {
                best = best.max(prev[index - 1] + CONSECUTIVE_BONUS);
            }
            if gap_best > NO_SCORE {
                best = best.max(gap_best - (index as i32 - 1));
            }
            if best > NO_SCORE {
                cur[index] = best + MATCH_SCORE + cell_bonus(cells[index]);
            }
        }
        prev = cur;
    }

    prev.into_iter().filter(|score| *score > NO_SCORE).max()
}

/// Ranks workspace files for `query`: score descending, then lowercase
/// relative path, then exact relative path. An empty query keeps the snapshot
/// order.
pub fn rank_files(query: &str, files: &[PaletteFile]) -> Vec<PaletteFile> {
    if query.is_empty() {
        return files.to_vec();
    }
    let mut scored: Vec<(i32, &PaletteFile)> = files
        .iter()
        .filter_map(|file| fuzzy_score(query, &file.relative).map(|score| (score, file)))
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                a.1.relative
                    .to_lowercase()
                    .cmp(&b.1.relative.to_lowercase())
            })
            .then_with(|| a.1.relative.cmp(&b.1.relative))
    });
    scored.into_iter().map(|(_, file)| file.clone()).collect()
}

/// Ranks commands for `query`: score descending, then canonical order. An
/// empty query returns [`PaletteCommand::ALL`].
pub fn rank_commands(query: &str) -> Vec<PaletteCommand> {
    if query.is_empty() {
        return PaletteCommand::ALL.to_vec();
    }
    let mut scored: Vec<(i32, usize, PaletteCommand)> = PaletteCommand::ALL
        .iter()
        .enumerate()
        .filter_map(|(index, command)| {
            fuzzy_score(query, command.label()).map(|score| (score, index, *command))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, command)| command).collect()
}

/// Slice of rows to render so `selected` stays inside a window of at most
/// `max_rows` rows.
pub fn visible_window(item_count: usize, selected: usize, max_rows: usize) -> Range<usize> {
    if item_count == 0 || max_rows == 0 {
        return 0..0;
    }
    if item_count <= max_rows {
        return 0..item_count;
    }
    let half = max_rows / 2;
    let max_start = item_count - max_rows;
    let selected = selected.min(item_count - 1);
    let start = selected.saturating_sub(half).min(max_start);
    start..start + max_rows
}

/// Interprets raw palette field text: a leading `>` always switches to command
/// mode (and is stripped for matching); otherwise the opened `base_mode` is
/// kept. Because the raw field text (including `>`) is stored verbatim, erasing
/// the prefix drops a quick-open palette back to file mode.
pub fn interpret_query(base_mode: PaletteMode, raw: &str) -> (PaletteMode, String) {
    if let Some(rest) = raw.strip_prefix('>') {
        (PaletteMode::Commands, rest.to_owned())
    } else {
        (base_mode, raw.to_owned())
    }
}

/// Pure state of the quick-open / command palette overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteState {
    open: bool,
    /// Mode the overlay was opened in (`Mod+P` files / `Mod+Shift+P` commands).
    base_mode: PaletteMode,
    /// Effective item family: `Commands` while a `>` prefix is present or when
    /// opened in command mode.
    mode: PaletteMode,
    /// Exact field text as typed / edited (including any leading `>`). Native
    /// and IME edits address this string verbatim so byte/UTF-16 marked ranges
    /// always agree with `target_text(TextInputTarget::Palette)`.
    raw: String,
    /// Matching query after stripping a leading `>` mode prefix.
    query: String,
    selected: usize,
    files: Vec<PaletteFile>,
}

impl Default for PaletteState {
    fn default() -> Self {
        Self::new()
    }
}

impl PaletteState {
    /// Closed palette in file mode.
    pub fn new() -> Self {
        Self {
            open: false,
            base_mode: PaletteMode::Files,
            mode: PaletteMode::Files,
            raw: String::new(),
            query: String::new(),
            selected: 0,
            files: Vec::new(),
        }
    }

    /// Opens the palette in `mode` with a fresh workspace file snapshot.
    pub fn open(&mut self, mode: PaletteMode, files: Vec<PaletteFile>) {
        self.open = true;
        self.base_mode = mode;
        self.mode = mode;
        self.raw.clear();
        self.query.clear();
        self.selected = 0;
        self.files = files;
    }

    /// Closes the palette and drops the transient query/snapshot.
    pub fn close(&mut self) {
        self.open = false;
        self.base_mode = PaletteMode::Files;
        self.mode = PaletteMode::Files;
        self.raw.clear();
        self.query.clear();
        self.selected = 0;
        self.files.clear();
    }

    /// Whether the overlay is visible.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Active item family.
    pub fn mode(&self) -> PaletteMode {
        self.mode
    }

    /// Exact field text (including any leading `>`); this is the string native
    /// and IME input edits address.
    pub fn field_text(&self) -> &str {
        &self.raw
    }

    /// Selected row index in [`Self::visible_items`].
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Raw field text change: stores `raw` verbatim, applies
    /// [`interpret_query`] against the opened base mode and resets selection.
    pub fn set_query(&mut self, raw: impl Into<String>) {
        let raw = raw.into();
        let (mode, query) = interpret_query(self.base_mode, &raw);
        self.mode = mode;
        self.raw = raw;
        self.query = query;
        self.selected = 0;
    }

    /// Ranked rows for the current mode and query.
    pub fn visible_items(&self) -> Vec<PaletteItem> {
        match self.mode {
            PaletteMode::Files => rank_files(&self.query, &self.files)
                .into_iter()
                .map(PaletteItem::File)
                .collect(),
            PaletteMode::Commands => rank_commands(&self.query)
                .into_iter()
                .map(PaletteItem::Command)
                .collect(),
        }
    }

    /// Number of rows currently listed.
    pub fn item_count(&self) -> usize {
        self.visible_items().len()
    }

    /// Currently highlighted row.
    pub fn selected_item(&self) -> Option<PaletteItem> {
        self.visible_items().into_iter().nth(self.selected)
    }

    /// Clamps `index` into the visible rows and selects it.
    pub fn select(&mut self, index: usize) {
        let count = self.item_count();
        self.selected = if count == 0 { 0 } else { index.min(count - 1) };
    }

    /// Moves the highlight down one row, wrapping.
    pub fn move_down(&mut self) {
        let count = self.item_count();
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected + 1) % count;
    }

    /// Moves the highlight up one row, wrapping.
    pub fn move_up(&mut self) {
        let count = self.item_count();
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected + count - 1) % count;
    }

    /// Field placeholder for the active mode.
    pub fn placeholder(&self) -> &'static str {
        match self.mode() {
            PaletteMode::Files => FILES_PLACEHOLDER,
            PaletteMode::Commands => COMMANDS_PLACEHOLDER,
        }
    }

    /// Mode chip label.
    pub fn mode_label(&self) -> &'static str {
        match self.mode() {
            PaletteMode::Files => FILES_MODE_LABEL,
            PaletteMode::Commands => COMMANDS_MODE_LABEL,
        }
    }

    /// Hint shown when the ranked list is empty.
    pub fn empty_hint(&self) -> &'static str {
        match self.mode() {
            PaletteMode::Files if self.query.is_empty() => NO_FILES_HINT,
            PaletteMode::Files => NO_MATCHING_FILES_HINT,
            PaletteMode::Commands => NO_MATCHING_COMMANDS_HINT,
        }
    }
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

/// Renders the top-centered quick-open / command palette overlay (backdrop +
/// panel). Only called while [`PaletteState::is_open`] is true.
pub fn render_palette(
    theme: &ThemeTokens,
    state: &PaletteState,
    view: &Entity<WorkspaceView>,
    focus: &FocusHandle,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;

    let (display, input_color) = if state.field_text().is_empty() {
        (state.placeholder().to_owned(), hsla(theme.text_tertiary))
    } else {
        (state.field_text().to_owned(), hsla(theme.text_primary))
    };
    let input = div()
        .id("palette-input-field")
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .flex()
        .items_center()
        .flex_1()
        .min_w(px(0.0))
        .h(px(spacing.xxl))
        .px(px(spacing.sm))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .rounded(px(theme.radius_control))
        .bg(hsla(theme.bg))
        .text_color(input_color)
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, typo.font_weight_regular))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .cursor(CursorStyle::IBeam)
        .on_mouse_down(
            MouseButton::Left,
            view_handler(view, |this, _: &MouseDownEvent, window, cx| {
                this.on_palette_input_focus(window, cx);
            }),
        )
        .on_key_down(view_handler(
            view,
            |this, event: &KeyDownEvent, window, cx| {
                this.on_palette_key_down(event, window, cx);
            },
        ))
        .child(display);

    let input_row = div()
        .flex()
        .items_center()
        .gap(px(spacing.sm))
        .p(px(spacing.sm))
        .child(FieldInputElement {
            view: view.clone(),
            focus: focus.clone(),
            child: input.into_any_element(),
        })
        .child(
            div()
                .flex_shrink_0()
                .px(px(spacing.xs))
                .py(px(spacing.xxs))
                .rounded(px(theme.radius_control))
                .bg(hsla(theme.accent_subtle))
                .text_color(hsla(theme.accent))
                .text_size(px(typo.font_size_caption))
                .font(ui_font(theme, typo.font_weight_medium))
                .child(state.mode_label()),
        );

    let items = state.visible_items();
    let list: AnyElement = if items.is_empty() {
        div()
            .px(px(spacing.md))
            .py(px(spacing.md))
            .text_size(px(typo.font_size_caption))
            .text_color(hsla(theme.text_secondary))
            .child(state.empty_hint())
            .into_any_element()
    } else {
        let window = visible_window(items.len(), state.selected(), PALETTE_VISIBLE_ROWS);
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .py(px(spacing.xs));
        for index in window {
            let item = &items[index];
            let selected = index == state.selected();
            let row_bg = hsla(if selected {
                theme.bg_selected
            } else {
                theme.bg_elevated
            });
            let hover_bg = hsla(if selected {
                theme.bg_selected
            } else {
                theme.bg_hover
            });
            let label_color = hsla(if selected {
                theme.accent
            } else {
                theme.text_primary
            });
            let weight = if selected {
                typo.font_weight_medium
            } else {
                typo.font_weight_regular
            };
            list = list.child(
                div()
                    .id(("palette-item", index))
                    .flex()
                    .items_center()
                    .h(px(PALETTE_ROW_HEIGHT))
                    .mx(px(spacing.xs))
                    .px(px(spacing.sm))
                    .rounded(px(theme.radius_control))
                    .bg(row_bg)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover_bg))
                    .on_click(view_handler(
                        view,
                        move |this, _: &ClickEvent, window, cx| {
                            this.on_palette_item_clicked(index, window, cx);
                        },
                    ))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(typo.font_size_ui))
                            .font(ui_font(theme, weight))
                            .text_color(label_color)
                            .child(item.label().to_owned()),
                    ),
            );
        }
        list.into_any_element()
    };

    let panel = div()
        .id("typort-palette-panel")
        .occlude()
        .relative()
        .w_full()
        .max_w(px(PALETTE_WIDTH))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(theme.radius_panel))
        .border(px(theme.border_width))
        .border_color(hsla(theme.border))
        .bg(hsla(theme.bg_elevated))
        .text_color(hsla(theme.text_primary))
        .font(ui_font(theme, typo.font_weight_regular))
        .child(input_row)
        .child(
            div()
                .h(px(theme.border_width))
                .w_full()
                .bg(hsla(theme.border_subtle)),
        )
        .child(list);

    div()
        .id("typort-palette")
        .key_context(OVERLAY_CONTEXT)
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .left_0()
        .flex()
        .items_start()
        .justify_center()
        .child(
            div()
                .id("palette-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .left_0()
                .bg(hsla(theme.overlay))
                .on_mouse_down(
                    MouseButton::Left,
                    view_handler(view, |this, _: &MouseDownEvent, window, cx| {
                        this.on_palette_backdrop_clicked(window, cx);
                    }),
                ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .max_w(px(PALETTE_WIDTH))
                .mx(px(spacing.lg))
                .mt(px(spacing.xxxl))
                .child(panel),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_files() -> Vec<PaletteFile> {
        vec![
            PaletteFile::new("/ws/b.md", "b.md"),
            PaletteFile::new("/ws/notes/a.md", "notes/a.md"),
            PaletteFile::new("/ws/a.md", "a.md"),
            PaletteFile::new("/ws/roadmap.md", "roadmap.md"),
        ]
    }

    #[test]
    fn fuzzy_score_requires_ordered_subsequence_and_ignores_case() {
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        assert_eq!(fuzzy_score("", ""), Some(0));
        assert_eq!(
            fuzzy_score("README", "README.md"),
            fuzzy_score("readme", "README.md")
        );
        assert_eq!(
            fuzzy_score("README", "notes/readme.md"),
            fuzzy_score("readme", "notes/readme.md")
        );
        assert_eq!(
            fuzzy_score("abc", "ab"),
            None,
            "query longer than candidate"
        );
        assert_eq!(fuzzy_score("ba", "ab"), None, "out-of-order chars rejected");
        assert_eq!(fuzzy_score("x", "abc"), None);
        assert!(fuzzy_score("notes", "notes/a.md").unwrap() > 0);
    }

    #[test]
    fn fuzzy_score_prefers_contiguous_boundary_and_basename_matches() {
        let contiguous = fuzzy_score("read", "readme.md").unwrap();
        let scattered = fuzzy_score("read", "rxexaxd.md").unwrap();
        assert!(
            contiguous > scattered,
            "contiguous {contiguous} should beat scattered {scattered}"
        );

        let at_start = fuzzy_score("note", "note.md").unwrap();
        let late = fuzzy_score("note", "xnote.md").unwrap();
        assert!(
            at_start > late,
            "boundary start {at_start} should beat mid-word {late}"
        );

        let basename = fuzzy_score("read", "notes/read.md").unwrap();
        let dir_only = fuzzy_score("read", "read/notes.md").unwrap();
        assert!(
            basename > dir_only,
            "basename match {basename} should beat directory-only {dir_only}"
        );
    }

    #[test]
    fn rank_files_sorts_by_score_then_relative_path() {
        let files = sample_files();
        assert_eq!(
            rank_files("", &files),
            files,
            "empty query preserves snapshot order"
        );

        let ranked = rank_files("a.md", &files);
        let relatives: Vec<&str> = ranked.iter().map(|file| file.relative.as_str()).collect();
        // `b.md` has no `a`; `a.md` and `notes/a.md` tie on score (same
        // basename match) and sort by relative path; `roadmap.md` matches only
        // as a scattered subsequence.
        assert_eq!(relatives, vec!["a.md", "notes/a.md", "roadmap.md"]);

        assert!(rank_files("zzz", &files).is_empty());
        assert_eq!(
            rank_files("b.md", &files),
            vec![PaletteFile::new("/ws/b.md", "b.md")]
        );
    }

    #[test]
    fn rank_commands_returns_all_in_order_and_filters_by_label() {
        assert_eq!(rank_commands(""), PaletteCommand::ALL.to_vec());
        assert_eq!(PaletteCommand::ALL.len(), 15);

        assert_eq!(rank_commands("主题"), vec![PaletteCommand::ToggleTheme]);
        assert_eq!(
            rank_commands("崩溃日志"),
            vec![PaletteCommand::CopyCrashLogPath]
        );
        assert_eq!(
            rank_commands("更新"),
            vec![
                PaletteCommand::CheckForUpdates,
                PaletteCommand::InstallUpdate
            ]
        );
        assert_eq!(
            rank_commands("检查更新"),
            vec![PaletteCommand::CheckForUpdates]
        );
        assert_eq!(rank_commands("禅"), vec![PaletteCommand::ToggleZenMode]);
        assert_eq!(
            rank_commands("打"),
            vec![
                PaletteCommand::ToggleTypewriterMode,
                PaletteCommand::FileOpen,
                PaletteCommand::OpenFolder
            ]
        );
        assert_eq!(
            rank_commands("打开文件"),
            vec![PaletteCommand::FileOpen, PaletteCommand::OpenFolder]
        );
        assert_eq!(
            rank_commands("打字机"),
            vec![PaletteCommand::ToggleTypewriterMode]
        );
        assert!(rank_commands("不存在的命令").is_empty());
    }

    #[test]
    fn interpret_query_switches_to_commands_on_leading_chevron() {
        assert_eq!(
            interpret_query(PaletteMode::Files, "notes"),
            (PaletteMode::Files, "notes".to_owned())
        );
        assert_eq!(
            interpret_query(PaletteMode::Files, ">主题"),
            (PaletteMode::Commands, "主题".to_owned())
        );
        assert_eq!(
            interpret_query(PaletteMode::Commands, "主题"),
            (PaletteMode::Commands, "主题".to_owned())
        );
        assert_eq!(
            interpret_query(PaletteMode::Commands, ">主题"),
            (PaletteMode::Commands, "主题".to_owned())
        );
        assert_eq!(
            interpret_query(PaletteMode::Files, ">>a"),
            (PaletteMode::Commands, ">a".to_owned()),
            "only one leading chevron is stripped"
        );
    }

    #[test]
    fn open_quick_files_and_command_modes_toggle_contrived_chevron() {
        let mut state = PaletteState::new();
        assert!(!state.is_open());
        assert_eq!(state.mode(), PaletteMode::Files);
        assert!(state.visible_items().is_empty());
        assert_eq!(state.empty_hint(), NO_FILES_HINT);
        assert_eq!(state.placeholder(), FILES_PLACEHOLDER);

        state.open(PaletteMode::Files, sample_files());
        assert!(state.is_open());
        assert_eq!(state.mode(), PaletteMode::Files);
        assert_eq!(state.query.as_str(), "");
        assert_eq!(state.selected(), 0);
        assert_eq!(state.empty_hint(), NO_FILES_HINT);
        assert_eq!(state.item_count(), 4);

        state.set_query("notes");
        assert_eq!(state.mode(), PaletteMode::Files);
        assert_eq!(state.query.as_str(), "notes");
        let items = state.visible_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label(), "notes/a.md");

        state.set_query(">主题");
        assert_eq!(state.mode(), PaletteMode::Commands);
        assert_eq!(
            state.field_text(),
            ">主题",
            "field keeps the prefix verbatim"
        );
        assert_eq!(state.query.as_str(), "主题");
        assert_eq!(state.placeholder(), COMMANDS_PLACEHOLDER);
        assert_eq!(state.mode_label(), COMMANDS_MODE_LABEL);
        assert_eq!(
            state.visible_items(),
            vec![PaletteItem::Command(PaletteCommand::ToggleTheme)]
        );

        // Erasing the sole `>` prefix falls back to the file mode it was
        // opened in instead of trapping the palette in command mode.
        state.set_query(">");
        assert_eq!(state.mode(), PaletteMode::Commands);
        assert_eq!(state.field_text(), ">");
        assert_eq!(state.query.as_str(), "");
        assert_eq!(state.item_count(), 15);
        state.set_query("");
        assert_eq!(
            state.mode(),
            PaletteMode::Files,
            "removing the prefix returns to files"
        );
        assert_eq!(state.field_text(), "");
        assert_eq!(state.query.as_str(), "");
        assert_eq!(state.item_count(), 4);
        assert_eq!(state.empty_hint(), NO_FILES_HINT);

        state.set_query("不存在");
        assert_eq!(state.mode(), PaletteMode::Files);
        assert!(state.visible_items().is_empty());
        assert_eq!(state.empty_hint(), NO_MATCHING_FILES_HINT);
        assert_eq!(state.selected_item(), None);
    }

    #[test]
    fn open_command_palette_mode_ignores_chevron_and_lists_all_commands() {
        let mut state = PaletteState::new();
        state.open(PaletteMode::Commands, sample_files());
        assert_eq!(state.mode(), PaletteMode::Commands);
        assert_eq!(state.item_count(), 15);
        state.set_query(">保存");
        assert_eq!(state.field_text(), ">保存");
        assert_eq!(state.query.as_str(), "保存");
        assert_eq!(
            state.visible_items(),
            vec![PaletteItem::Command(PaletteCommand::FileSave)]
        );
        // Commands opened from Mod+Shift+P stay in command mode without `>`.
        state.set_query("");
        assert_eq!(state.mode(), PaletteMode::Commands);
        assert_eq!(state.item_count(), 15);
    }

    #[test]
    fn chevron_then_chinese_ime_edits_keep_field_byte_offsets_aligned() {
        use crate::sidebar::{apply_query_utf16_edit, byte_to_utf16_in_str};

        let mut state = PaletteState::new();
        state.open(PaletteMode::Files, sample_files());
        state.set_query(">");
        assert_eq!(state.mode(), PaletteMode::Commands);
        assert_eq!(state.field_text(), ">");
        assert_eq!(state.query.as_str(), "");

        // IME preedit 1: append `主` to the raw field text (target_text).
        let (next, mark_start) = apply_query_utf16_edit(state.field_text(), None, None, "主");
        assert_eq!((next.as_str(), mark_start), (">主", 1));
        let marked = mark_start..mark_start + "主".len();
        state.set_query(next);
        assert_eq!(state.field_text(), ">主");
        assert_eq!(state.query.as_str(), "主");

        // Marked range resolves inside the exact field text (not the stripped
        // query), so UTF-16 conversion never overruns or swallows a char.
        assert_eq!(&state.field_text()[marked.clone()], "主");
        assert_eq!(byte_to_utf16_in_str(state.field_text(), marked.start), 1);
        assert_eq!(byte_to_utf16_in_str(state.field_text(), marked.end), 2);

        // IME preedit 2 replaces the marked 主 with 主题.
        let (next, mark_start) =
            apply_query_utf16_edit(state.field_text(), None, Some(marked), "主题");
        assert_eq!((next.as_str(), mark_start), (">主题", 1));
        let marked = mark_start..mark_start + "主题".len();
        state.set_query(next);
        assert_eq!(state.field_text(), ">主题");
        assert_eq!(state.query.as_str(), "主题");
        assert_eq!(&state.field_text()[marked.clone()], "主题");
        assert_eq!(byte_to_utf16_in_str(state.field_text(), marked.end), 3);

        // Commit of the marked 主题 leaves the exact same field text.
        let (next, mark_start) =
            apply_query_utf16_edit(state.field_text(), None, Some(marked), "主题");
        assert_eq!((next.as_str(), mark_start), (">主题", 1));
        state.set_query(next);
        assert_eq!(state.field_text(), ">主题");
        assert_eq!(state.query.as_str(), "主题");
        assert_eq!(state.mode(), PaletteMode::Commands);
        assert_eq!(
            state.visible_items(),
            vec![PaletteItem::Command(PaletteCommand::ToggleTheme)]
        );

        // Backspacing the whole body and then `>` returns to file mode.
        state.set_query(">");
        state.set_query("");
        assert_eq!(state.mode(), PaletteMode::Files);
    }

    #[test]
    fn set_query_resets_selection_to_zero() {
        let mut state = PaletteState::new();
        state.open(PaletteMode::Commands, Vec::new());
        state.move_down();
        state.move_down();
        assert_eq!(state.selected(), 2);
        state.set_query("主题");
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn up_down_wrap_and_wrap_in_both_command_modes() {
        let mut state = PaletteState::new();
        state.open(PaletteMode::Commands, Vec::new());
        assert_eq!(state.selected(), 0);
        assert_eq!(
            state.selected_item(),
            Some(PaletteItem::Command(PaletteCommand::ALL[0]))
        );
        state.move_up();
        assert_eq!(state.selected(), 14, "up from first wraps to last");
        assert_eq!(
            state.selected_item(),
            Some(PaletteItem::Command(PaletteCommand::InstallUpdate))
        );
        state.move_down();
        assert_eq!(state.selected(), 0, "down from last wraps to first");
        state.move_down();
        assert_eq!(state.selected(), 1);

        state.set_query("不存在");
        state.move_down();
        state.move_up();
        assert_eq!(state.selected(), 0);
        assert_eq!(state.selected_item(), None);
    }

    #[test]
    fn select_clamps_index_into_visible_rows() {
        let mut state = PaletteState::new();
        state.open(PaletteMode::Files, sample_files());
        state.set_query("a.md");
        assert_eq!(state.item_count(), 3);
        state.select(2);
        assert_eq!(state.selected(), 2);
        assert_eq!(
            state.selected_item(),
            Some(PaletteItem::File(PaletteFile::new(
                "/ws/roadmap.md",
                "roadmap.md"
            )))
        );
        state.select(99);
        assert_eq!(state.selected(), 2);
        state.select(0);
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn close_drops_query_snapshot_and_selection() {
        let mut state = PaletteState::new();
        state.open(PaletteMode::Files, sample_files());
        state.set_query("notes");
        state.move_down();
        state.close();
        assert!(!state.is_open());
        assert_eq!(state.query.as_str(), "");
        assert_eq!(state.selected(), 0);
        assert!(state.visible_items().is_empty());
        assert_eq!(state.empty_hint(), NO_FILES_HINT);

        state.open(PaletteMode::Files, sample_files());
        assert_eq!(state.query.as_str(), "");
        assert_eq!(state.selected(), 0);
        assert_eq!(state.item_count(), 4);
    }

    #[test]
    fn visible_window_keeps_selection_in_view() {
        assert_eq!(visible_window(0, 0, 8), 0..0);
        assert_eq!(visible_window(5, 3, 8), 0..5);
        assert_eq!(visible_window(8, 7, 8), 0..8);
        assert_eq!(visible_window(20, 0, 8), 0..8);
        assert_eq!(visible_window(20, 4, 8), 0..8);
        assert_eq!(visible_window(20, 10, 8), 6..14);
        assert_eq!(visible_window(20, 19, 8), 12..20);
        assert_eq!(visible_window(20, 99, 8), 12..20);
        assert_eq!(visible_window(20, 0, 0), 0..0);
    }
}
