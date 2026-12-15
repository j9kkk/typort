//! Fenced code block syntax highlighting.
//!
//! The syntax definitions come from `syntect` using its pure-Rust
//! `fancy-regex` engine (no Oniguruma C dependency), loaded once through a
//! [`OnceLock`] and cached per `(language, code)` snippet so scrolling and
//! re-renders never parse or load the default syntax dump again.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};
use syntect::util::LinesWithEndings;

/// Semantic token classes mapped onto [`typort_theme::ThemeTokens`] colors by
/// the renderer. `Plain` means "use the block's base code color".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxClass {
    Plain,
    Comment,
    Keyword,
    String,
    Number,
    Function,
    Type,
    Variable,
    Operator,
    Punctuation,
    Error,
}

/// A highlighted byte range relative to the start of the code block content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub range: Range<usize>,
    pub class: SyntaxClass,
}

type CacheKey = (String, String);
type HighlightCache = Mutex<HashMap<CacheKey, Arc<Vec<HighlightSpan>>>>;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static HIGHLIGHT_CACHE: OnceLock<HighlightCache> = OnceLock::new();

/// The lazily loaded default syntax definitions (`default-fancy`, pure Rust).
pub fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn cache() -> &'static HighlightCache {
    HIGHLIGHT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Highlight `code` as `language` and return cached runs relative to the
/// start of `code`.
///
/// Unknown or missing languages (and plain text) return an empty run list, so
/// the renderer paints the whole block with the theme's default code color.
pub fn highlight_code(code: &str, language: Option<&str>) -> Arc<Vec<HighlightSpan>> {
    if code.is_empty() {
        return Arc::new(Vec::new());
    }
    let lang = language.unwrap_or("").trim().to_ascii_lowercase();
    if lang.is_empty() {
        return Arc::new(Vec::new());
    }
    let key = (lang.clone(), code.to_owned());
    if let Some(hit) = cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).cloned())
    {
        return hit;
    }

    let set = syntax_set();
    let syntax = set
        .find_syntax_by_token(&lang)
        .or_else(|| set.find_syntax_by_name(&lang));
    let spans = match syntax {
        Some(syntax) => compute_spans(code, syntax, set),
        None => Vec::new(),
    };
    let spans = Arc::new(spans);
    if let Ok(mut cache) = cache().lock() {
        cache.insert(key, spans.clone());
    }
    spans
}

fn compute_spans(
    code: &str,
    syntax: &syntect::parsing::SyntaxReference,
    set: &SyntaxSet,
) -> Vec<HighlightSpan> {
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut spans: Vec<HighlightSpan> = Vec::new();
    let mut line_offset = 0usize;

    for line in LinesWithEndings::from(code) {
        let Ok(ops) = state.parse_line(line, set) else {
            line_offset += line.len();
            continue;
        };
        let mut pos = 0usize;
        for (idx, op) in ops {
            let idx = idx.min(line.len());
            if idx > pos {
                push_segment(
                    &mut spans,
                    line_offset + pos..line_offset + idx,
                    classify(&stack),
                );
                pos = idx;
            }
            let _ = stack.apply(&op);
        }
        if pos < line.len() {
            push_segment(
                &mut spans,
                line_offset + pos..line_offset + line.len(),
                classify(&stack),
            );
        }
        line_offset += line.len();
    }
    spans
}

fn push_segment(spans: &mut Vec<HighlightSpan>, range: Range<usize>, class: SyntaxClass) {
    if class == SyntaxClass::Plain || range.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.class == class
        && last.range.end == range.start
    {
        last.range.end = range.end;
        return;
    }
    spans.push(HighlightSpan { range, class });
}

fn classify(stack: &ScopeStack) -> SyntaxClass {
    for scope in stack.as_slice().iter().rev() {
        let class = classify_scope(*scope);
        if class != SyntaxClass::Plain {
            return class;
        }
    }
    SyntaxClass::Plain
}

fn classify_scope(scope: Scope) -> SyntaxClass {
    let name = scope.build_string();
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("comment") || lower.contains(".comment") {
        SyntaxClass::Comment
    } else if lower.contains("invalid") || lower.contains("illegal") {
        SyntaxClass::Error
    } else if lower.contains("keyword.operator") || lower.contains("punctuation.operator") {
        SyntaxClass::Operator
    } else if lower.starts_with("keyword") || lower.contains(".keyword") {
        SyntaxClass::Keyword
    } else if lower.starts_with("string") || lower.contains(".string") {
        SyntaxClass::String
    } else if lower.contains("numeric") || lower.contains("constant.numeric") {
        SyntaxClass::Number
    } else if lower.contains("constant.language") || lower.starts_with("constant") {
        SyntaxClass::Keyword
    } else if lower.contains("entity.name.function")
        || lower.contains("support.function")
        || lower.contains("variable.function")
    {
        SyntaxClass::Function
    } else if lower.contains("entity.name.type")
        || lower.contains("entity.name.class")
        || lower.contains("entity.name.struct")
        || lower.contains("entity.name.enum")
        || lower.contains("entity.name.tag")
        || lower.contains("support.type")
        || lower.contains("support.class")
        || lower.contains("entity.other.inherited-class")
    {
        SyntaxClass::Type
    } else if lower.contains("variable")
        || lower.contains("meta.attribute")
        || lower.contains("entity.other.attribute-name")
    {
        SyntaxClass::Variable
    } else if lower.contains("punctuation") {
        SyntaxClass::Punctuation
    } else if lower.contains("storage") || lower.contains("meta.tag") {
        SyntaxClass::Keyword
    } else {
        SyntaxClass::Plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_highlighting_yields_semantic_classes() {
        let code = "// greet\nfn main() {\n    let msg = \"hi\";\n    println!(\"{}\", 42);\n}\n";
        let spans = highlight_code(code, Some("rust"));
        assert!(
            !spans.is_empty(),
            "rust code should produce highlight spans"
        );
        let classes: Vec<_> = spans.iter().map(|s| s.class).collect();
        assert!(classes.contains(&SyntaxClass::Comment), "{classes:?}");
        assert!(classes.contains(&SyntaxClass::Keyword), "{classes:?}");
        assert!(classes.contains(&SyntaxClass::String), "{classes:?}");
        assert!(classes.contains(&SyntaxClass::Number), "{classes:?}");
        // Every span stays inside the code and is non-empty.
        for span in spans.iter() {
            assert!(!span.range.is_empty());
            assert!(span.range.end <= code.len());
        }
    }

    #[test]
    fn highlight_is_cached_and_unknown_language_is_empty() {
        let code = "fn cached() {}\n";
        let first = highlight_code(code, Some("rust"));
        let second = highlight_code(code, Some("rust"));
        assert!(
            Arc::ptr_eq(&first, &second),
            "second call must hit the OnceLock cache"
        );
        assert!(highlight_code(code, Some("not-a-real-language")).is_empty());
        assert!(highlight_code(code, None).is_empty());
        assert!(highlight_code("", Some("rust")).is_empty());
    }

    #[test]
    fn multiline_comment_spans_cover_newlines() {
        let code = "/* a\n b */\nlet x = 1;\n";
        let spans = highlight_code(code, Some("rust"));
        let comments: Vec<_> = spans
            .iter()
            .filter(|s| s.class == SyntaxClass::Comment)
            .collect();
        assert!(!comments.is_empty());
        let total: usize = comments.iter().map(|s| s.range.end - s.range.start).sum();
        assert!(total >= "/* a\n b */".len(), "comment spans: {comments:?}");
    }
}
