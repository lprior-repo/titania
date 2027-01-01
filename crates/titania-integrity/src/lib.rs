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
pub mod tiger;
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
pub fn scan_change(change: &Change<'_>) -> Vec<Violation> {
    let known = change.before.map_or_else(Vec::new, |text| scan_file(change.path, text));
    let mut known = known.into_iter().map(|old| (old.rule, old.message)).collect::<Vec<_>>();
    let found = change.after.map_or_else(Vec::new, |text| scan_file(change.path, text));
    found.into_iter().filter(|new| !take(&mut known, new)).collect()
}

fn take(known: &mut Vec<(Rule, String)>, violation: &Violation) -> bool {
    let same =
        |(rule, message): &(Rule, String)| *rule == violation.rule && *message == violation.message;
    let position = known.iter().position(same);
    position.map(|index| known.swap_remove(index)).is_some()
}

#[must_use]
pub fn review(changes: &[Change<'_>], unchanged: &[Change<'_>]) -> Vec<Violation> {
    changes
        .iter()
        .flat_map(|change| FILE_CHECKS.iter().flat_map(|check| check(change)))
        .chain(hardcoded::review(&[changes, unchanged].concat()))
        .chain(manifest::review_tree(changes, unchanged))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Change, Rule, scan_change};

    const HIDDEN: &str = "#[cfg(not(clippy))]\nfn a() {}\n";

    #[test]
    fn only_new_problems_are_reported() {
        let twice = format!("{HIDDEN}{HIDDEN}");
        let grown = Change { path: "src/lib.rs", before: Some(HIDDEN), after: Some(&twice) };
        assert_eq!(
            scan_change(&grown).iter().map(|v| v.rule).collect::<Vec<_>>(),
            [Rule::HiddenCfg]
        );
        let kept = Change { path: "src/lib.rs", before: Some(HIDDEN), after: Some(HIDDEN) };
        assert!(scan_change(&kept).is_empty());
        let new = Change { path: "src/lib.rs", before: None, after: Some(HIDDEN) };
        assert_eq!(scan_change(&new).len(), 1);
    }
}
