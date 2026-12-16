//! Single source of truth for Typort's Chinese menu contract.
//!
//! The macOS native menu bar (`cx.set_menus(menu_spec::to_gpui_menus())`) and
//! the Windows/Linux in-titlebar dropdown menus (`menu_bar.rs`) are both
//! generated from the static specification below, so labels, ordering,
//! separators, shortcut hints and the dynamic "最近文件" slot cannot drift
//! between platforms.

use std::path::PathBuf;

use gpui::{Action, Menu};

/// Number of top-level menus (`文件 / 编辑 / 段落 / 格式 / 视图 / 帮助`).
pub const MENU_COUNT: usize = 6;

/// Stable identity + navigation order of the top-level menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TopMenu {
    /// 文件
    File,
    /// 编辑
    Edit,
    /// 段落
    Paragraph,
    /// 格式
    Format,
    /// 视图
    View,
    /// 帮助
    Help,
}

impl TopMenu {
    /// Every top-level menu in navigation order.
    pub const ALL: [TopMenu; MENU_COUNT] = [
        TopMenu::File,
        TopMenu::Edit,
        TopMenu::Paragraph,
        TopMenu::Format,
        TopMenu::View,
        TopMenu::Help,
    ];

    /// Chinese title shown in the titlebar menu bar and native macOS menu.
    pub const fn title(self) -> &'static str {
        match self {
            TopMenu::File => "文件",
            TopMenu::Edit => "编辑",
            TopMenu::Paragraph => "段落",
            TopMenu::Format => "格式",
            TopMenu::View => "视图",
            TopMenu::Help => "帮助",
        }
    }

    /// Position inside [`TopMenu::ALL`] / [`menus`].
    pub const fn index(self) -> usize {
        match self {
            TopMenu::File => 0,
            TopMenu::Edit => 1,
            TopMenu::Paragraph => 2,
            TopMenu::Format => 3,
            TopMenu::View => 4,
            TopMenu::Help => 5,
        }
    }
}

/// App-level action dispatched by a dynamic "最近文件" entry.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = typort_app, no_json)]
pub struct OpenRecentFile {
    /// Absolute path of the chosen recent document.
    pub path: PathBuf,
}

/// Platform-independent menu command (anything that maps to one GPUI action).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuCommand {
    /// Statically defined shell/editor action.
    Action(MenuAction),
    /// Dynamic entry from the "最近文件" submenu.
    OpenRecent(PathBuf),
}

impl MenuCommand {
    /// Converts the command into its GPUI action for dispatching.
    pub fn to_gpui_action(&self) -> Box<dyn Action> {
        match self {
            MenuCommand::Action(action) => action.to_gpui_action(),
            MenuCommand::OpenRecent(path) => Box::new(OpenRecentFile { path: path.clone() }),
        }
    }

    /// Whether the command is handled by `typort_editor::EditorView` rather
    /// than by a `WorkspaceView` handler on the shell root.
    ///
    /// GPUI dispatches an action to the focused node and its ancestors only,
    /// so a self-drawn dropdown must move focus back to the editor before
    /// dispatching these — otherwise clicking a menu after focusing the
    /// sidebar, find bar or status bar would silently drop the command.
    pub const fn requires_editor_focus(&self) -> bool {
        match self {
            MenuCommand::Action(action) => action.is_editor_action(),
            MenuCommand::OpenRecent(_) => false,
        }
    }
}

/// One dynamic recent-file entry (supplied at render time, not persisted here).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFile {
    /// Display label.
    pub label: String,
    /// File path opened when the entry is chosen.
    pub path: PathBuf,
}

/// Every shell/editor action reachable from the menu contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuAction {
    /// 文件 → 新建
    FileNew,
    /// 文件 → 打开…
    FileOpen,
    /// 文件 → 打开文件夹…
    OpenFolder,
    /// 文件 → 保存
    FileSave,
    /// 文件 → 另存为…
    FileSaveAs,
    /// 文件 → 退出
    Quit,

    /// 编辑 → 撤销
    Undo,
    /// 编辑 → 重做
    Redo,
    /// 编辑 → 剪切
    Cut,
    /// 编辑 → 复制
    Copy,
    /// 编辑 → 粘贴
    Paste,
    /// 编辑 → 全选
    SelectAll,
    /// 编辑 → 查找…
    OpenFind,
    /// 编辑 → 替换…
    OpenReplace,
    /// 编辑 → 命令面板
    CommandPalette,

    /// 段落 → 正文
    SetParagraph,
    /// 段落 → 标题 N (1..=6)
    SetHeading(u8),
    /// 段落 → 有序列表
    InsertOrderedList,
    /// 段落 → 无序列表
    InsertBulletList,
    /// 段落 → 任务列表
    InsertTaskList,
    /// 段落 → 引用
    InsertQuote,
    /// 段落 → 代码块
    InsertCodeBlock,
    /// 段落 → 分割线
    InsertHr,

    /// 格式 → 加粗
    ToggleBold,
    /// 格式 → 斜体
    ToggleItalic,
    /// 格式 → 删除线
    ToggleStrikethrough,
    /// 格式 → 行内代码
    ToggleInlineCode,
    /// 格式 → 超链接
    InsertLink,
    /// 格式 → 清除格式
    ClearFormat,

    /// 视图 → 切换侧边栏
    ToggleSidebar,
    /// 视图 → 大纲
    ShowOutline,
    /// 视图 → 工作区搜索
    WorkspaceSearch,
    /// 视图 → 源码模式
    ToggleSourceMode,
    /// 视图 → 专注模式
    ToggleFocusMode,
    /// 视图 → 打字机模式
    ToggleTypewriterMode,
    /// 视图 → 禅模式
    ToggleZenMode,
    /// 视图 → 切换亮/暗主题
    ToggleTheme,

    /// 帮助 → Markdown 语法指南
    OpenMarkdownGuide,
    /// 帮助 → 快捷键速查
    OpenShortcutsGuide,
    /// 帮助 → 检查更新…
    CheckForUpdates,
    /// 帮助 → 打开日志目录
    OpenLogDir,
    /// 帮助 → 关于 Typort
    ShowAbout,
}

impl MenuAction {
    /// Chinese menu label. Heading items render their level (`标题 1` … `标题 6`).
    pub fn label(self) -> String {
        let label = match self {
            MenuAction::FileNew => "新建",
            MenuAction::FileOpen => "打开…",
            MenuAction::OpenFolder => "打开文件夹…",
            MenuAction::FileSave => "保存",
            MenuAction::FileSaveAs => "另存为…",
            MenuAction::Quit => "退出",
            MenuAction::Undo => "撤销",
            MenuAction::Redo => "重做",
            MenuAction::Cut => "剪切",
            MenuAction::Copy => "复制",
            MenuAction::Paste => "粘贴",
            MenuAction::SelectAll => "全选",
            MenuAction::OpenFind => "查找…",
            MenuAction::OpenReplace => "替换…",
            MenuAction::CommandPalette => "命令面板",
            MenuAction::SetParagraph => "正文",
            MenuAction::SetHeading(level) => return format!("标题 {level}"),
            MenuAction::InsertOrderedList => "有序列表",
            MenuAction::InsertBulletList => "无序列表",
            MenuAction::InsertTaskList => "任务列表",
            MenuAction::InsertQuote => "引用",
            MenuAction::InsertCodeBlock => "代码块",
            MenuAction::InsertHr => "分割线",
            MenuAction::ToggleBold => "加粗",
            MenuAction::ToggleItalic => "斜体",
            MenuAction::ToggleStrikethrough => "删除线",
            MenuAction::ToggleInlineCode => "行内代码",
            MenuAction::InsertLink => "超链接",
            MenuAction::ClearFormat => "清除格式",
            MenuAction::ToggleSidebar => "切换侧边栏",
            MenuAction::ShowOutline => "大纲",
            MenuAction::WorkspaceSearch => "工作区搜索",
            MenuAction::ToggleSourceMode => "源码模式",
            MenuAction::ToggleFocusMode => "专注模式",
            MenuAction::ToggleTypewriterMode => "打字机模式",
            MenuAction::ToggleZenMode => "禅模式",
            MenuAction::ToggleTheme => "切换亮/暗主题",
            MenuAction::OpenMarkdownGuide => "Markdown 语法指南",
            MenuAction::OpenShortcutsGuide => "快捷键速查",
            MenuAction::CheckForUpdates => "检查更新…",
            MenuAction::OpenLogDir => "打开日志目录",
            MenuAction::ShowAbout => "关于 Typort",
        };
        label.to_owned()
    }

    /// Built-in heading levels accepted by [`MenuAction::SetHeading`].
    pub const fn is_valid_heading(level: u8) -> bool {
        level >= 1 && level <= 6
    }

    /// Whether this action is handled by `typort_editor::EditorView` (undone /
    /// formatting / paragraph / writing-mode commands) instead of the
    /// workspace shell. Mirrors where each GPUI `on_action` listener lives.
    pub const fn is_editor_action(self) -> bool {
        matches!(
            self,
            MenuAction::Undo
                | MenuAction::Redo
                | MenuAction::Cut
                | MenuAction::Copy
                | MenuAction::Paste
                | MenuAction::SelectAll
                | MenuAction::SetParagraph
                | MenuAction::SetHeading(_)
                | MenuAction::InsertOrderedList
                | MenuAction::InsertBulletList
                | MenuAction::InsertTaskList
                | MenuAction::InsertQuote
                | MenuAction::InsertCodeBlock
                | MenuAction::InsertHr
                | MenuAction::ToggleBold
                | MenuAction::ToggleItalic
                | MenuAction::ToggleStrikethrough
                | MenuAction::ToggleInlineCode
                | MenuAction::InsertLink
                | MenuAction::ClearFormat
                | MenuAction::ToggleSourceMode
                | MenuAction::ToggleFocusMode
                | MenuAction::ToggleTypewriterMode
        )
    }

    /// Maps the contract action to the GPUI action dispatched when the menu
    /// item is chosen (the same action type the macOS native menu invokes).
    pub fn to_gpui_action(self) -> Box<dyn Action> {
        match self {
            MenuAction::FileNew => Box::new(crate::FileNew),
            MenuAction::FileOpen => Box::new(crate::FileOpen),
            MenuAction::OpenFolder => Box::new(crate::OpenFolder),
            MenuAction::FileSave => Box::new(crate::FileSave),
            MenuAction::FileSaveAs => Box::new(crate::FileSaveAs),
            MenuAction::Quit => Box::new(crate::Quit),
            MenuAction::Undo => Box::new(typort_editor::Undo),
            MenuAction::Redo => Box::new(typort_editor::Redo),
            MenuAction::Cut => Box::new(typort_editor::Cut),
            MenuAction::Copy => Box::new(typort_editor::Copy),
            MenuAction::Paste => Box::new(typort_editor::Paste),
            MenuAction::SelectAll => Box::new(typort_editor::SelectAll),
            MenuAction::OpenFind => Box::new(crate::OpenFind),
            MenuAction::OpenReplace => Box::new(crate::OpenReplace),
            MenuAction::CommandPalette => Box::new(crate::CommandPalette),
            MenuAction::SetParagraph => Box::new(typort_editor::SetParagraph),
            MenuAction::SetHeading(level) => Box::new(typort_editor::SetHeading { level }),
            MenuAction::InsertOrderedList => Box::new(typort_editor::InsertOrderedList),
            MenuAction::InsertBulletList => Box::new(typort_editor::InsertBulletList),
            MenuAction::InsertTaskList => Box::new(typort_editor::InsertTaskList),
            MenuAction::InsertQuote => Box::new(typort_editor::InsertQuote),
            MenuAction::InsertCodeBlock => Box::new(typort_editor::InsertCodeBlock),
            MenuAction::InsertHr => Box::new(typort_editor::InsertHr),
            MenuAction::ToggleBold => Box::new(typort_editor::ToggleBold),
            MenuAction::ToggleItalic => Box::new(typort_editor::ToggleItalic),
            MenuAction::ToggleStrikethrough => Box::new(typort_editor::ToggleStrikethrough),
            MenuAction::ToggleInlineCode => Box::new(typort_editor::ToggleInlineCode),
            MenuAction::InsertLink => Box::new(typort_editor::InsertLink),
            MenuAction::ClearFormat => Box::new(typort_editor::ClearFormat),
            MenuAction::ToggleSidebar => Box::new(crate::ToggleSidebar),
            MenuAction::ShowOutline => Box::new(crate::ShowOutline),
            MenuAction::WorkspaceSearch => Box::new(crate::WorkspaceSearch),
            MenuAction::ToggleSourceMode => Box::new(typort_editor::ToggleSourceMode),
            MenuAction::ToggleFocusMode => Box::new(typort_editor::ToggleFocusMode),
            MenuAction::ToggleTypewriterMode => Box::new(typort_editor::ToggleTypewriterMode),
            MenuAction::ToggleZenMode => Box::new(crate::ToggleZenMode),
            MenuAction::ToggleTheme => Box::new(crate::ToggleTheme),
            MenuAction::OpenMarkdownGuide => Box::new(crate::OpenMarkdownGuide),
            MenuAction::OpenShortcutsGuide => Box::new(crate::OpenShortcutsGuide),
            MenuAction::CheckForUpdates => Box::new(crate::CheckForUpdates),
            MenuAction::OpenLogDir => Box::new(crate::OpenLogDir),
            MenuAction::ShowAbout => Box::new(crate::ShowAbout),
        }
    }
}

/// Shortcut hint notation rendered in the dropdown menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutPlatform {
    /// macOS: `⌘N`, `⇧`, `↩`.
    MacOs,
    /// Windows / Linux: `Ctrl+N`, `Shift+`, `Enter`.
    WindowsLinux,
}

impl ShortcutPlatform {
    /// Platform of the binary being compiled.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::WindowsLinux
        }
    }
}

/// Right-aligned shortcut hint for `action`, or `None` when the action has no
/// key binding. Mirrors the bindings installed by `main.rs` and
/// `typort_editor::key_bindings`.
pub fn shortcut_label(action: MenuAction, platform: ShortcutPlatform) -> Option<String> {
    let mac = platform == ShortcutPlatform::MacOs;
    let modifier = if mac { "⌘" } else { "Ctrl+" };
    let shift = if mac { "⇧" } else { "Shift+" };
    let hint = match action {
        MenuAction::FileNew => format!("{modifier}N"),
        MenuAction::FileOpen => format!("{modifier}O"),
        MenuAction::OpenFolder => format!("{modifier}{shift}O"),
        MenuAction::FileSave => format!("{modifier}S"),
        MenuAction::FileSaveAs => format!("{modifier}{shift}S"),
        MenuAction::Quit if mac => format!("{modifier}Q"),
        MenuAction::Undo => format!("{modifier}Z"),
        MenuAction::Redo => format!("{modifier}{shift}Z"),
        MenuAction::Cut => format!("{modifier}X"),
        MenuAction::Copy => format!("{modifier}C"),
        MenuAction::Paste => format!("{modifier}V"),
        MenuAction::SelectAll => format!("{modifier}A"),
        MenuAction::OpenFind => format!("{modifier}F"),
        MenuAction::OpenReplace => format!("{modifier}H"),
        MenuAction::CommandPalette => format!("{modifier}{shift}P"),
        MenuAction::SetParagraph => format!("{modifier}0"),
        MenuAction::SetHeading(level) if MenuAction::is_valid_heading(level) => {
            format!("{modifier}{level}")
        }
        MenuAction::InsertCodeBlock => format!("{modifier}{shift}K"),
        MenuAction::ToggleBold => format!("{modifier}B"),
        MenuAction::ToggleItalic => format!("{modifier}I"),
        MenuAction::ToggleStrikethrough => format!("{modifier}{shift}X"),
        MenuAction::ToggleInlineCode => format!("{modifier}E"),
        MenuAction::InsertLink => format!("{modifier}K"),
        MenuAction::ToggleSidebar => format!("{modifier}{shift}L"),
        MenuAction::WorkspaceSearch => format!("{modifier}{shift}F"),
        MenuAction::ToggleSourceMode => format!("{modifier}/"),
        MenuAction::ToggleFocusMode => "F8".to_owned(),
        MenuAction::ToggleTypewriterMode => "F9".to_owned(),
        MenuAction::ToggleZenMode => {
            if mac {
                format!("{modifier}{shift}↩")
            } else {
                format!("{modifier}{shift}Enter")
            }
        }
        _ => return None,
    };
    Some(hint)
}

/// Static entry kinds inside one top-level menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuEntry {
    /// Fixed leaf item.
    Item(MenuAction),
    /// Horizontal separator.
    Separator,
    /// Dynamic "最近文件" submenu slot (filled by the recent-files store).
    RecentFiles,
}

/// Static definition of one top-level menu.
#[derive(Debug, Clone, Copy)]
pub struct MenuSpec {
    /// Stable top-level identity/title.
    pub top: TopMenu,
    /// Ordered entries.
    pub entries: &'static [MenuEntry],
}

const FILE_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::FileNew),
    MenuEntry::Item(MenuAction::FileOpen),
    MenuEntry::Item(MenuAction::OpenFolder),
    MenuEntry::Separator,
    MenuEntry::RecentFiles,
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::FileSave),
    MenuEntry::Item(MenuAction::FileSaveAs),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::Quit),
];

const EDIT_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::Undo),
    MenuEntry::Item(MenuAction::Redo),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::Cut),
    MenuEntry::Item(MenuAction::Copy),
    MenuEntry::Item(MenuAction::Paste),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::SelectAll),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::OpenFind),
    MenuEntry::Item(MenuAction::OpenReplace),
    MenuEntry::Item(MenuAction::CommandPalette),
];

const PARAGRAPH_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::SetParagraph),
    MenuEntry::Item(MenuAction::SetHeading(1)),
    MenuEntry::Item(MenuAction::SetHeading(2)),
    MenuEntry::Item(MenuAction::SetHeading(3)),
    MenuEntry::Item(MenuAction::SetHeading(4)),
    MenuEntry::Item(MenuAction::SetHeading(5)),
    MenuEntry::Item(MenuAction::SetHeading(6)),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::InsertOrderedList),
    MenuEntry::Item(MenuAction::InsertBulletList),
    MenuEntry::Item(MenuAction::InsertTaskList),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::InsertQuote),
    MenuEntry::Item(MenuAction::InsertCodeBlock),
    MenuEntry::Item(MenuAction::InsertHr),
];

const FORMAT_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::ToggleBold),
    MenuEntry::Item(MenuAction::ToggleItalic),
    MenuEntry::Item(MenuAction::ToggleStrikethrough),
    MenuEntry::Item(MenuAction::ToggleInlineCode),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::InsertLink),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::ClearFormat),
];

const VIEW_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::ToggleSidebar),
    MenuEntry::Item(MenuAction::ShowOutline),
    MenuEntry::Item(MenuAction::WorkspaceSearch),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::ToggleSourceMode),
    MenuEntry::Item(MenuAction::ToggleFocusMode),
    MenuEntry::Item(MenuAction::ToggleTypewriterMode),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::ToggleZenMode),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::ToggleTheme),
];

const HELP_ENTRIES: &[MenuEntry] = &[
    MenuEntry::Item(MenuAction::OpenMarkdownGuide),
    MenuEntry::Item(MenuAction::OpenShortcutsGuide),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::CheckForUpdates),
    MenuEntry::Item(MenuAction::OpenLogDir),
    MenuEntry::Separator,
    MenuEntry::Item(MenuAction::ShowAbout),
];

static MENUS: [MenuSpec; MENU_COUNT] = [
    MenuSpec {
        top: TopMenu::File,
        entries: FILE_ENTRIES,
    },
    MenuSpec {
        top: TopMenu::Edit,
        entries: EDIT_ENTRIES,
    },
    MenuSpec {
        top: TopMenu::Paragraph,
        entries: PARAGRAPH_ENTRIES,
    },
    MenuSpec {
        top: TopMenu::Format,
        entries: FORMAT_ENTRIES,
    },
    MenuSpec {
        top: TopMenu::View,
        entries: VIEW_ENTRIES,
    },
    MenuSpec {
        top: TopMenu::Help,
        entries: HELP_ENTRIES,
    },
];

/// All top-level menus in order.
pub fn menus() -> &'static [MenuSpec] {
    &MENUS
}

/// Definition of one top-level menu.
pub fn menu_for(top: TopMenu) -> &'static MenuSpec {
    &MENUS[top.index()]
}

/// Label of the dynamic recent-files submenu.
pub const RECENT_FILES_LABEL: &str = "最近文件";

/// Placeholder row shown while there are no recent files.
pub const RECENT_FILES_EMPTY_LABEL: &str = "（暂无最近文件）";

/// One resolved dropdown row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRowItem {
    /// Localized label.
    pub label: String,
    /// Command to dispatch; `None` marks a disabled placeholder row.
    pub command: Option<MenuCommand>,
    /// Right-aligned shortcut hint, when the action has a binding.
    pub shortcut: Option<String>,
    /// Whether the row can be activated.
    pub enabled: bool,
}

/// Resolved row consumed by the dropdown renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuRow {
    /// Leaf command row.
    Item(MenuRowItem),
    /// Horizontal separator.
    Separator,
    /// Submenu (currently only "最近文件").
    Submenu {
        /// Localized submenu label.
        label: String,
        /// Dynamic child rows.
        rows: Vec<MenuRow>,
    },
}

/// Resolves the recent-files submenu rows for the current list.
pub fn recent_rows(recent: &[RecentFile]) -> Vec<MenuRow> {
    if recent.is_empty() {
        return vec![MenuRow::Item(MenuRowItem {
            label: RECENT_FILES_EMPTY_LABEL.to_owned(),
            command: None,
            shortcut: None,
            enabled: false,
        })];
    }
    recent
        .iter()
        .map(|file| {
            MenuRow::Item(MenuRowItem {
                label: file.label.clone(),
                command: Some(MenuCommand::OpenRecent(file.path.clone())),
                shortcut: None,
                enabled: true,
            })
        })
        .collect()
}

/// Resolves one top-level menu into renderable rows for `platform`.
pub fn rows_for(top: TopMenu, recent: &[RecentFile], platform: ShortcutPlatform) -> Vec<MenuRow> {
    menu_for(top)
        .entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item(action) => MenuRow::Item(MenuRowItem {
                label: action.label(),
                command: Some(MenuCommand::Action(*action)),
                shortcut: shortcut_label(*action, platform),
                enabled: true,
            }),
            MenuEntry::Separator => MenuRow::Separator,
            MenuEntry::RecentFiles => MenuRow::Submenu {
                label: RECENT_FILES_LABEL.to_owned(),
                rows: recent_rows(recent),
            },
        })
        .collect()
}

/// Native GPUI system menus (macOS) generated from the single spec source.
pub fn to_gpui_menus() -> Vec<Menu> {
    crate::menu_native::to_gpui_menus(&[])
}

#[cfg(test)]
#[path = "menu_spec_tests.rs"]
mod tests;
