//! Typort document core engine (pure Rust, zero GUI dependencies).
//!
//! Implements the `docs/ARCHITECTURE.md` §4 contract:
//! - [`buffer`]: Rope-backed text buffer, selection, UTF-8/UTF-16 conversion,
//!   monotonic revision number and transaction edits.
//! - [`history`]: transaction-level undo/redo with 500ms typing coalescing.
//! - [`parser`]: Markdown block + inline AST with exact byte offsets.
//! - [`projection`]: Active-Token Concealment projection and [`projection::OffsetMap`].
//! - [`outline`]: H1-H6 outline extraction and CJK/Latin document stats.
//! - [`io`]: UTF-8 file I/O preserving CRLF/LF endings with atomic writes.

pub mod buffer;
pub mod history;
pub mod io;
pub mod outline;
pub mod parser;
pub mod projection;

pub use buffer::{ByteOffset, EditOp, Selection, TextBuffer};
pub use history::{EditKind, History, TYPING_MERGE_WINDOW_MS, Transaction};
pub use io::{FileDocument, LineEnding, read_file, save_document, write_file_atomic};
pub use outline::{DocumentStats, OutlineItem, document_stats, extract_outline, outline};
pub use parser::{BlockKind, BlockNode, DocumentAst, InlineKind, InlineSpan, parse_document};
pub use projection::{
    OffsetMap, ProjectedBlock, StyleKind, StyledRun, project_block, project_document,
};
