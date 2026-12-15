//! Native file dialogs, atomic document persistence and autosave debounce.
//!
//! Disk writes always go through [`typort_core::io`] (`read_file` /
//! `write_file_atomic`) so UTF-8 decoding, CRLF/LF preservation and the
//! same-directory temp-file rename ride on the core engine contract.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use typort_core::{FileDocument, LineEnding, read_file, write_file_atomic};

/// Idle interval after the last edit before an associated file is autosaved.
pub const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);

/// Extensions offered by the Markdown open dialog.
pub const MARKDOWN_EXTENSIONS: [&str; 4] = ["md", "markdown", "mdown", "mkd"];

/// Label of the Markdown file filter.
pub const MARKDOWN_FILTER: &str = "Markdown";

/// Default extension appended by Save As when the user omits one.
pub const DEFAULT_EXTENSION: &str = "md";

/// A document loaded at startup from a command-line path (or a fresh buffer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupDocument {
    /// Associated disk path, when a command-line argument was loaded.
    pub path: Option<PathBuf>,
    /// LF-normalized text plus the line ending to restore on save.
    pub document: FileDocument,
    /// Non-fatal startup error shown once in the status bar.
    pub error: Option<String>,
}

/// A fresh LF Markdown document.
pub fn new_document() -> FileDocument {
    FileDocument {
        text: String::new(),
        line_ending: LineEnding::Lf,
    }
}

/// Picks the first non-flag command-line argument as the file to open.
pub fn parse_open_argument<I>(args: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = String>,
{
    args.into_iter()
        .find(|arg| !arg.is_empty() && !arg.starts_with('-'))
        .map(PathBuf::from)
}

/// Resolves the startup document from CLI arguments (`std::env::args().skip(1)`).
pub fn startup_document<I>(args: I) -> StartupDocument
where
    I: IntoIterator<Item = String>,
{
    let Some(path) = parse_open_argument(args) else {
        return StartupDocument {
            path: None,
            document: new_document(),
            error: None,
        };
    };
    match read_document(&path) {
        Ok(document) => StartupDocument {
            path: Some(path),
            document,
            error: None,
        },
        Err(err) => StartupDocument {
            path: None,
            document: new_document(),
            error: Some(format!("无法打开 {}：{err}", path.display())),
        },
    }
}

/// Reads a UTF-8 Markdown file, preserving its line ending.
pub fn read_document(path: &Path) -> io::Result<FileDocument> {
    read_file(path)
}

/// Atomically saves LF-normalized editor text using `line_ending`.
pub fn save_document(path: &Path, text: &str, line_ending: LineEnding) -> io::Result<()> {
    write_file_atomic(path, text, line_ending)
}

/// Native "Open" dialog filtered to Markdown documents.
pub fn pick_open_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("打开 Markdown 文件")
        .add_filter(MARKDOWN_FILTER, &MARKDOWN_EXTENSIONS)
        .pick_file()
}

/// Title of the workspace folder picker.
pub const OPEN_FOLDER_DIALOG_TITLE: &str = "打开文件夹";

/// Native directory picker used by `OpenFolder` (`Mod+Shift+O`) and the
/// sidebar empty-state guidance button to choose the workspace root.
pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(OPEN_FOLDER_DIALOG_TITLE)
        .pick_folder()
}

/// Native "Save As" dialog pre-filled with `default_name`.
pub fn pick_save_file(default_name: &str) -> Option<PathBuf> {
    let path = rfd::FileDialog::new()
        .set_title("另存为")
        .set_file_name(default_name)
        .add_filter(MARKDOWN_FILTER, &[DEFAULT_EXTENSION])
        .save_file()?;
    Some(ensure_markdown_extension(path))
}

/// Appends `.md` when the chosen Save As path has no extension.
pub fn ensure_markdown_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension(DEFAULT_EXTENSION)
    } else {
        path
    }
}

/// Debounce timer for the 1.5s autosave window.
///
/// Pure (injectable `Instant`) so the debounce contract is unit-tested
/// without GPUI or a wall-clock sleep.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutoSaveTimer {
    deadline: Option<Instant>,
}

impl AutoSaveTimer {
    /// No pending autosave.
    pub fn new() -> Self {
        Self::default()
    }

    /// Arms (or re-arms) the timer for `AUTOSAVE_DELAY` after `now`.
    pub fn schedule(&mut self, now: Instant) {
        self.deadline = Some(now + AUTOSAVE_DELAY);
    }

    /// Drops any pending autosave.
    pub fn cancel(&mut self) {
        self.deadline = None;
    }

    /// Time left until the pending deadline at `now`, or `None` when no
    /// autosave is armed. Used by the async debounce loop to keep waiting when
    /// an OS/futures timer wakes early instead of dropping the save.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    /// Whether the armed deadline has elapsed at `now`.
    pub fn is_due(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }

    /// Consumes the pending autosave if it is due at `now`.
    pub fn take_if_due(&mut self, now: Instant) -> bool {
        if self.is_due(now) {
            self.deadline = None;
            true
        } else {
            false
        }
    }

    /// Autosave only applies to dirty documents already bound to a disk path.
    pub fn should_autosave(path: Option<&Path>, dirty: bool) -> bool {
        path.is_some() && dirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn unique_path(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("typort-app-io-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        dir.join(format!("{name}-{serial}"))
    }

    #[test]
    fn open_argument_skips_flags_and_takes_first_path() {
        let args = vec![
            "--flag".to_string(),
            "notes/todo.md".to_string(),
            "b.md".to_string(),
        ];
        assert_eq!(
            parse_open_argument(args),
            Some(PathBuf::from("notes/todo.md"))
        );
        assert_eq!(parse_open_argument(Vec::<String>::new()), None);
        assert_eq!(
            parse_open_argument(["--verbose".to_string(), "-x".to_string()]),
            None
        );
    }

    #[test]
    fn startup_without_argument_is_untitled_lf() {
        let startup = startup_document(Vec::<String>::new());
        assert_eq!(startup.path, None);
        assert_eq!(startup.document, new_document());
        assert_eq!(startup.document.line_ending, LineEnding::Lf);
        assert_eq!(startup.error, None);
    }

    #[test]
    fn startup_loads_crlf_file_and_preserves_line_ending() {
        let path = unique_path("crlf.md");
        fs::write(&path, "a\r\nb\r\n").unwrap();
        let startup = startup_document([path.to_string_lossy().into_owned()]);
        assert_eq!(startup.path.as_deref(), Some(path.as_path()));
        assert_eq!(startup.document.text, "a\nb\n");
        assert_eq!(startup.document.line_ending, LineEnding::CrLf);
        assert_eq!(startup.error, None);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn startup_reports_missing_path_without_panicking() {
        let missing = unique_path("missing.md");
        let startup = startup_document([missing.to_string_lossy().into_owned()]);
        assert_eq!(startup.path, None);
        assert_eq!(startup.document, new_document());
        assert!(startup.error.as_deref().unwrap_or("").contains("无法打开"));
    }

    #[test]
    fn save_document_roundtrips_and_restores_crlf() {
        let path = unique_path("save.md");
        save_document(&path, "line1\nline2\n", LineEnding::CrLf).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "line1\r\nline2\r\n");
        let loaded = read_document(&path).unwrap();
        assert_eq!(loaded.text, "line1\nline2\n");
        assert_eq!(loaded.line_ending, LineEnding::CrLf);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn save_as_appends_md_only_when_extension_is_missing() {
        assert_eq!(
            ensure_markdown_extension(PathBuf::from("/tmp/draft")),
            PathBuf::from("/tmp/draft.md")
        );
        assert_eq!(
            ensure_markdown_extension(PathBuf::from("/tmp/draft.markdown")),
            PathBuf::from("/tmp/draft.markdown")
        );
    }

    #[test]
    fn autosave_timer_debounces_to_1500ms_and_consumes_once() {
        let start = Instant::now();
        let mut timer = AutoSaveTimer::new();
        timer.schedule(start);
        assert!(!timer.is_due(start + Duration::from_millis(1499)));
        assert!(timer.is_due(start + Duration::from_millis(1500)));
        assert!(timer.take_if_due(start + Duration::from_millis(1500)));
        assert!(!timer.take_if_due(start + Duration::from_millis(1600)));
    }

    #[test]
    fn autosave_timer_reschedule_extends_deadline() {
        let start = Instant::now();
        let mut timer = AutoSaveTimer::new();
        timer.schedule(start);
        timer.schedule(start + Duration::from_millis(800));
        assert!(!timer.take_if_due(start + Duration::from_millis(2000)));
        assert!(timer.take_if_due(start + Duration::from_millis(2300)));
    }

    #[test]
    fn autosave_timer_cancel_clears_pending_save() {
        let start = Instant::now();
        let mut timer = AutoSaveTimer::new();
        timer.schedule(start);
        timer.cancel();
        assert_eq!(timer.remaining(start + Duration::from_secs(1)), None);
        assert!(!timer.is_due(start + Duration::from_secs(1)));
        assert!(!timer.take_if_due(start + Duration::from_secs(10)));
    }

    #[test]
    fn autosave_timer_early_wake_keeps_pending_save_until_due() {
        // Mirrors the async debounce loop: every wake-up asks for the time
        // remaining; a timer that fires 1ms early must yield a positive wait
        // rather than consume/drop the pending save.
        let start = Instant::now();
        let mut timer = AutoSaveTimer::new();
        timer.schedule(start);
        assert_eq!(timer.remaining(start), Some(AUTOSAVE_DELAY));
        assert_eq!(
            timer.remaining(start + Duration::from_millis(1495)),
            Some(Duration::from_millis(5))
        );
        assert!(!timer.take_if_due(start + Duration::from_millis(1499)));
        assert_eq!(
            timer.remaining(start + Duration::from_millis(1499)),
            Some(Duration::from_millis(1))
        );

        // Simulate a timer that wakes early several times (always before the
        // deadline): each wake yields a positive remaining wait, so the save
        // stays armed until the deadline is finally reached.
        let mut now = start;
        for _ in 0..3 {
            let remaining = timer.remaining(now).expect("timer armed");
            assert!(!remaining.is_zero());
            // Sleep only half the reported wait to model an early wake.
            now += remaining / 2;
            assert!(timer.remaining(now).is_some_and(|left| left < remaining));
            assert!(!timer.is_due(now));
            assert!(!timer.take_if_due(now));
        }
        assert!(timer.remaining(now).is_some());
        let due = now + timer.remaining(now).expect("timer still armed");
        assert!(timer.is_due(due));
        assert!(timer.take_if_due(due));
        assert_eq!(timer.remaining(due), None);
        assert!(due >= start + AUTOSAVE_DELAY);
    }

    #[test]
    fn autosave_policy_requires_path_and_dirty() {
        let path = Path::new("/tmp/note.md");
        assert!(!AutoSaveTimer::should_autosave(None, true));
        assert!(!AutoSaveTimer::should_autosave(Some(path), false));
        assert!(AutoSaveTimer::should_autosave(Some(path), true));
    }
}
