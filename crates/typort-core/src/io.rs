//! UTF-8 file I/O preserving CRLF/LF line endings with atomic writes.
//!
//! [`read_file`] detects the file's line ending and normalizes text to LF for
//! the editor buffer. [`write_file_atomic`] converts back to the requested
//! ending and replaces the target via a same-directory temp file + rename so a
//! crash mid-write can never truncate the user's document.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Line ending style of a document file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    /// Detect the line ending of raw file text from its first newline.
    pub fn detect(text: &str) -> Self {
        match text.find('\n') {
            Some(idx) if idx > 0 && text.as_bytes()[idx - 1] == b'\r' => LineEnding::CrLf,
            _ => LineEnding::Lf,
        }
    }

    /// Normalize raw file text to LF line endings.
    pub fn normalize(text: &str) -> String {
        if !text.contains('\r') {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            } else {
                out.push(ch);
            }
        }
        out
    }

    /// Render LF-normalized editor text using this line ending.
    pub fn apply(self, text: &str) -> String {
        match self {
            LineEnding::Lf => text.to_string(),
            LineEnding::CrLf => {
                let mut out = String::with_capacity(text.len() + text.matches('\n').count());
                let mut chars = text.chars().peekable();
                while let Some(ch) = chars.next() {
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                        out.push_str("\r\n");
                    } else if ch == '\n' {
                        out.push_str("\r\n");
                    } else {
                        out.push(ch);
                    }
                }
                out
            }
        }
    }
}

/// Loaded document: LF-normalized buffer text plus the file's original ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDocument {
    pub text: String,
    pub line_ending: LineEnding,
}

/// Read a UTF-8 file, detecting and normalizing its line endings.
pub fn read_file(path: impl AsRef<Path>) -> io::Result<FileDocument> {
    let raw = fs::read_to_string(path)?;
    let line_ending = LineEnding::detect(&raw);
    let text = LineEnding::normalize(&raw);
    Ok(FileDocument { text, line_ending })
}

/// Atomically write `text` (LF-normalized) using `line_ending`.
///
/// Writes to a temporary file in the target directory, fsyncs it, then renames
/// it over the destination. On any failure the temp file is removed.
pub fn write_file_atomic(
    path: impl AsRef<Path>,
    text: &str,
    line_ending: LineEnding,
) -> io::Result<()> {
    let path = path.as_ref();
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let rendered = line_ending.apply(text);

    let (tmp_path, mut file) = create_temp_file(parent, file_name)?;
    let write_result = (|| -> io::Result<()> {
        file.write_all(rendered.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Ok(meta) = fs::metadata(path)
        && let Err(err) = fs::set_permissions(&tmp_path, meta.permissions())
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Save an editor document, restoring its original line ending atomically.
pub fn save_document(path: impl AsRef<Path>, document: &FileDocument) -> io::Result<()> {
    write_file_atomic(path, &document.text, document.line_ending)
}

fn create_temp_file(parent: &Path, file_name: &std::ffi::OsStr) -> io::Result<(PathBuf, fs::File)> {
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = std::ffi::OsString::from(".");
        name.push(file_name);
        name.push(format!(".typort-tmp-{pid}-{seq}"));
        let tmp_path = parent.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((tmp_path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique temp file",
    ))
}
