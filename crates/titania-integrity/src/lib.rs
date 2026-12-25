#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![deny(clippy::indexing_slicing)]
#![deny(clippy::arithmetic_side_effects)]

pub mod cfg_hiding;
pub mod existing_tests;
pub mod hardcoded;
pub mod hidden_source;
pub mod manifest;
pub mod new_tests;
pub mod proofs;
pub mod protected;
pub mod rule;
pub mod source;
pub mod token_walk;

pub use rule::{Rule, Violation};

type FileCheck = fn(&Change<'_>) -> Vec<Violation>;

const FILE_CHECKS: &[FileCheck] = &[
    protected::review,
    manifest::review,
    existing_tests::review,
    new_tests::review,
    proofs::review,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change<'a> {
    pub path: &'a str,
    pub before: Option<&'a str>,
    pub after: Option<&'a str>,
}

#[must_use]
pub fn scan_file(path: &str, source: &str) -> Vec<Violation> {
    if source::is_fixture(path) {
        return Vec::new();
    }
    let change = Change { path, before: None, after: Some(source) };
    [cfg_hiding::review(&change), hidden_source::review(&change)].concat()
}

#[must_use]
pub fn review(changes: &[Change<'_>], unchanged: &[Change<'_>]) -> Vec<Violation> {
    changes
        .iter()
        .flat_map(|change| FILE_CHECKS.iter().flat_map(|check| check(change)))
        .chain(hardcoded::review(&[changes, unchanged].concat()))
        .collect()
}
