//! Crash log persistence for release diagnostics.
//!
//! [`install_panic_hook`] is called early in `main()`. It only touches the
//! disk when a panic actually happens: the hook appends a timestamped report
//! (Typort version, OS/arch, panic location and message plus a captured
//! backtrace) to the platform log file, then forwards to the previously
//! installed hook so the default stderr output is preserved.
//!
//! The log file rotates to `crash.log.1` before it would grow past
//! [`MAX_LOG_BYTES`].

use std::any::Any;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Log file name inside the platform log directory.
pub const LOG_FILE_NAME: &str = "crash.log";
/// Rotate `crash.log` to `crash.log.1` before it grows past 2 MiB.
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

/// Platform whose standard data directory should hold the crash log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogPlatform {
    /// `%LOCALAPPDATA%\Typort\logs\crash.log`.
    Windows,
    /// `~/Library/Application Support/Typort/logs/crash.log`.
    MacOs,
    /// `$XDG_DATA_HOME/typort/logs/crash.log` or
    /// `~/.local/share/typort/logs/crash.log`.
    Linux,
}

impl LogPlatform {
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

/// Resolve the crash log path from an explicit environment snapshot.
///
/// Missing or empty environment variables fall back to
/// `temp_dir/typort-logs/crash.log`.
pub fn resolve_log_path(
    platform: LogPlatform,
    local_app_data: Option<&OsStr>,
    home: Option<&OsStr>,
    xdg_data_home: Option<&OsStr>,
    temp_dir: &Path,
) -> PathBuf {
    let directory = match platform {
        LogPlatform::Windows => {
            non_empty(local_app_data).map(|dir| Path::new(dir).join("Typort").join("logs"))
        }
        LogPlatform::MacOs => non_empty(home).map(|dir| {
            Path::new(dir)
                .join("Library")
                .join("Application Support")
                .join("Typort")
                .join("logs")
        }),
        LogPlatform::Linux => non_empty(xdg_data_home)
            .map(|dir| Path::new(dir).join("typort").join("logs"))
            .or_else(|| {
                non_empty(home).map(|dir| {
                    Path::new(dir)
                        .join(".local")
                        .join("share")
                        .join("typort")
                        .join("logs")
                })
            }),
    };
    directory
        .unwrap_or_else(|| temp_dir.join("typort-logs"))
        .join(LOG_FILE_NAME)
}

/// Crash log path for the running platform and environment.
pub fn log_path() -> PathBuf {
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let home = std::env::var_os("HOME");
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME");
    resolve_log_path(
        LogPlatform::current(),
        local_app_data.as_deref(),
        home.as_deref(),
        xdg_data_home.as_deref(),
        &std::env::temp_dir(),
    )
}

/// Format `unix_secs` as an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

/// Inputs for [`format_panic_report`].
#[derive(Debug, Clone, Copy)]
pub struct PanicRecord<'a> {
    /// Seconds since the Unix epoch when the panic happened.
    pub unix_secs: u64,
    /// Typort package version (`env!("CARGO_PKG_VERSION")`).
    pub version: &'a str,
    /// `std::env::consts::OS` of the build/run host.
    pub os: &'a str,
    /// `std::env::consts::ARCH` of the build/run host.
    pub arch: &'a str,
    /// Panic source location (`file:line:column`), when reported.
    pub location: Option<&'a str>,
    /// Panic payload message.
    pub message: &'a str,
    /// Captured backtrace text.
    pub backtrace: &'a str,
}

/// Render one crash-log entry.
pub fn format_panic_report(record: &PanicRecord<'_>) -> String {
    let location = record.location.unwrap_or("<unknown>");
    format!(
        "===== Typort panic @ {} =====\nversion: {}\ntarget: {}/{}\nlocation: {}\nmessage: {}\nbacktrace:\n{}\n===== end panic =====\n\n",
        format_timestamp(record.unix_secs),
        record.version,
        record.os,
        record.arch,
        location,
        record.message,
        record.backtrace.trim_end(),
    )
}

/// Sidecar path used for the rotated previous crash log (`crash.log.1`).
pub fn rotated_log_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(OsStr::to_os_string)
        .unwrap_or_else(|| LOG_FILE_NAME.into());
    name.push(".1");
    path.with_file_name(name)
}

fn rotate_if_needed(path: &Path, incoming_bytes: u64) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    let current = metadata.len();
    if current == 0 || current.saturating_add(incoming_bytes) <= MAX_LOG_BYTES {
        return;
    }
    let rotated = rotated_log_path(path);
    // Windows refuses to rename onto an existing file; drop the older log
    // first (NotFound is fine).
    let _ = fs::remove_file(&rotated);
    let _ = fs::rename(path, &rotated);
}

/// Append `entry` to the crash log at `path`, creating parent directories and
/// rotating past [`MAX_LOG_BYTES`].
pub fn append_log_entry(path: &Path, entry: &str) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    rotate_if_needed(path, entry.len() as u64);
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(entry.as_bytes())
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Install the global panic hook.
///
/// Panics append a formatted report to [`log_path`] (best-effort: logging
/// failures never mask the original panic) and then run the previously
/// installed hook so stderr still receives the standard panic message.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = panic_message(info.payload());
        let location = info.location().map(|location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        });
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let report = format_panic_report(&PanicRecord {
            unix_secs,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            location: location.as_deref(),
            message: &message,
            backtrace: &backtrace,
        });
        let _ = append_log_entry(&log_path(), &report);
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_root(label: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "typort-crash-log-test-{}-{}-{}",
            label,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn windows_path_prefers_local_app_data() {
        let temp = Path::new("/tmp");
        let path = resolve_log_path(
            LogPlatform::Windows,
            Some(OsStr::new(r"C:\Users\me\AppData\Local")),
            None,
            None,
            temp,
        );
        assert_eq!(
            path,
            Path::new(r"C:\Users\me\AppData\Local")
                .join("Typort")
                .join("logs")
                .join("crash.log")
        );
    }

    #[test]
    fn macos_path_uses_application_support() {
        let path = resolve_log_path(
            LogPlatform::MacOs,
            None,
            Some(OsStr::new("/Users/me")),
            None,
            Path::new("/tmp"),
        );
        assert_eq!(
            path,
            Path::new("/Users/me/Library/Application Support/Typort/logs/crash.log")
        );
    }

    #[test]
    fn linux_path_prefers_xdg_then_home_then_temp_fallback() {
        let temp = Path::new("/var/tmp");
        assert_eq!(
            resolve_log_path(
                LogPlatform::Linux,
                None,
                Some(OsStr::new("/home/me")),
                Some(OsStr::new("/data/xdg")),
                temp,
            ),
            Path::new("/data/xdg/typort/logs/crash.log")
        );
        assert_eq!(
            resolve_log_path(
                LogPlatform::Linux,
                None,
                Some(OsStr::new("/home/me")),
                Some(OsStr::new("")),
                temp,
            ),
            Path::new("/home/me/.local/share/typort/logs/crash.log")
        );
        let fallback = temp.join("typort-logs").join("crash.log");
        assert_eq!(
            resolve_log_path(LogPlatform::Linux, None, None, None, temp),
            fallback
        );
        assert_eq!(
            resolve_log_path(LogPlatform::MacOs, None, Some(OsStr::new("")), None, temp),
            fallback
        );
        assert_eq!(
            resolve_log_path(LogPlatform::Windows, Some(OsStr::new("")), None, None, temp),
            fallback
        );
    }

    #[test]
    fn running_platform_log_path_ends_with_crash_log() {
        let path = log_path();
        assert_eq!(path.file_name(), Some(OsStr::new(LOG_FILE_NAME)));
        assert!(path.is_absolute());
    }

    #[test]
    fn timestamps_render_as_utc_iso8601() {
        assert_eq!(format_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_timestamp(1_700_000_000), "2023-11-14T22:13:20Z");
        // Leap day and year roll-over boundaries.
        assert_eq!(format_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(format_timestamp(1_735_689_599), "2024-12-31T23:59:59Z");
        assert_eq!(format_timestamp(1_735_689_600), "2025-01-01T00:00:00Z");
    }

    #[test]
    fn panic_report_contains_version_target_location_message_and_backtrace() {
        let report = format_panic_report(&PanicRecord {
            unix_secs: 1_700_000_000,
            version: "9.8.7",
            os: "windows",
            arch: "x86_64",
            location: Some("crates/typort-app/src/workspace.rs:914:5"),
            message: "RefCell already borrowed: 重入",
            backtrace: "   0: typort::main\n   1: core::panicking\n\n",
        });
        assert!(report.contains("Typort panic @ 2023-11-14T22:13:20Z"));
        assert!(report.contains("version: 9.8.7"));
        assert!(report.contains("target: windows/x86_64"));
        assert!(report.contains("location: crates/typort-app/src/workspace.rs:914:5"));
        assert!(report.contains("message: RefCell already borrowed: 重入"));
        assert!(report.contains("   0: typort::main"));
        assert!(report.contains("===== end panic ====="));

        let unknown = format_panic_report(&PanicRecord {
            unix_secs: 0,
            version: "0.1.0",
            os: "linux",
            arch: "aarch64",
            location: None,
            message: "boom",
            backtrace: "",
        });
        assert!(unknown.contains("location: <unknown>"));
    }

    #[test]
    fn append_creates_parent_dirs_and_appends_entries() {
        let root = temp_root("append");
        let path = root.join("nested").join("logs").join("crash.log");
        append_log_entry(&path, "first\n").unwrap();
        append_log_entry(&path, "second\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\nsecond\n");
        assert!(!rotated_log_path(&path).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn append_rotates_to_crash_log_dot_1_past_two_megabytes() {
        let root = temp_root("rotate");
        let path = root.join("crash.log");
        let rotated = rotated_log_path(&path);
        assert_eq!(rotated, root.join("crash.log.1"));

        // Fill the active log right up to the limit; one more entry crosses it.
        let existing = vec![b'x'; (MAX_LOG_BYTES - 8) as usize];
        fs::write(&path, &existing).unwrap();
        append_log_entry(&path, "entry-1\n").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), MAX_LOG_BYTES);
        assert!(!rotated.exists(), "at the limit no rotation yet");

        append_log_entry(&path, "entry-2\n").unwrap();
        assert!(rotated.exists(), "crossing 2 MiB rotates to crash.log.1");
        assert_eq!(fs::metadata(&rotated).unwrap().len(), MAX_LOG_BYTES);
        assert_eq!(fs::read_to_string(&path).unwrap(), "entry-2\n");

        // A small entry on the fresh file appends without another rotation.
        append_log_entry(&path, "entry-3\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "entry-2\nentry-3\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn oversized_existing_log_rotates_before_the_next_append() {
        let root = temp_root("oversized");
        let path = root.join("crash.log");
        fs::write(&path, vec![b'y'; (MAX_LOG_BYTES + 10) as usize]).unwrap();
        append_log_entry(&path, "fresh\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "fresh\n");
        assert_eq!(
            fs::metadata(rotated_log_path(&path)).unwrap().len(),
            MAX_LOG_BYTES + 10
        );
        let _ = fs::remove_dir_all(&root);
    }
}
