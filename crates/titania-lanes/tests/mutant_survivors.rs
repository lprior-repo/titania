use std::time::Duration;

use titania_lanes::{
    CommandBudget,
    proof_registry::parse_registry,
    trust_binding::{BindingVerdict, BlockReason, scan_proof_content},
};

#[test]
fn default_budget_allows_one_mebibyte_per_stream() {
    let budget = CommandBudget::default();
    assert_eq!(budget.timeout, Duration::from_secs(600));
    assert_eq!(budget.max_stdout, 1_048_576);
    assert_eq!(budget.max_stderr, 1_048_576);
}

#[test]
fn a_smoke_path_alone_marks_the_file_as_smoke() {
    let scanned = scan_proof_content("verification/verus/formal_setup_smoke.rs", "fn main() {}\n");
    assert!(scanned.signals().is_smoke());
    let plain = scan_proof_content("verification/verus/receipt_schema.rs", "fn main() {}\n");
    assert!(!plain.signals().is_smoke());
}

#[test]
fn proof_functions_are_counted() {
    let content = "proof fn first() {}\nproof fn second() {}\nfn helper() {}\n";
    let scanned = scan_proof_content("verification/verus/receipt_schema.rs", content);
    assert_eq!(scanned.signals().proof_fn_count(), 2);
}

#[test]
fn only_blocked_verdicts_are_blocked() {
    assert!(BindingVerdict::Blocked { reason: BlockReason::SmokeOnly }.is_blocked());
    assert!(!BindingVerdict::SourceLinked { waived_markers: Vec::new() }.is_blocked());
    assert!(!BindingVerdict::SourceLinked { waived_markers: Vec::new() }.is_verified_production());
    assert!(!BindingVerdict::Blocked { reason: BlockReason::SmokeOnly }.is_verified_production());
}

#[test]
fn registry_version_zero_is_rejected() {
    let content = "version: 0\ntargets:\n  - path: verification/verus/receipt_schema.rs\n    authority: production\n";
    assert!(parse_registry(content).is_err());
}

#[test]
fn registry_entry_takes_one_authority_only() {
    let content = "version: 1\ntargets:\n  - path: verification/verus/receipt_schema.rs\n    authority: production\n    authority: smoke-fixture\n";
    assert!(parse_registry(content).is_err());
}

#[test]
fn trust_markers_have_stable_names() {
    let names: Vec<&str> = titania_lanes::trust_binding::TrustMarker::all()
        .iter()
        .map(|marker| marker.name())
        .collect();
    assert_eq!(names, ["assume_specification", "assume", "external_body", "admit", "trusted"]);
}

#[test]
fn only_comment_lines_are_non_code() {
    let mut state = titania_lanes::SourceLineState::default();
    let code = titania_lanes::SourceLine::parse("let x = 1;", &mut state);
    assert!(!code.is_non_code());
    let comment = titania_lanes::SourceLine::parse("// note", &mut state);
    assert!(comment.is_non_code());
}

#[test]
fn only_a_library_load_has_a_library_path() {
    use titania_lanes::dylint_lane::{DylintLibrarySource, DylintLoad};
    let path = std::path::PathBuf::from("/tmp/libtitania_dylint.so");
    let load = DylintLoad::LibraryPath { source: DylintLibrarySource::Env, path: path.clone() };
    assert_eq!(load.lib_path(), Some(path.as_path()));
    assert_eq!(DylintLoad::Metadata.lib_path(), None);
}
