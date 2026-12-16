//! Typora-style left sidebar: workspace file tree, live outline and
//! cross-file workspace search in one collapsible panel.
//!
//! [`SidebarState`] is the pure, GPUI-free state model (visibility, tab,
//! width clamping + drag resize math, folder tree expand/collapse, flattened
//! article list, active outline calculation, workspace switching and search
//! hits) covered by unit tests at the bottom of this file. Rendering helpers
//! consume [`ThemeTokens`] exclusively — no hard-coded colors, radii or
//! border widths. The search field routes native/IME text input through
//! [`SidebarInputElement`], which installs GPUI's `ElementInputHandler` for
//! the focused search handle.

use std::collections::HashSet;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Div, Element, ElementId,
    ElementInputHandler, Entity, FocusHandle, FontFallbacks, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, Pixels,
    Rgba, Stateful, Window, div, font, px,
};
use typort_core::{
    FileEntry, OutlineItem, SearchOptions, WorkspaceHit, scan_markdown_tree, search_workspace,
};
use typort_theme::{Color, ThemeTokens};

use crate::workspace::WorkspaceView;

/// Default sidebar width in logical pixels.
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 240.0;
/// Minimum sidebar width when dragging the resize handle.
pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;
/// Maximum sidebar width when dragging the resize handle.
pub const SIDEBAR_MAX_WIDTH: f32 = 360.0;
/// Width of the right-edge drag hot zone inside the sidebar.
pub const SIDEBAR_RESIZE_HANDLE_WIDTH: f32 = 4.0;
/// Upper bound of hits returned by a workspace search.
pub const SIDEBAR_SEARCH_MAX_HITS: usize = 100;

/// Tab labels of the single sidebar container.
pub const SIDEBAR_FILES_TAB_LABEL: &str = "文件";
pub const SIDEBAR_OUTLINE_TAB_LABEL: &str = "大纲";
pub const SIDEBAR_SEARCH_TAB_LABEL: &str = "搜索";

/// Labels of the Files view mode switch.
pub const SIDEBAR_TREE_MODE_LABEL: &str = "文件树";
pub const SIDEBAR_FLAT_MODE_LABEL: &str = "文章列表";

/// Button label for the empty-workspace guidance.
pub const SIDEBAR_OPEN_FOLDER_LABEL: &str = "打开文件夹";
/// Compact "new file" action in the Files header.
pub const SIDEBAR_NEW_FILE_LABEL: &str = "＋新建";
/// Empty-state hints.
pub const SIDEBAR_NO_WORKSPACE_HINT: &str = "尚未打开文件夹";
pub const SIDEBAR_EMPTY_WORKSPACE_HINT: &str = "该文件夹内没有 Markdown 文件";
pub const SIDEBAR_EMPTY_OUTLINE_HINT: &str = "当前文档暂无标题";
pub const SIDEBAR_EMPTY_HEADING_TITLE: &str = "（空标题）";
pub const SIDEBAR_SEARCH_PLACEHOLDER: &str = "搜索工作区…";
pub const SIDEBAR_SEARCH_CASE_LABEL: &str = "Aa";
pub const SIDEBAR_SEARCH_NO_WORKSPACE_HINT: &str = "打开文件夹后可搜索工作区";
pub const SIDEBAR_SEARCH_EMPTY_HINT: &str = "输入关键词搜索工作区";
pub const SIDEBAR_SEARCH_NO_HITS_HINT: &str = "没有找到匹配内容";

/// The three unified sidebar views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    /// Workspace file tree / flat article list.
    Files,
    /// Live H1–H6 outline of the active document.
    Outline,
    /// Cross-file workspace keyword search.
    Search,
}

impl SidebarTab {
    /// Tab order in the top switch bar.
    pub const ALL: [Self; 3] = [Self::Files, Self::Outline, Self::Search];

    /// Compact label rendered in the switch bar.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Files => SIDEBAR_FILES_TAB_LABEL,
            Self::Outline => SIDEBAR_OUTLINE_TAB_LABEL,
            Self::Search => SIDEBAR_SEARCH_TAB_LABEL,
        }
    }

    /// Stable element id for the tab button.
    pub const fn element_id(self) -> &'static str {
        match self {
            Self::Files => "sidebar-tab-files",
            Self::Outline => "sidebar-tab-outline",
            Self::Search => "sidebar-tab-search",
        }
    }
}

/// Files view presentation: nested tree or flat article list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileViewMode {
    /// Collapsible directory tree.
    Tree,
    /// Flat list of every Markdown article in the workspace.
    Flat,
}

impl FileViewMode {
    /// Modes in segmented-control order.
    pub const ALL: [Self; 2] = [Self::Tree, Self::Flat];

    /// Label rendered on the mode button.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tree => SIDEBAR_TREE_MODE_LABEL,
            Self::Flat => SIDEBAR_FLAT_MODE_LABEL,
        }
    }

    /// Stable element id for the mode button.
    pub const fn element_id(self) -> &'static str {
        match self {
            Self::Tree => "sidebar-mode-tree",
            Self::Flat => "sidebar-mode-flat",
        }
    }
}

/// One rendered file-tree row, already resolved for the active view mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    /// Absolute path of the file or directory.
    pub path: PathBuf,
    /// Display name (last path component).
    pub name: String,
    /// Nesting depth used for horizontal indentation.
    pub depth: usize,
    /// Whether this row is a directory.
    pub is_dir: bool,
    /// Whether this directory is collapsed (always false for files).
    pub collapsed: bool,
}

/// Clamps a sidebar width to `SIDEBAR_MIN_WIDTH..=SIDEBAR_MAX_WIDTH`;
/// non-finite input falls back to [`SIDEBAR_DEFAULT_WIDTH`].
pub fn clamp_sidebar_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
    } else {
        SIDEBAR_DEFAULT_WIDTH
    }
}

/// Width after dragging the right-edge handle: `start_width` shifted by
/// `delta_x` logical pixels, then clamped to the allowed range.
pub fn resized_sidebar_width(start_width: f32, delta_x: f32) -> f32 {
    let delta = if delta_x.is_finite() { delta_x } else { 0.0 };
    clamp_sidebar_width(start_width + delta)
}

/// Whether `path` lives inside `root` (or is `root` itself).
pub fn is_within_workspace(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

/// Basename of the workspace root used in the Files header.
pub fn workspace_name(root: Option<&Path>) -> String {
    root.and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SIDEBAR_FILES_TAB_LABEL.to_owned())
}

/// Short label of a workspace file for previews: relative to `root` when
/// possible, otherwise the plain file name (or full path as a last resort).
pub fn workspace_display_path(root: Option<&Path>, path: &Path) -> String {
    if let Some(relative) = root.and_then(|root| path.strip_prefix(root).ok())
        && !relative.as_os_str().is_empty()
    {
        return relative.to_string_lossy().replace('\\', "/");
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Resolves the visible file rows for `mode`.
///
/// * [`FileViewMode::Tree`] walks `tree` depth-first, keeping only children of
///   expanded directories (`collapsed` holds collapsed directory paths).
/// * [`FileViewMode::Flat`] lists every Markdown file in DFS order at depth 0.
pub fn file_rows(
    tree: &[FileEntry],
    collapsed: &HashSet<PathBuf>,
    mode: FileViewMode,
) -> Vec<FileRow> {
    fn walk_tree(
        entries: &[FileEntry],
        collapsed: &HashSet<PathBuf>,
        depth: usize,
        out: &mut Vec<FileRow>,
    ) {
        for entry in entries {
            let is_collapsed = entry.is_dir && collapsed.contains(&entry.path);
            out.push(FileRow {
                path: entry.path.clone(),
                name: entry.name.clone(),
                depth,
                is_dir: entry.is_dir,
                collapsed: is_collapsed,
            });
            if entry.is_dir && !is_collapsed {
                walk_tree(&entry.children, collapsed, depth + 1, out);
            }
        }
    }

    fn walk_flat(entries: &[FileEntry], out: &mut Vec<FileRow>) {
        for entry in entries {
            if entry.is_dir {
                walk_flat(&entry.children, out);
            } else {
                out.push(FileRow {
                    path: entry.path.clone(),
                    name: entry.name.clone(),
                    depth: 0,
                    is_dir: false,
                    collapsed: false,
                });
            }
        }
    }

    let mut rows = Vec::new();
    match mode {
        FileViewMode::Tree => walk_tree(tree, collapsed, 0, &mut rows),
        FileViewMode::Flat => walk_flat(tree, &mut rows),
    }
    rows
}

/// Index of the outline item owning `viewport_byte`: the last heading whose
/// byte offset is at or before the viewport anchor. Returns `None` when the
/// document has no headings or the viewport is still in a preamble before the
/// first heading.
pub fn active_outline_index(outline: &[OutlineItem], viewport_byte: usize) -> Option<usize> {
    let mut active = None;
    for (index, item) in outline.iter().enumerate() {
        if item.byte_offset <= viewport_byte {
            active = Some(index);
        } else {
            break;
        }
    }
    active
}

/// UTF-16 code unit offset of `byte` inside `text`, clamped to the text.
pub fn byte_to_utf16_in_str(text: &str, byte: usize) -> usize {
    let mut clamped = byte.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    text[..clamped].encode_utf16().count()
}

/// UTF-8 byte offset of `utf16` inside `text`, snapped to a character
/// boundary (`text.len()` when past the end).
pub fn utf16_to_byte_in_str(text: &str, utf16: usize) -> usize {
    let mut units = 0usize;
    for (byte, ch) in text.char_indices() {
        if units >= utf16 {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

/// Applies one text-input edit to the search query.
///
/// Priority: an explicit UTF-16 range from the platform, then the active IME
/// marked byte range, otherwise an append at the end. Returns the updated
/// query together with the byte offset where `replacement` starts (used to
/// track the new IME marked range).
pub fn apply_query_utf16_edit(
    query: &str,
    range_utf16: Option<Range<usize>>,
    marked_bytes: Option<Range<usize>>,
    replacement: &str,
) -> (String, usize) {
    let (start, end) = if let Some(range) = range_utf16 {
        let start = utf16_to_byte_in_str(query, range.start);
        let end = utf16_to_byte_in_str(query, range.end).max(start);
        (start, end)
    } else if let Some(range) = marked_bytes {
        let start = snap_byte(query, range.start);
        let end = snap_byte(query, range.end).max(start);
        (start, end)
    } else {
        (query.len(), query.len())
    };
    let mut next = String::with_capacity(query.len() + replacement.len());
    next.push_str(&query[..start]);
    next.push_str(replacement);
    next.push_str(&query[end..]);
    (next, start)
}

/// Extracts `range_utf16` from `query`, returning the text and the clamped
/// UTF-16 range actually covered.
pub fn query_text_for_utf16_range(
    query: &str,
    range_utf16: Range<usize>,
) -> (String, Range<usize>) {
    let start = utf16_to_byte_in_str(query, range_utf16.start);
    let end = utf16_to_byte_in_str(query, range_utf16.end).max(start);
    let adjusted_start = byte_to_utf16_in_str(query, start);
    let adjusted_end = byte_to_utf16_in_str(query, end);
    (query[start..end].to_owned(), adjusted_start..adjusted_end)
}

fn snap_byte(text: &str, byte: usize) -> usize {
    let mut clamped = byte.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    clamped
}

/// Complete pure state of the left sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarState {
    visible: bool,
    tab: SidebarTab,
    width: f32,
    file_mode: FileViewMode,
    root: Option<PathBuf>,
    tree: Vec<FileEntry>,
    collapsed_dirs: HashSet<PathBuf>,
    active_file: Option<PathBuf>,
    outline: Vec<OutlineItem>,
    viewport_byte: usize,
    active_outline: Option<usize>,
    query: String,
    case_sensitive: bool,
    hits: Vec<WorkspaceHit>,
    search_error: Option<String>,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarState {
    /// Visible sidebar on the Files tab, `240px` wide, tree presentation and
    /// no workspace yet.
    pub fn new() -> Self {
        Self {
            visible: true,
            tab: SidebarTab::Files,
            width: SIDEBAR_DEFAULT_WIDTH,
            file_mode: FileViewMode::Tree,
            root: None,
            tree: Vec::new(),
            collapsed_dirs: HashSet::new(),
            active_file: None,
            outline: Vec::new(),
            viewport_byte: 0,
            active_outline: None,
            query: String::new(),
            case_sensitive: false,
            hits: Vec::new(),
            search_error: None,
        }
    }

    /// Whether the sidebar panel is expanded.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Current sidebar width in logical pixels (already clamped).
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Workspace root chosen through `OpenFolder`.
    pub fn workspace_root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Current workspace search query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Hits of the last workspace search.
    pub fn hits(&self) -> &[WorkspaceHit] {
        &self.hits
    }

    /// Visible file rows for the active [`FileViewMode`].
    pub fn file_rows(&self) -> Vec<FileRow> {
        file_rows(&self.tree, &self.collapsed_dirs, self.file_mode)
    }

    /// Every Markdown file in the workspace tree, depth-first in tree display
    /// order (a directory's subtree before its sibling files). Used as the
    /// Quick Open snapshot.
    pub fn markdown_files(&self) -> Vec<PathBuf> {
        fn collect(entries: &[FileEntry], out: &mut Vec<PathBuf>) {
            for entry in entries {
                if entry.is_dir {
                    collect(&entry.children, out);
                } else {
                    out.push(entry.path.clone());
                }
            }
        }
        let mut files = Vec::new();
        collect(&self.tree, &mut files);
        files
    }

    /// Expands/collapses the sidebar panel and returns the new visibility.
    pub fn toggle_visible(&mut self) -> bool {
        self.visible = !self.visible;
        self.visible
    }

    /// Sets sidebar visibility explicitly (Zen mode restores the exact
    /// pre-Zen flag on exit).
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Switches the active view, refreshing workspace hits when entering
    /// Search so results reflect edits made since the last query.
    pub fn select_tab(&mut self, tab: SidebarTab) {
        self.tab = tab;
        if tab == SidebarTab::Search {
            self.refresh_search();
        }
    }

    /// Expands the sidebar onto the Search tab (`Mod+Shift+F`).
    pub fn focus_search(&mut self) {
        self.visible = true;
        self.tab = SidebarTab::Search;
        self.refresh_search();
    }

    /// Single-file mode (no workspace root): land on the Outline tab.
    /// Keeping a workspace open leaves the current tab untouched.
    pub fn show_single_file_outline(&mut self) {
        if self.root.is_none() {
            self.tab = SidebarTab::Outline;
        }
    }

    /// Sets the sidebar width with `200px..=360px` clamping.
    pub fn set_width(&mut self, width: f32) {
        self.width = clamp_sidebar_width(width);
    }

    /// Replaces the workspace root with a freshly scanned tree.
    pub fn set_workspace(&mut self, root: PathBuf, tree: Vec<FileEntry>) {
        self.active_file = self
            .active_file
            .take()
            .filter(|path| is_within_workspace(path, &root));
        self.root = Some(root);
        self.tree = tree;
        self.collapsed_dirs.clear();
        self.tab = SidebarTab::Files;
        self.visible = true;
        self.refresh_search();
    }

    /// Scans `root` and installs it as the current workspace. On scan error
    /// the previous workspace state is left untouched.
    pub fn open_workspace(&mut self, root: PathBuf) -> io::Result<()> {
        let tree = scan_markdown_tree(&root)?;
        self.set_workspace(root, tree);
        Ok(())
    }

    /// Toggles collapse state of directory `path`; returns whether it is now
    /// collapsed.
    pub fn toggle_dir(&mut self, path: &Path) -> bool {
        if !self.collapsed_dirs.remove(path) {
            self.collapsed_dirs.insert(path.to_path_buf());
            return true;
        }
        false
    }

    /// Switches between tree and flat article list presentation.
    pub fn set_file_mode(&mut self, mode: FileViewMode) {
        self.file_mode = mode;
    }

    /// Highlights `path` as the active document in the Files view.
    pub fn set_active_file(&mut self, path: Option<PathBuf>) {
        self.active_file = path;
    }

    /// Replaces the outline (e.g. after an edit or document load) and
    /// recomputes the highlighted item against the retained viewport offset.
    pub fn set_outline(&mut self, outline: Vec<OutlineItem>) {
        self.outline = outline;
        self.active_outline = active_outline_index(&self.outline, self.viewport_byte);
    }

    /// Records the editor viewport byte offset (`EditorEvent::ViewportByteChanged`)
    /// and recomputes the highlighted outline item.
    pub fn on_viewport_byte(&mut self, offset: usize) {
        self.viewport_byte = offset;
        self.active_outline = active_outline_index(&self.outline, offset);
    }

    /// Updates the search query and re-runs the workspace search.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.refresh_search();
    }

    /// Flips case sensitivity and re-runs the workspace search.
    pub fn toggle_case_sensitive(&mut self) -> bool {
        self.case_sensitive = !self.case_sensitive;
        self.refresh_search();
        self.case_sensitive
    }

    /// Re-runs `typort_core::search_workspace` for the current root/query.
    pub fn refresh_search(&mut self) {
        self.hits.clear();
        self.search_error = None;
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.query.is_empty() {
            return;
        }
        let options = SearchOptions {
            case_sensitive: self.case_sensitive,
            ..SearchOptions::default()
        };
        match search_workspace(&root, &self.query, options, SIDEBAR_SEARCH_MAX_HITS) {
            Ok(hits) => self.hits = hits,
            Err(err) => self.search_error = Some(err),
        }
    }
}

/// Focus handles for sidebar controls so the shared focus-ring tokens apply
/// uniformly and keyboard shortcuts keep a stable target.
#[derive(Debug, Clone)]
pub struct SidebarFocusHandles {
    /// `文件` tab.
    pub files_tab: FocusHandle,
    /// `大纲` tab.
    pub outline_tab: FocusHandle,
    /// `搜索` tab.
    pub search_tab: FocusHandle,
    /// Empty-workspace `打开文件夹` button.
    pub open_folder: FocusHandle,
    /// `文件树` mode button.
    pub tree_mode: FocusHandle,
    /// `文章列表` mode button.
    pub flat_mode: FocusHandle,
    /// Compact `＋新建` button in the Files header.
    pub new_file: FocusHandle,
    /// `Aa` case-sensitivity toggle.
    pub case_toggle: FocusHandle,
    /// Workspace search text field.
    pub search_input: FocusHandle,
}

impl SidebarFocusHandles {
    fn tab(&self, tab: SidebarTab) -> &FocusHandle {
        match tab {
            SidebarTab::Files => &self.files_tab,
            SidebarTab::Outline => &self.outline_tab,
            SidebarTab::Search => &self.search_tab,
        }
    }

    fn mode(&self, mode: FileViewMode) -> &FocusHandle {
        match mode {
            FileViewMode::Tree => &self.tree_mode,
            FileViewMode::Flat => &self.flat_mode,
        }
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

/// Wraps a sidebar callback so it updates the owning [`WorkspaceView`].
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

/// Installs the native text-input handler for the focused search field so
/// typing, paste and IME composition reach [`WorkspaceView`]'s
/// `EntityInputHandler` implementation with the field's exact bounds.
struct SidebarInputElement {
    view: Entity<WorkspaceView>,
    focus: FocusHandle,
    child: AnyElement,
}

impl Element for SidebarInputElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.child.request_layout(window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
    }
}

/// Renders the complete sidebar panel (tab bar, active view, resize handle).
pub fn render_sidebar(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
    focus: &SidebarFocusHandles,
) -> impl IntoElement + use<> {
    let content: AnyElement = match state.tab {
        SidebarTab::Files => files_view(theme, state, view, focus),
        SidebarTab::Outline => outline_view(theme, state, view),
        SidebarTab::Search => search_view(theme, state, view, focus),
    };
    div()
        .id("typort-sidebar")
        .relative()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(state.width))
        .h_full()
        .bg(hsla(theme.bg_secondary))
        .border_r(px(theme.border_width))
        .border_color(hsla(theme.border))
        .text_color(hsla(theme.text_primary))
        .text_size(px(theme.typography.font_size_ui))
        .font(ui_font(theme, theme.typography.font_weight_regular))
        .child(tab_bar(theme, state, view, focus))
        .child(content)
        .child(resize_handle(theme, view))
}

fn tab_bar(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
    focus: &SidebarFocusHandles,
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .w_full()
        .border_b(px(theme.border_width))
        .border_color(hsla(theme.border_subtle));
    for tab in SidebarTab::ALL {
        row = row.child(tab_button(
            theme,
            tab,
            state.tab == tab,
            focus.tab(tab),
            view,
        ));
    }
    row.into_any_element()
}

fn tab_button(
    theme: &ThemeTokens,
    tab: SidebarTab,
    active: bool,
    focus: &FocusHandle,
    view: &Entity<WorkspaceView>,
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
    let weight = if active {
        typo.font_weight_medium
    } else {
        typo.font_weight_regular
    };

    div()
        .id(tab.element_id())
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .h(px(spacing.xxl))
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, weight))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(
            view,
            move |this, _: &ClickEvent, window, cx| {
                this.on_sidebar_tab_selected(tab, window, cx);
            },
        ))
        .child(tab.label())
}

fn files_view(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
    focus: &SidebarFocusHandles,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    if state.root.is_none() {
        return open_folder_guidance(theme, view, focus, SIDEBAR_NO_WORKSPACE_HINT);
    }

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(spacing.xs))
        .flex_shrink_0()
        .px(px(spacing.sm))
        .py(px(spacing.xs))
        .border_b(px(theme.border_width))
        .border_color(hsla(theme.border_subtle))
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(typo.font_size_caption))
                .font(ui_font(theme, typo.font_weight_medium))
                .text_color(hsla(theme.text_secondary))
                .child(workspace_name(state.root.as_deref())),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(spacing.xxs))
                .flex_shrink_0()
                .child(new_file_button(theme, view, &focus.new_file))
                .child({
                    let mut modes = div()
                        .flex()
                        .items_center()
                        .gap(px(spacing.xxs))
                        .flex_shrink_0();
                    for mode in FileViewMode::ALL {
                        modes = modes.child(mode_button(
                            theme,
                            mode,
                            state.file_mode == mode,
                            view,
                            focus.mode(mode),
                        ));
                    }
                    modes
                }),
        );

    let rows = state.file_rows();
    let body: AnyElement = if rows.is_empty() {
        empty_text(theme, SIDEBAR_EMPTY_WORKSPACE_HINT)
    } else {
        let mut list = div()
            .id("sidebar-files-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .py(px(spacing.xs));
        for (index, row) in rows.iter().enumerate() {
            list = list.child(file_row(theme, state, view, index, row));
        }
        list.into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .child(header)
        .child(body)
        .into_any_element()
}

fn header_chip(
    theme: &ThemeTokens,
    id: ElementId,
    label: &'static str,
    active: bool,
    view: &Entity<WorkspaceView>,
    focus: &FocusHandle,
    on_click: impl Fn(&mut WorkspaceView, &mut Window, &mut Context<WorkspaceView>) + 'static,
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
    let border = hsla(if active {
        theme.accent
    } else {
        theme.border_subtle
    });

    div()
        .id(id)
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(spacing.xl))
        .px(px(spacing.xs))
        .border(px(theme.border_width))
        .border_color(border)
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_medium))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hsla(theme.text_primary)))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(
            view,
            move |this, _: &ClickEvent, window, cx| {
                on_click(this, window, cx);
            },
        ))
        .child(label)
}

/// Compact Files-header button that creates a fresh untitled document.
fn new_file_button(
    theme: &ThemeTokens,
    view: &Entity<WorkspaceView>,
    focus: &FocusHandle,
) -> Stateful<Div> {
    header_chip(
        theme,
        ElementId::Name("sidebar-new-file".into()),
        SIDEBAR_NEW_FILE_LABEL,
        false,
        view,
        focus,
        |this, window, cx| this.on_sidebar_file_new(window, cx),
    )
}

fn mode_button(
    theme: &ThemeTokens,
    mode: FileViewMode,
    active: bool,
    view: &Entity<WorkspaceView>,
    focus: &FocusHandle,
) -> Stateful<Div> {
    header_chip(
        theme,
        mode.element_id().into(),
        mode.label(),
        active,
        view,
        focus,
        move |this, _window, cx| this.on_sidebar_file_mode_selected(mode, cx),
    )
}

fn file_row(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
    index: usize,
    row: &FileRow,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let active = !row.is_dir && state.active_file.as_deref() == Some(row.path.as_path());
    let indent = spacing.sm + spacing.md * row.depth as f32;
    let (idle_text, weight) = if row.is_dir {
        (hsla(theme.text_secondary), typo.font_weight_regular)
    } else if active {
        (hsla(theme.accent), typo.font_weight_medium)
    } else {
        (hsla(theme.text_primary), typo.font_weight_regular)
    };
    let idle_bg = hsla(if active {
        theme.bg_selected
    } else {
        theme.bg_secondary
    });
    let hover_bg = hsla(if active {
        theme.bg_selected
    } else {
        theme.bg_hover
    });
    let active_bg = hsla(theme.bg_active);
    let hover_text = if active {
        hsla(theme.accent)
    } else {
        hsla(theme.text_primary)
    };
    let path = row.path.clone();
    let is_dir = row.is_dir;
    let chevron = if row.collapsed { "▸" } else { "▾" };

    div()
        .id(("sidebar-file-row", index))
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(spacing.xs))
        .w_full()
        .h(px(spacing.statusbar_height))
        .pl(px(indent))
        .pr(px(spacing.sm))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, weight))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(
            view,
            move |this, _: &ClickEvent, window, cx| {
                if is_dir {
                    this.on_sidebar_dir_toggled(path.clone(), cx);
                } else {
                    this.on_sidebar_file_clicked(path.clone(), window, cx);
                }
            },
        ))
        .when(row.is_dir, |el| el.child(chevron))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(row.name.clone()),
        )
}

fn outline_view(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    if state.outline.is_empty() {
        return empty_text(theme, SIDEBAR_EMPTY_OUTLINE_HINT);
    }

    let mut list = div()
        .id("sidebar-outline-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .py(px(spacing.xs));
    for (index, item) in state.outline.iter().enumerate() {
        let active = state.active_outline == Some(index);
        let indent = spacing.sm + spacing.md * f32::from(item.level.saturating_sub(1));
        let weight = if active || item.level <= 2 {
            typo.font_weight_medium
        } else {
            typo.font_weight_regular
        };
        let idle_bg = hsla(if active {
            theme.bg_selected
        } else {
            theme.bg_secondary
        });
        let hover_bg = hsla(if active {
            theme.bg_selected
        } else {
            theme.bg_hover
        });
        let active_bg = hsla(theme.bg_active);
        let idle_text = hsla(if active {
            theme.accent
        } else {
            theme.text_primary
        });
        let hover_text = if active {
            hsla(theme.accent)
        } else {
            hsla(theme.text_primary)
        };
        let title = if item.title.is_empty() {
            SIDEBAR_EMPTY_HEADING_TITLE.to_owned()
        } else {
            item.title.clone()
        };
        let byte_offset = item.byte_offset;

        list = list.child(
            div()
                .id(("sidebar-outline-row", index))
                .flex()
                .items_center()
                .flex_shrink_0()
                .w_full()
                .h(px(spacing.statusbar_height))
                .pl(px(indent))
                .pr(px(spacing.sm))
                .bg(idle_bg)
                .text_color(idle_text)
                .text_size(px(typo.font_size_ui))
                .font(ui_font(theme, weight))
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg).text_color(hover_text))
                .active(move |style| style.bg(active_bg))
                .on_click(view_handler(
                    view,
                    move |this, _: &ClickEvent, window, cx| {
                        this.on_sidebar_outline_clicked(byte_offset, window, cx);
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                ),
        );
    }
    list.into_any_element()
}

fn search_view(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
    focus: &SidebarFocusHandles,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    let search_focus = focus.search_input.clone();
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let (input_text, input_color) = if state.query.is_empty() {
        (
            SIDEBAR_SEARCH_PLACEHOLDER.to_owned(),
            hsla(theme.text_tertiary),
        )
    } else {
        (state.query.clone(), hsla(theme.text_primary))
    };

    let field = div()
        .id("sidebar-search-field")
        .track_focus(&search_focus)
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
                this.on_sidebar_search_focus(window, cx);
            }),
        )
        .on_key_down(view_handler(
            view,
            |this, event: &KeyDownEvent, window, cx| {
                this.on_sidebar_search_key_down(event, window, cx);
            },
        ))
        .child(input_text);

    let input = SidebarInputElement {
        view: view.clone(),
        focus: search_focus,
        child: field.into_any_element(),
    };

    let bar = div()
        .flex()
        .items_center()
        .gap(px(spacing.xs))
        .flex_shrink_0()
        .p(px(spacing.sm))
        .child(input)
        .child(case_toggle_button(theme, state, view, &focus.case_toggle));

    let body: AnyElement = if state.root.is_none() {
        open_folder_guidance(theme, view, focus, SIDEBAR_SEARCH_NO_WORKSPACE_HINT)
    } else if let Some(error) = &state.search_error {
        div()
            .flex_1()
            .p(px(spacing.md))
            .text_color(hsla(theme.danger))
            .text_size(px(typo.font_size_caption))
            .child(format!("搜索失败：{error}"))
            .into_any_element()
    } else if state.query.is_empty() {
        empty_text(theme, SIDEBAR_SEARCH_EMPTY_HINT)
    } else if state.hits.is_empty() {
        empty_text(theme, SIDEBAR_SEARCH_NO_HITS_HINT)
    } else {
        let root = state.root.as_deref();
        let mut list = div()
            .id("sidebar-search-results")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .pb(px(spacing.xs));
        for (index, hit) in state.hits.iter().enumerate() {
            list = list.child(search_hit_row(
                theme,
                view,
                index,
                workspace_display_path(root, &hit.path),
                hit,
            ));
        }
        list.into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .child(bar)
        .child(body)
        .into_any_element()
}

fn case_toggle_button(
    theme: &ThemeTokens,
    state: &SidebarState,
    view: &Entity<WorkspaceView>,
    focus: &FocusHandle,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let active = state.case_sensitive;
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

    div()
        .id("sidebar-search-case")
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(spacing.xl))
        .px(px(spacing.xs))
        .border(px(theme.border_width))
        .border_color(border)
        .rounded(px(theme.radius_control))
        .bg(idle_bg)
        .text_color(idle_text)
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_medium))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_text))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(view, |this, _: &ClickEvent, _window, cx| {
            this.on_sidebar_case_toggled(cx);
        }))
        .child(SIDEBAR_SEARCH_CASE_LABEL)
}

fn search_hit_row(
    theme: &ThemeTokens,
    view: &Entity<WorkspaceView>,
    index: usize,
    display_path: String,
    hit: &WorkspaceHit,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let hover_bg = hsla(theme.bg_hover);
    let active_bg = hsla(theme.bg_active);
    let path_label = format!("{display_path}:{}", hit.line + 1);
    let preview = hit.preview.clone();
    let path = hit.path.clone();
    let line = hit.line;

    div()
        .id(("sidebar-search-hit", index))
        .flex()
        .flex_col()
        .flex_shrink_0()
        .items_start()
        .gap(px(spacing.xxs))
        .w_full()
        .px(px(spacing.sm))
        .py(px(spacing.xs))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(
            view,
            move |this, _: &ClickEvent, window, cx| {
                this.on_sidebar_search_hit_clicked(path.clone(), line, window, cx);
            },
        ))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(typo.font_size_caption))
                .font(ui_font(theme, typo.font_weight_medium))
                .text_color(hsla(theme.text_secondary))
                .child(path_label),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(typo.font_size_caption))
                .font(ui_font(theme, typo.font_weight_regular))
                .text_color(hsla(theme.text_primary))
                .child(preview),
        )
}

fn empty_text(theme: &ThemeTokens, hint: &'static str) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .min_h(px(0.0))
        .p(px(spacing.md))
        .text_center()
        .text_color(hsla(theme.text_secondary))
        .text_size(px(typo.font_size_caption))
        .font(ui_font(theme, typo.font_weight_regular))
        .child(hint)
        .into_any_element()
}

fn open_folder_guidance(
    theme: &ThemeTokens,
    view: &Entity<WorkspaceView>,
    focus: &SidebarFocusHandles,
    hint: &'static str,
) -> AnyElement {
    let spacing = &theme.spacing;
    let typo = &theme.typography;
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .items_center()
        .justify_center()
        .gap(px(spacing.sm))
        .p(px(spacing.md))
        .child(
            div()
                .text_color(hsla(theme.text_secondary))
                .text_size(px(typo.font_size_caption))
                .font(ui_font(theme, typo.font_weight_regular))
                .child(hint),
        )
        .child(open_folder_button(theme, view, &focus.open_folder))
        .into_any_element()
}

fn open_folder_button(
    theme: &ThemeTokens,
    view: &Entity<WorkspaceView>,
    focus: &FocusHandle,
) -> Stateful<Div> {
    let typo = &theme.typography;
    let spacing = &theme.spacing;
    let focus_ring = hsla(theme.focus_ring);
    let focus_width = theme.focus_ring_width;
    let hover_bg = hsla(theme.accent_hover);
    let active_bg = hsla(theme.accent);

    div()
        .id("sidebar-open-folder")
        .track_focus(focus)
        .focus(move |style| style.border(px(focus_width)).border_color(focus_ring))
        .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
            window.prevent_default();
        })
        .flex()
        .items_center()
        .justify_center()
        .h(px(spacing.statusbar_height))
        .px(px(spacing.md))
        .border(px(theme.border_width))
        .border_color(hsla(theme.accent))
        .rounded(px(theme.radius_control))
        .bg(hsla(theme.accent))
        .text_color(hsla(theme.text_on_accent))
        .text_size(px(typo.font_size_ui))
        .font(ui_font(theme, typo.font_weight_medium))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .active(move |style| style.bg(active_bg))
        .on_click(view_handler(view, |this, _: &ClickEvent, window, cx| {
            this.on_sidebar_open_folder_clicked(window, cx);
        }))
        .child(SIDEBAR_OPEN_FOLDER_LABEL)
}

fn resize_handle(theme: &ThemeTokens, view: &Entity<WorkspaceView>) -> Stateful<Div> {
    let hover_bg = hsla(theme.accent);
    div()
        .id("sidebar-resize-handle")
        .occlude()
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(px(SIDEBAR_RESIZE_HANDLE_WIDTH))
        .cursor(CursorStyle::ResizeLeftRight)
        .hover(move |style| style.bg(hover_bg))
        .on_mouse_down(
            MouseButton::Left,
            view_handler(view, |this, event: &MouseDownEvent, window, cx| {
                this.on_sidebar_resize_start(event, window, cx);
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use typort_core::{LineEnding, write_file_atomic};

    fn temp_workspace(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "typort-app-sidebar-{}-{}-{}",
            name,
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_md(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        write_file_atomic(&path, text, LineEnding::Lf).unwrap();
    }

    fn entry(name: &str, is_dir: bool, children: Vec<FileEntry>) -> FileEntry {
        FileEntry {
            path: PathBuf::from("/ws").join(name),
            name: name.to_owned(),
            is_dir,
            children,
        }
    }

    fn sample_tree() -> Vec<FileEntry> {
        vec![
            entry(
                "notes",
                true,
                vec![
                    entry("a.md", false, Vec::new()),
                    entry("deep", true, vec![entry("c.md", false, Vec::new())]),
                ],
            ),
            entry("readme.md", false, Vec::new()),
        ]
    }

    fn outline_item(level: u8, title: &str, byte_offset: usize) -> OutlineItem {
        OutlineItem {
            level,
            title: title.to_owned(),
            byte_offset,
            line: 0,
        }
    }

    #[test]
    fn defaults_are_visible_files_tab_with_fixed_width() {
        let state = SidebarState::new();
        assert!(state.is_visible());
        assert_eq!(state.tab, SidebarTab::Files);
        assert_eq!(state.width(), SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(state.file_mode, FileViewMode::Tree);
        assert_eq!(state.workspace_root(), None);
        assert!(state.file_rows().is_empty());
        assert!(state.outline.is_empty());
        assert_eq!(state.active_outline, None);
        assert_eq!(state.query(), "");
        assert!(!state.case_sensitive);
        assert!(state.hits().is_empty());
        assert_eq!(state.search_error, None);
        assert_eq!(state.active_file, None);
        assert_eq!(SidebarState::default(), state);
    }

    #[test]
    fn tab_labels_and_ids_match_contract() {
        assert_eq!(SidebarTab::ALL.len(), 3);
        assert_eq!(
            SidebarTab::ALL,
            [SidebarTab::Files, SidebarTab::Outline, SidebarTab::Search]
        );
        assert_eq!(SidebarTab::Files.label(), "文件");
        assert_eq!(SidebarTab::Outline.label(), "大纲");
        assert_eq!(SidebarTab::Search.label(), "搜索");
        assert_eq!(SidebarTab::Files.element_id(), "sidebar-tab-files");
        assert_eq!(FileViewMode::ALL, [FileViewMode::Tree, FileViewMode::Flat]);
        assert_eq!(FileViewMode::Tree.label(), "文件树");
        assert_eq!(FileViewMode::Flat.label(), "文章列表");
    }

    #[test]
    fn visibility_and_search_focus_toggle() {
        let mut state = SidebarState::new();
        assert!(!state.toggle_visible());
        assert!(!state.is_visible());
        assert!(state.toggle_visible());
        assert!(state.is_visible());
        state.toggle_visible();
        state.select_tab(SidebarTab::Outline);
        state.focus_search();
        assert!(state.is_visible());
        assert_eq!(state.tab, SidebarTab::Search);

        state.set_visible(false);
        assert!(!state.is_visible());
        state.set_visible(true);
        assert!(state.is_visible());
    }

    #[test]
    fn single_file_defaults_to_outline_but_workspace_keeps_files() {
        let mut state = SidebarState::new();
        state.show_single_file_outline();
        assert_eq!(state.tab, SidebarTab::Outline);

        let root = temp_workspace("single");
        write_md(&root, "a.md", "# A\n");
        state.open_workspace(root.clone()).unwrap();
        assert_eq!(state.tab, SidebarTab::Files);
        state.select_tab(SidebarTab::Search);
        state.show_single_file_outline();
        assert_eq!(
            state.tab,
            SidebarTab::Search,
            "workspace open: tab untouched"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn width_is_clamped_and_drag_math_clamps_both_ends() {
        assert_eq!(clamp_sidebar_width(240.0), 240.0);
        assert_eq!(clamp_sidebar_width(10.0), SIDEBAR_MIN_WIDTH);
        assert_eq!(clamp_sidebar_width(999.0), SIDEBAR_MAX_WIDTH);
        assert_eq!(clamp_sidebar_width(f32::NAN), SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(resized_sidebar_width(240.0, 30.0), 270.0);
        assert_eq!(resized_sidebar_width(240.0, -30.0), 210.0);
        assert_eq!(resized_sidebar_width(240.0, -200.0), 200.0);
        assert_eq!(resized_sidebar_width(240.0, 400.0), 360.0);
        assert_eq!(resized_sidebar_width(240.0, f32::NAN), 240.0);

        let mut state = SidebarState::new();
        state.set_width(120.0);
        assert_eq!(state.width(), 200.0);
        state.set_width(420.0);
        assert_eq!(state.width(), 360.0);
        state.set_width(260.0);
        assert_eq!(state.width(), 260.0);
    }

    #[test]
    fn file_tree_rows_follow_collapse_state() {
        let tree = sample_tree();
        let mut collapsed = HashSet::new();
        let rows = file_rows(&tree, &collapsed, FileViewMode::Tree);
        let names: Vec<(&str, usize, bool)> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.depth, row.is_dir))
            .collect();
        assert_eq!(
            names,
            vec![
                ("notes", 0, true),
                ("a.md", 1, false),
                ("deep", 1, true),
                ("c.md", 2, false),
                ("readme.md", 0, false),
            ]
        );
        assert!(rows.iter().all(|row| !row.collapsed));

        collapsed.insert(PathBuf::from("/ws/notes"));
        let rows = file_rows(&tree, &collapsed, FileViewMode::Tree);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["notes", "readme.md"]);
        assert!(rows[0].collapsed);

        let mut state = SidebarState::new();
        state.tree = tree.clone();
        assert!(state.toggle_dir(Path::new("/ws/notes")));
        assert_eq!(state.file_rows().len(), 2);
        assert!(!state.toggle_dir(Path::new("/ws/notes")));
        assert_eq!(state.file_rows().len(), 5);
    }

    #[test]
    fn flat_article_list_lists_markdown_files_only() {
        let tree = sample_tree();
        let rows = file_rows(&tree, &HashSet::new(), FileViewMode::Flat);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["a.md", "c.md", "readme.md"]);
        assert!(
            rows.iter()
                .all(|row| !row.is_dir && row.depth == 0 && !row.collapsed)
        );

        let mut state = SidebarState::new();
        state.tree = tree;
        state.set_file_mode(FileViewMode::Flat);
        assert_eq!(state.file_rows().len(), 3);
        state.set_file_mode(FileViewMode::Tree);
        assert_eq!(state.file_rows().len(), 5);
    }

    #[test]
    fn active_file_highlight_tracks_selection() {
        let mut state = SidebarState::new();
        state.tree = sample_tree();
        state.set_active_file(Some(PathBuf::from("/ws/a.md")));
        let rows = state.file_rows();
        let active: Vec<&str> = rows
            .iter()
            .filter(|row| !row.is_dir && state.active_file.as_deref() == Some(row.path.as_path()))
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(active, vec!["a.md"]);
        state.set_active_file(None);
        assert_eq!(state.active_file, None);
    }

    #[test]
    fn outline_highlight_follows_viewport_byte() {
        let outline = vec![
            outline_item(1, "Intro", 0),
            outline_item(2, "Details", 10),
            outline_item(2, "Wrap up", 25),
        ];
        assert_eq!(active_outline_index(&outline, 0), Some(0));
        assert_eq!(active_outline_index(&outline, 9), Some(0));
        assert_eq!(active_outline_index(&outline, 10), Some(1));
        assert_eq!(active_outline_index(&outline, 24), Some(1));
        assert_eq!(active_outline_index(&outline, 25), Some(2));
        assert_eq!(active_outline_index(&outline, 10_000), Some(2));
        assert_eq!(active_outline_index(&[], 0), None);

        let mut state = SidebarState::new();
        state.set_outline(outline.clone());
        assert_eq!(state.active_outline, Some(0));
        state.on_viewport_byte(12);
        assert_eq!(state.active_outline, Some(1));
        state.set_outline(outline);
        assert_eq!(state.active_outline, Some(1), "recompute keeps viewport");
        state.on_viewport_byte(0);
        assert_eq!(state.active_outline, Some(0));
    }

    #[test]
    fn outline_before_first_heading_has_no_active_item() {
        let outline = vec![outline_item(1, "Later", 8)];
        assert_eq!(active_outline_index(&outline, 0), None);
        assert_eq!(active_outline_index(&outline, 8), Some(0));

        let mut state = SidebarState::new();
        state.set_outline(outline);
        assert_eq!(state.active_outline, None);
        state.on_viewport_byte(8);
        assert_eq!(state.active_outline, Some(0));
    }

    #[test]
    fn outline_items_match_core_extraction() {
        let text = "# Title\n\nintro\n\n## Part A\n\ntext\n\n### Deep\n";
        let ast = typort_core::parse_document(text, 0);
        let items = typort_core::extract_outline(text, &ast);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].title, "Title");
        assert_eq!(items[2].level, 3);

        let mut state = SidebarState::new();
        state.set_outline(items.clone());
        state.on_viewport_byte(items[1].byte_offset);
        assert_eq!(state.active_outline, Some(1));
        state.on_viewport_byte(items[2].byte_offset + 1);
        assert_eq!(state.active_outline, Some(2));
    }

    #[test]
    fn workspace_switch_resets_collapse_and_drops_outside_active_file() {
        let first = temp_workspace("first");
        write_md(&first, "a.md", "# A\n");
        write_md(&first, "sub/b.md", "# B\n");
        let second = temp_workspace("second");
        write_md(&second, "c.md", "# C\n");

        let mut state = SidebarState::new();
        state.open_workspace(first.clone()).unwrap();
        assert_eq!(state.workspace_root(), Some(first.as_path()));
        assert_eq!(state.tab, SidebarTab::Files);
        state.set_active_file(Some(first.join("a.md")));
        state.toggle_dir(&first.join("sub"));
        assert_eq!(state.file_rows().len(), 2);

        // Same-root active file survives a re-open, but collapse state resets.
        state.open_workspace(first.clone()).unwrap();
        assert_eq!(state.active_file, Some(first.join("a.md")));
        assert_eq!(state.file_rows().len(), 3);

        state.open_workspace(second.clone()).unwrap();
        assert_eq!(state.workspace_root(), Some(second.as_path()));
        assert_eq!(state.active_file, None, "file outside new root is cleared");
        let names: Vec<String> = state.file_rows().into_iter().map(|row| row.name).collect();
        assert_eq!(names, vec!["c.md".to_owned()]);

        let _ = fs::remove_dir_all(first);
        let _ = fs::remove_dir_all(second);
    }

    #[test]
    fn open_workspace_error_keeps_previous_workspace() {
        let root = temp_workspace("keep");
        write_md(&root, "a.md", "# A\n");
        let mut state = SidebarState::new();
        state.open_workspace(root.clone()).unwrap();
        let missing = root.join("does-not-exist");
        assert!(state.open_workspace(missing).is_err());
        assert_eq!(state.workspace_root(), Some(root.as_path()));
        assert_eq!(state.file_rows().len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn open_workspace_expands_collapsed_sidebar_and_failed_open_keeps_it_collapsed() {
        let first = temp_workspace("collapsed-open");
        write_md(&first, "a.md", "# A\n");
        let second = temp_workspace("collapsed-second");
        write_md(&second, "b.md", "# B\n");

        let mut state = SidebarState::new();
        assert!(!state.toggle_visible());
        assert!(!state.is_visible());

        // A failed scan leaves both the old workspace and collapsed state alone.
        assert!(state.open_workspace(first.join("missing")).is_err());
        assert!(!state.is_visible());
        assert_eq!(state.workspace_root(), None);

        // Opening a workspace while collapsed expands the sidebar on Files.
        state.open_workspace(first.clone()).unwrap();
        assert!(state.is_visible());
        assert_eq!(state.tab, SidebarTab::Files);
        assert_eq!(state.workspace_root(), Some(first.as_path()));
        assert_eq!(state.file_rows().len(), 1);

        // Re-collapse, then switch workspace: expands again onto Files.
        assert!(!state.toggle_visible());
        state.open_workspace(second.clone()).unwrap();
        assert!(state.is_visible());
        assert_eq!(state.tab, SidebarTab::Files);
        assert_eq!(state.workspace_root(), Some(second.as_path()));

        let _ = fs::remove_dir_all(first);
        let _ = fs::remove_dir_all(second);
    }

    #[test]
    fn is_within_workspace_and_display_paths() {
        let root = Path::new("/ws");
        assert!(is_within_workspace(Path::new("/ws/a.md"), root));
        assert!(is_within_workspace(Path::new("/ws/sub/a.md"), root));
        assert!(!is_within_workspace(Path::new("/other/a.md"), root));
        assert!(!is_within_workspace(Path::new("/ws-other/a.md"), root));

        assert_eq!(workspace_name(Some(Path::new("/ws/notes"))), "notes");
        assert_eq!(workspace_name(None), "文件");
        assert_eq!(
            workspace_display_path(Some(root), Path::new("/ws/sub/a.md")),
            "sub/a.md"
        );
        assert_eq!(
            workspace_display_path(Some(root), Path::new("/elsewhere/b.md")),
            "b.md"
        );
        assert_eq!(
            workspace_display_path(None, Path::new("/ws/sub/a.md")),
            "a.md"
        );
    }

    #[test]
    fn workspace_search_finds_hits_and_respects_case_toggle() {
        let root = temp_workspace("search");
        write_md(&root, "a.md", "# Alpha\n\nTyport search works\n");
        write_md(&root, "sub/b.md", "second typort line\n");

        let mut state = SidebarState::new();
        state.open_workspace(root.clone()).unwrap();
        state.set_query("typort");
        assert_eq!(state.search_error, None);
        assert_eq!(state.hits().len(), 2, "case-insensitive across files");
        let a_hit = state
            .hits()
            .iter()
            .find(|hit| hit.path.ends_with("a.md"))
            .expect("hit in a.md");
        assert!(
            a_hit.preview.contains("Typort"),
            "preview preserves original casing: {}",
            a_hit.preview
        );
        assert!(
            state.hits().iter().any(|hit| hit.path.ends_with("b.md")),
            "hit in sub/b.md"
        );

        assert!(state.toggle_case_sensitive());
        assert_eq!(state.hits().len(), 1, "case-sensitive keeps lowercase only");
        assert_eq!(state.hits()[0].path.file_name().unwrap(), "b.md");
        assert!(!state.toggle_case_sensitive());
        assert_eq!(state.hits().len(), 2);

        state.set_query("");
        assert!(state.hits().is_empty());
        assert_eq!(state.search_error, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn search_without_workspace_returns_no_hits() {
        let mut state = SidebarState::new();
        state.set_query("anything");
        assert!(state.hits().is_empty());
        assert_eq!(state.workspace_root(), None);
        assert_eq!(state.search_error, None);
    }

    #[test]
    fn workspace_switch_refreshes_active_search() {
        let first = temp_workspace("search-a");
        write_md(&first, "a.md", "needle one\n");
        let second = temp_workspace("search-b");
        write_md(&second, "b.md", "needle one\nneedle two\n");

        let mut state = SidebarState::new();
        state.open_workspace(first.clone()).unwrap();
        state.set_query("needle");
        assert_eq!(state.hits().len(), 1);
        state.open_workspace(second.clone()).unwrap();
        assert_eq!(state.hits().len(), 2);
        assert!(state.hits().iter().all(|hit| hit.path.ends_with("b.md")));
        let _ = fs::remove_dir_all(first);
        let _ = fs::remove_dir_all(second);
    }

    #[test]
    fn query_utf16_edit_handles_append_replace_and_cjk() {
        // Append at the end when no range/marked text is supplied.
        let (next, start) = apply_query_utf16_edit("", None, None, "搜索");
        assert_eq!(next, "搜索");
        assert_eq!(start, 0);
        let (next, start) = apply_query_utf16_edit(&next, None, None, "x");
        assert_eq!(next, "搜索x");
        assert_eq!(start, 6);

        // Explicit UTF-16 range replaces exactly that slice (CJK-safe).
        let (next, start) = apply_query_utf16_edit("搜索x", Some(0..2), None, "查");
        assert_eq!(next, "查x");
        assert_eq!(start, 0);

        // Marked byte range wins over append (IME pre-edit update).
        let (next, start) = apply_query_utf16_edit("搜ni", None, Some(3..5), "ni'hao");
        assert_eq!(next, "搜ni'hao");
        assert_eq!(start, 3);

        // Cancel an IME composition by replacing the marked range with "".
        let (next, _) = apply_query_utf16_edit("搜ni'hao", None, Some(3..9), "");
        assert_eq!(next, "搜");

        assert_eq!(byte_to_utf16_in_str("a中😀b", 1), 1);
        assert_eq!(byte_to_utf16_in_str("a中😀b", 4), 2);
        assert_eq!(byte_to_utf16_in_str("a中😀b", 8), 4);
        assert_eq!(byte_to_utf16_in_str("a中😀b", 99), 5);
        assert_eq!(utf16_to_byte_in_str("a中😀b", 0), 0);
        assert_eq!(utf16_to_byte_in_str("a中😀b", 2), 4);
        assert_eq!(utf16_to_byte_in_str("a中😀b", 4), 8);
        assert_eq!(utf16_to_byte_in_str("a中😀b", 99), 9);

        let (text, adjusted) = query_text_for_utf16_range("a中😀b", 1..4);
        assert_eq!(text, "中😀");
        assert_eq!(adjusted, 1..4);
    }

    #[test]
    fn markdown_files_lists_workspace_tree_in_display_order() {
        let root = temp_workspace("palette-files");
        write_md(&root, "b.md", "# B");
        write_md(&root, "notes/a.md", "# A");
        write_md(&root, "notes/deep/c.md", "# C");
        fs::write(root.join("ignore.txt"), "x").unwrap();

        let mut state = SidebarState::new();
        assert!(state.markdown_files().is_empty());
        state.open_workspace(root.clone()).unwrap();
        assert_eq!(
            state.markdown_files(),
            vec![
                root.join("notes/deep/c.md"),
                root.join("notes/a.md"),
                root.join("b.md"),
            ]
        );
    }
}
