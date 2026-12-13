#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceClass {
    GenuineProof,
    SmokeOnly,
    ProofFree,
}

#[must_use]
pub fn classify_source(content: &str) -> SourceClass {
    if is_smoke_tagged(content) {
        SourceClass::SmokeOnly
    } else if has_proof_token(content) {
        SourceClass::GenuineProof
    } else {
        SourceClass::ProofFree
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSource {
    pub path: String,
    pub production: bool,
}

const SMOKE_MARKER: &str = "fixture-smoke";

const PROOF_TOKENS: &[&str] = &[
    "proof",
    "spec",
    "ensures",
    "requires",
    "invariant",
    "assert",
    "assume_specification",
    "verus",
    "kani",
    "flux",
    "ghost",
    "tracked",
];

const fn is_word_char(next: char) -> bool {
    next.is_ascii_alphanumeric() || next == '_'
}

fn is_proof_word(word: &str) -> bool {
    PROOF_TOKENS.contains(&word)
}

fn is_smoke_tagged(content: &str) -> bool {
    content.contains(SMOKE_MARKER)
}

fn has_proof_token(content: &str) -> bool {
    let code = crate::rust_syntax::blank_non_code(content);
    code.split(|ch: char| !is_word_char(ch)).any(is_proof_word)
}
