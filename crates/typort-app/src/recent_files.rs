//! Persistent "文件 → 最近文件" store (`recent_files.toml`).
//!
//! Keeps at most [`MAX_RECENT_FILES`] absolute paths, most recently opened
//! first, deduplicated and persisted in the platform user configuration
//! directory. Reading a missing, unreadable or malformed file degrades safely
//! to an empty list — the editor must still boot normally.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use typort_core::{LineEnding, write_file_atomic};

use crate::menu_spec::RecentFile;

/// Maximum number of entries kept in the recent-files list.
pub const MAX_RECENT_FILES: usize = 10;
/// File name inside the platform user configuration directory.
pub const RECENT_FILES_FILE_NAME: &str = "recent_files.toml";

/// Platform whose configuration directory holds `recent_files.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigPlatform {
    /// `%APPDATA%\Typort\recent_files.toml`.
    Windows,
    /// `~/Library/Application Support/Typort/recent_files.toml`.
    MacOs,
    /// `$XDG_CONFIG_HOME/typort/recent_files.toml` or
    /// `~/.config/typort/recent_files.toml`.
    Linux,
}

impl ConfigPlatform {
    /// Platform this binary was compiled for.
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

fn non_empty(value: Option<&OsStr>) -> Option<&OsStr> {
    value.filter(|value| !value.is_empty())
}

/// Resolves the `recent_files.toml` path from an explicit environment snapshot.
///
/// Missing or empty environment variables fall back to
/// `temp_dir/typort-config/recent_files.toml`.
pub fn resolve_recent_files_path(
    platform: ConfigPlatform,
    appdata: Option<&OsStr>,
    home: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    temp_dir: &Path,
) -> PathBuf {
    let directory = match platform {
        ConfigPlatform::Windows => non_empty(appdata).map(|dir| Path::new(dir).join("Typort")),
        ConfigPlatform::MacOs => non_empty(home).map(|dir| {
            Path::new(dir)
                .join("Library")
                .join("Application Support")
                .join("Typort")
        }),
        ConfigPlatform::Linux => non_empty(xdg_config_home)
            .map(|dir| Path::new(dir).join("typort"))
            .or_else(|| non_empty(home).map(|dir| Path::new(dir).join(".config").join("typort"))),
    };
    directory
        .unwrap_or_else(|| temp_dir.join("typort-config"))
        .join(RECENT_FILES_FILE_NAME)
}

/// Default `recent_files.toml` path for the running platform/environment.
pub fn default_path() -> PathBuf {
    let appdata = std::env::var_os("APPDATA");
    let home = std::env::var_os("HOME");
    let xdg_config_home = std::env::var_os("XDG_CONFIG_HOME");
    resolve_recent_files_path(
        ConfigPlatform::current(),
        appdata.as_deref(),
        home.as_deref(),
        xdg_config_home.as_deref(),
        &std::env::temp_dir(),
    )
}

/// Escapes `value` for a TOML basic string.
fn escape_toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => {
                let _ = write!(out, "\\u{:04X}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out
}

/// Serializes the recent-files list as a small TOML document.
pub fn render_recent_toml(entries: &[PathBuf]) -> String {
    let mut out = String::from("# Typort 最近文件列表（最多 10 条，最近打开的在最前）\n");
    if entries.is_empty() {
        out.push_str("files = []\n");
        return out;
    }
    out.push_str("files = [\n");
    for entry in entries {
        let text = entry.to_string_lossy();
        let _ = writeln!(out, "  \"{}\",", escape_toml_string(&text));
    }
    out.push_str("]\n");
    out
}

/// Parses the quoted path strings from `text`, deduplicating and truncating to
/// [`MAX_RECENT_FILES`]. Malformed/unterminated content yields whatever valid
/// leading entries could be read (empty when nothing parses).
pub fn parse_recent_toml(text: &str) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut value = String::new();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    closed = true;
                    break;
                }
                '\\' => match chars.next() {
                    Some('\\') => value.push('\\'),
                    Some('"') => value.push('"'),
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('u') => {
                        let mut hex = String::new();
                        for _ in 0..4 {
                            if let Some(h) = chars.next() {
                                hex.push(h);
                            }
                        }
                        if let Ok(code) = u32::from_str_radix(&hex, 16)
                            && let Some(decoded) = char::from_u32(code)
                        {
                            value.push(decoded);
                        }
                    }
                    Some(other) => {
                        value.push('\\');
                        value.push(other);
                    }
                    None => break,
                },
                c => value.push(c),
            }
        }
        if !closed {
            break;
        }
        if value.is_empty() {
            continue;
        }
        let path = PathBuf::from(value);
        if !entries.contains(&path) {
            entries.push(path);
        }
        if entries.len() >= MAX_RECENT_FILES {
            break;
        }
    }
    entries
}

/// Display label for one recent entry: its file name, or the full path when
/// no file name is available.
pub fn recent_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

/// Recent-files store backed by one TOML file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFiles {
    path: PathBuf,
    entries: Vec<PathBuf>,
}

impl RecentFiles {
    /// Empty store bound to `path`.
    #[cfg(test)]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            entries: Vec::new(),
        }
    }

    /// Loads the store from `path`; any read/parse failure degrades to empty.
    pub fn load_from(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = std::fs::read_to_string(&path)
            .map(|text| parse_recent_toml(&text))
            .unwrap_or_default();
        Self { path, entries }
    }

    /// Loads the store from the platform configuration directory.
    pub fn load_default() -> Self {
        Self::load_from(default_path())
    }

    /// Current entries, most recent first.
    #[cfg(test)]
    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Whether no recent files are recorded.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Records `path` at the front (deduplicated, capped at
    /// [`MAX_RECENT_FILES`]) and persists the list. Returns whether `path` was
    /// a valid, non-empty entry that should be shown.
    pub fn record(&mut self, path: impl Into<PathBuf>) -> bool {
        let path = path.into();
        if path.as_os_str().is_empty() {
            return false;
        }
        self.entries.retain(|existing| existing != &path);
        self.entries.insert(0, path);
        self.entries.truncate(MAX_RECENT_FILES);
        self.save();
        true
    }

    /// Clears the recent-files list and persists the empty list.
    pub fn clear(&mut self) -> bool {
        let changed = !self.entries.is_empty();
        self.entries.clear();
        self.save();
        changed
    }

    /// Menu rows for the "文件 → 最近文件" submenu (not persisted directly).
    pub fn menu_entries(&self) -> Vec<RecentFile> {
        self.entries
            .iter()
            .map(|path| RecentFile {
                label: recent_label(path),
                path: path.clone(),
            })
            .collect()
    }

    fn save(&self) {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = render_recent_toml(&self.entries);
        let _ = write_file_atomic(&self.path, &body, LineEnding::Lf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "typort-recent-files-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_paths_follow_platform_user_config_dirs() {
        let temp = Path::new("/tmp");
        assert_eq!(
            resolve_recent_files_path(
                ConfigPlatform::Windows,
                Some(OsStr::new(r"C:\Users\me\AppData\Roaming")),
                None,
                None,
                temp,
            ),
            Path::new(r"C:\Users\me\AppData\Roaming")
                .join("Typort")
                .join(RECENT_FILES_FILE_NAME)
        );
        assert_eq!(
            resolve_recent_files_path(
                ConfigPlatform::MacOs,
                None,
                Some(OsStr::new("/Users/me")),
                None,
                temp,
            ),
            Path::new("/Users/me/Library/Application Support/Typort").join(RECENT_FILES_FILE_NAME)
        );
        assert_eq!(
            resolve_recent_files_path(
                ConfigPlatform::Linux,
                None,
                Some(OsStr::new("/home/me")),
                Some(OsStr::new("/data/xdg")),
                temp,
            ),
            Path::new("/data/xdg/typort").join(RECENT_FILES_FILE_NAME)
        );
        assert_eq!(
            resolve_recent_files_path(
                ConfigPlatform::Linux,
                None,
                Some(OsStr::new("/home/me")),
                Some(OsStr::new("")),
                temp,
            ),
            Path::new("/home/me/.config/typort").join(RECENT_FILES_FILE_NAME)
        );
        let fallback = temp.join("typort-config").join(RECENT_FILES_FILE_NAME);
        assert_eq!(
            resolve_recent_files_path(ConfigPlatform::Linux, None, None, None, temp),
            fallback
        );
        assert_eq!(
            resolve_recent_files_path(
                ConfigPlatform::MacOs,
                None,
                Some(OsStr::new("")),
                None,
                temp
            ),
            fallback
        );
        assert_eq!(
            resolve_recent_files_path(
                ConfigPlatform::Windows,
                Some(OsStr::new("")),
                None,
                None,
                temp
            ),
            fallback
        );
    }

    #[test]
    fn missing_or_corrupt_store_degrades_to_empty() {
        let dir = temp_dir("corrupt");
        let missing = RecentFiles::load_from(dir.join("missing.toml"));
        assert!(missing.is_empty());

        let broken = dir.join("recent_files.toml");
        fs::write(&broken, "files = [\"unterminated").unwrap();
        let loaded = RecentFiles::load_from(&broken);
        // An unterminated string is ignored rather than panicking.
        assert!(loaded.entries().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_persists_dedupes_and_moves_entry_to_front() {
        let dir = temp_dir("record");
        let path = dir.join("recent_files.toml");
        {
            let mut store = RecentFiles::new(&path);
            assert!(store.record("/ws/a.md"));
            assert!(store.record("/ws/b.md"));
            assert!(store.record("/ws/a.md"));
            assert_eq!(
                store.entries(),
                [PathBuf::from("/ws/a.md"), PathBuf::from("/ws/b.md")]
            );
        }
        let reloaded = RecentFiles::load_from(&path);
        assert_eq!(
            reloaded.entries(),
            [PathBuf::from("/ws/a.md"), PathBuf::from("/ws/b.md")]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_truncates_to_ten_most_recent_entries() {
        let dir = temp_dir("truncate");
        let path = dir.join("recent_files.toml");
        let mut store = RecentFiles::new(&path);
        for index in 0..15 {
            store.record(PathBuf::from(format!("/ws/doc-{index}.md")));
        }
        assert_eq!(store.entries().len(), MAX_RECENT_FILES);
        assert_eq!(store.entries()[0], PathBuf::from("/ws/doc-14.md"));
        assert_eq!(store.entries()[9], PathBuf::from("/ws/doc-5.md"));
        let reloaded = RecentFiles::load_from(&path);
        assert_eq!(reloaded.entries(), store.entries());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_empties_and_persists_empty_list() {
        let dir = temp_dir("clear");
        let path = dir.join("recent_files.toml");
        let mut store = RecentFiles::new(&path);
        store.record("/ws/a.md");
        assert!(store.clear());
        assert!(store.is_empty());
        let reloaded = RecentFiles::load_from(&path);
        assert!(reloaded.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn toml_rendering_roundtrips_escaped_paths_and_skips_empty() {
        let entries = vec![
            PathBuf::from("/tmp/quote \"name\"/note.md"),
            PathBuf::from("/tmp/back\\slash.md"),
            PathBuf::from("/tmp/中文 文档.md"),
        ];
        let rendered = render_recent_toml(&entries);
        assert!(rendered.contains("files = ["));
        assert_eq!(parse_recent_toml(&rendered), entries);
        // Duplicates and over-long input are normalized by the parser too.
        let mut many = Vec::new();
        for index in 0..12 {
            many.push(PathBuf::from(format!("/ws/{index}.md")));
        }
        many.push(PathBuf::from("/ws/0.md"));
        assert_eq!(parse_recent_toml(&render_recent_toml(&many)).len(), 10);
        assert!(parse_recent_toml("files = []").is_empty());
    }

    #[test]
    fn menu_entries_use_file_name_labels_and_keep_paths() {
        let mut store = RecentFiles::new("/tmp/unused.toml");
        store.entries = vec![PathBuf::from("/ws/notes/a.md"), PathBuf::from("/ws/b.md")];
        let rows = store.menu_entries();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "a.md");
        assert_eq!(rows[0].path, PathBuf::from("/ws/notes/a.md"));
        assert_eq!(rows[1].label, "b.md");
        assert_eq!(recent_label(Path::new("")), "");
    }
}
