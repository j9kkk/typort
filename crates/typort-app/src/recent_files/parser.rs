//! Strict TOML parsing of the top-level `files = [...]` array in
//! `recent_files.toml`.
//!
//! Only entries inside the `files` array can contribute paths: comments
//! (including ones containing quotes), other keys/tables and malformed input
//! are ignored so they can never leak into the recent-files menu.

use std::path::PathBuf;

use super::MAX_RECENT_FILES;

/// Extracts the body of the top-level `files = [ ... ]` array.
///
/// TOML comments (including ones containing quote characters), other keys and
/// tables are skipped: only entries inside the `files` array can become recent
/// paths. Returns `None` when there is no top-level `files` array or the array
/// is never closed.
fn files_array_body(text: &str) -> Option<String> {
    let mut lines = text.split_inclusive('\n');
    let mut value = None;
    let mut in_table = false;
    for line in &mut lines {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            in_table = true;
            continue;
        }
        if in_table {
            continue;
        }
        let Some(after_key) = trimmed.strip_prefix("files") else {
            continue;
        };
        // Reject keys such as `files_extra = ...`: only `files =` matches.
        if !after_key.starts_with(|ch: char| ch.is_whitespace() || ch == '=') {
            continue;
        }
        let Some(after_eq) = after_key.trim_start().strip_prefix('=') else {
            continue;
        };
        let mut remainder = after_eq.to_owned();
        for continuation in lines.by_ref() {
            remainder.push_str(continuation);
        }
        value = Some(remainder);
        break;
    }
    let remainder = value?;

    let mut chars = remainder.chars().peekable();
    // Skip whitespace/comments up to the opening bracket.
    while let Some(&ch) = chars.peek() {
        match ch {
            _ if ch.is_whitespace() => {
                chars.next();
            }
            '#' => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            _ => break,
        }
    }
    if chars.next() != Some('[') {
        return None;
    }

    let mut body = String::new();
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut in_comment = false;
    for ch in chars {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
            }
            continue;
        }
        if in_string {
            body.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '#' => in_comment = true,
            '"' => {
                in_string = true;
                body.push(ch);
            }
            '[' => {
                depth += 1;
                body.push(ch);
            }
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(body);
                }
                body.push(ch);
            }
            other => body.push(other),
        }
    }
    None
}

/// Decodes one TOML basic string after its opening quote.
fn read_basic_string(chars: &mut impl Iterator<Item = char>) -> Option<String> {
    let mut value = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(value),
            '\\' => match chars.next()? {
                '\\' => value.push('\\'),
                '"' => value.push('"'),
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                'u' => {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        hex.push(chars.next()?);
                    }
                    if let Ok(code) = u32::from_str_radix(&hex, 16)
                        && let Some(decoded) = char::from_u32(code)
                    {
                        value.push(decoded);
                    }
                }
                other => {
                    value.push('\\');
                    value.push(other);
                }
            },
            c => value.push(c),
        }
    }
    None
}

/// Parses the quoted path strings from the top-level `files` array of a TOML
/// document, deduplicating and truncating to [`MAX_RECENT_FILES`]. Comments,
/// other keys/tables and malformed input can never leak into the list.
pub fn parse_recent_toml(text: &str) -> Vec<PathBuf> {
    let Some(body) = files_array_body(text) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = Vec::new();
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let Some(value) = read_basic_string(&mut chars) else {
            break;
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_parsing_ignores_comments_other_keys_and_tables() {
        let text = "\
# Typort 最近文件列表
# \"comment-note.md\" 是注释，不是记录
version = \"1\"
files_extra = \"/ws/ignored.md\"
files = [
  # \"inside-comment.md\"
  \"/ws/a.md\", # trailing comment with \"quotes\"
  \"/ws/b.md\",
]
notes = \"/ws/other-key.md\"

[metadata]
files = [\"/ws/nested-table.md\"]
";
        assert_eq!(
            parse_recent_toml(text),
            vec![PathBuf::from("/ws/a.md"), PathBuf::from("/ws/b.md")]
        );
        // No top-level `files` array at all degrades to an empty list.
        assert!(parse_recent_toml("version = \"1\"\nother = \"/ws/x.md\"\n").is_empty());
        // A file path inside a table is not the top-level list either.
        assert!(parse_recent_toml("[metadata]\nfiles = [\"/ws/x.md\"]\n").is_empty());
        // Comments before the opening bracket are skipped too.
        assert_eq!(
            parse_recent_toml("files = [ # comment with \"quote\"\n  \"/ws/c.md\"\n]"),
            vec![PathBuf::from("/ws/c.md")]
        );
        // Brackets inside quoted paths do not terminate the array early.
        assert_eq!(
            parse_recent_toml("files = [\"/ws/[draft].md\"]\nother = \"x\""),
            vec![PathBuf::from("/ws/[draft].md")]
        );
    }
}
