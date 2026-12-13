pub(super) fn code_only_source(source: &str) -> String {
    crate::rust_syntax::blank_non_code(source)
}
