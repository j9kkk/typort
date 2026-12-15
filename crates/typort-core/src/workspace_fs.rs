//! Workspace Markdown file tree scanning and cross-file search.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::buffer::ByteOffset;
use crate::search::{SearchOptions, find_all};

/// Directories never descended into by [`scan_markdown_tree`].
const SKIP_DIRS: &[&str] = &["target", "node_modules"];

/// Maximum number of characters kept in a [`WorkspaceHit::preview`].
const PREVIEW_MAX_CHARS: usize = 120;

/// One entry of the Markdown workspace tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub children: Vec<FileEntry>,
}

/// A match found by [`search_workspace`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceHit {
    pub path: PathBuf,
    pub line: usize,
    pub byte_offset: ByteOffset,
    pub preview: String,
}

/// Recursively scan `root` for directories and `.md`/`.markdown` files.
///
/// Hidden entries (leading `.`, which includes `.git`) as well as `target`
/// and `node_modules` directories are skipped. Directory symlinks are not
/// followed, so cyclic links cannot recurse forever. Entries are sorted with
/// directories first, then by name (case-insensitive, deterministic tie-break).
pub fn scan_markdown_tree(root: &Path) -> io::Result<Vec<FileEntry>> {
    scan_dir(root)
}

fn scan_dir(dir: &Path) -> io::Result<Vec<FileEntry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        let is_dir = if file_type.is_dir() {
            true
        } else if file_type.is_symlink() {
            // Never descend into directory symlinks: a link to an ancestor
            // directory would otherwise recurse without bound.
            match fs::metadata(&path) {
                Ok(meta) if meta.is_dir() => continue,
                Ok(meta) if meta.is_file() && is_markdown_file(&name) => false,
                _ => continue,
            }
        } else {
            false
        };
        if is_dir {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            let children = scan_dir(&path)?;
            entries.push(FileEntry {
                path,
                name,
                is_dir: true,
                children,
            });
        } else if is_markdown_file(&name) {
            entries.push(FileEntry {
                path,
                name,
                is_dir: false,
                children: Vec::new(),
            });
        }
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

fn is_markdown_file(name: &str) -> bool {
    match Path::new(name).extension().and_then(|ext| ext.to_str()) {
        Some(ext) => {
            let ext = ext.to_ascii_lowercase();
            ext == "md" || ext == "markdown"
        }
        None => false,
    }
}

/// Search every Markdown file under `root` and return at most `max_hits`
/// matches in deterministic tree order.
///
/// A missing or unreadable `root` is an error. Individual files that cannot
/// be read (deleted mid-scan, permissions, non-UTF-8 content) are skipped so
/// the remaining workspace is still searched.
pub fn search_workspace(
    root: &Path,
    pattern: &str,
    opts: SearchOptions,
    max_hits: usize,
) -> Result<Vec<WorkspaceHit>, String> {
    // Validate the pattern up front so an invalid regex errors even when the
    // workspace has no Markdown files.
    find_all("", pattern, opts)?;
    if pattern.is_empty() || max_hits == 0 {
        return Ok(Vec::new());
    }
    let tree = scan_markdown_tree(root).map_err(|err| err.to_string())?;
    let mut files = Vec::new();
    collect_files(&tree, &mut files);

    let mut hits = Vec::new();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let matches = find_all(&text, pattern, opts)?;
        for m in matches {
            if hits.len() >= max_hits {
                return Ok(hits);
            }
            hits.push(WorkspaceHit {
                preview: line_preview(&text, m.range.start),
                path: path.clone(),
                line: m.line,
                byte_offset: m.range.start,
            });
        }
    }
    Ok(hits)
}

fn collect_files(entries: &[FileEntry], out: &mut Vec<PathBuf>) {
    for entry in entries {
        if entry.is_dir {
            collect_files(&entry.children, out);
        } else {
            out.push(entry.path.clone());
        }
    }
}

fn line_preview(text: &str, offset: usize) -> String {
    let start = text[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[offset..]
        .find('\n')
        .map(|i| offset + i)
        .unwrap_or(text.len());
    let line = text[start..end].trim_end_matches('\r').trim();
    if line.chars().count() <= PREVIEW_MAX_CHARS {
        return line.to_string();
    }
    let mut preview: String = line.chars().take(PREVIEW_MAX_CHARS).collect();
    preview.push('…');
    preview
}
