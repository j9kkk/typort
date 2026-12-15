//! Typort document core engine (pure Rust, zero GUI dependencies).
//!
//! M1-1 establishes the crate skeleton and locks in `ropey` as the text
//! storage dependency. Buffer, history, parser, projection, outline and I/O
//! modules are implemented in M1-2 per `docs/ARCHITECTURE.md` §4.

#[cfg(test)]
mod tests {
    #[test]
    fn ropey_dependency_is_wired() {
        let rope = ropey::Rope::from_str("typort");
        assert_eq!(rope.len_chars(), 6);
        assert_eq!(rope.to_string(), "typort");
    }
}
