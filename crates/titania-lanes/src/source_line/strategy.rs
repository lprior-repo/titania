use std::convert::identity;

use super::SourceLineState;

pub(super) enum ParseStrategy {
    Borrowed,
    Parsed,
}

impl ParseStrategy {
    pub(super) fn for_line(raw: &str, state: SourceLineState) -> Self {
        match state {
            SourceLineState::Code => can_borrow(raw).then_some(Self::Borrowed),
            SourceLineState::BlockComment
            | SourceLineState::NestedBlockComment { .. }
            | SourceLineState::String
            | SourceLineState::RawString { .. } => None,
        }
        .map_or(Self::Parsed, identity)
    }
}

fn can_borrow(raw: &str) -> bool {
    !raw.contains('"')
        && !raw.contains("//")
        && !raw.contains("/*")
        && !raw.contains("r\"")
        && !raw.contains("r#\"")
        && !raw.contains("r##\"")
        && !raw.contains("br\"")
        && !raw.contains("br#\"")
        && !raw.contains("br##\"")
}

#[cfg(test)]
mod tests {
    use super::can_borrow;

    #[test]
    fn only_plain_code_can_be_borrowed() {
        assert!(can_borrow("let total = left + right;"));
        assert!(!can_borrow("let text = \"quoted\";"));
        assert!(!can_borrow("let x = 1; // note"));
        assert!(!can_borrow("let x = /* inline */ 1;"));
    }
}
