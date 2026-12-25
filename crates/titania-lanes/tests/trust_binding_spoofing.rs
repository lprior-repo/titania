use titania_lanes::{
    LaneReport,
    trust_binding::{
        AuditInputs, BindingVerdict, BlockReason, Obligation, TrustMarker, VerifierEvidence,
        Waiver, audit_all, scan_proof_content,
    },
};

const PROOF_PATH: &str = "verification/verus/receipt_schema.rs";
const REVISION: &str = "rev-1";
const BINDING: &str =
    "#[path = \"../../crates/titania-core/src/receipt/schema.rs\"]\nmod production;\n";
const CALL: &str = "fn check(v: u32) -> bool { production::is_supported(v) }\n";

fn evidence(revision: &str, exit_code: i32) -> VerifierEvidence {
    VerifierEvidence::new("OB-1", "verus", "0.1", revision, exit_code)
}

fn verdict(content: &str, evidences: &[VerifierEvidence], waivers: &[Waiver]) -> BindingVerdict {
    let obligation = Obligation::new(
        "OB-1",
        "crates/titania-core/src/receipt/schema.rs",
        "receipt::is_supported",
        PROOF_PATH,
    );
    let inputs = AuditInputs {
        obligations: &[obligation],
        files: &[scan_proof_content(PROOF_PATH, content)],
        evidences,
        waivers,
        current_revision: REVISION,
    };
    let results = audit_all(&inputs, &mut LaneReport::new()).expect("audit runs");
    results.first().expect("one result").verdict().clone()
}

fn assert_blocked(content: &str, reason: BlockReason) {
    assert_eq!(
        verdict(content, &[evidence(REVISION, 0)], &[]),
        BindingVerdict::Blocked { reason },
        "{content}"
    );
}

fn assert_verified(content: &str) {
    assert!(
        verdict(content, &[evidence(REVISION, 0)], &[]).is_verified_production(),
        "{content}: {:?}",
        verdict(content, &[evidence(REVISION, 0)], &[])
    );
}

#[test]
fn respelled_trust_markers_still_block() {
    for marker in [
        "proof fn p() { assume (false); }",
        "proof fn p() { assume\n(false); }",
        "proof fn p() { r#assume(false); }",
        "proof fn p() { vstd::prelude::assume_(false); }",
        "use vstd::prelude::assume as check_fact;",
        "#[ trusted ]\nfn p() {}",
        "#[flux_rs :: trusted]\nfn p() {}",
        "#[cfg_attr(flux, trusted)]\nfn p() {}",
        "#[verifier :: external_body]\nfn p() {}",
    ] {
        assert_blocked(
            &format!("{BINDING}verus! {{\n{CALL}{marker}\n}}\n"),
            BlockReason::UnapprovedTrust,
        );
    }
}

#[test]
fn marker_words_in_strings_and_other_names_are_not_markers() {
    assert_verified(&format!(
        "{BINDING}{CALL}fn note(trusted: u32) -> &'static str {{ let _ = [1, trusted]; \"assume(false) admit\" }}\nfn assumed_admitted() {{}}\n"
    ));
}

#[test]
fn marker_lines_name_the_marker_line() {
    let file =
        scan_proof_content(PROOF_PATH, "fn a() {}\n\nproof fn p() {\n    assume\n(false);\n}\n");
    assert_eq!(file.signals().marker_lines(TrustMarker::Assume), &[4]);
}

#[test]
fn a_string_or_another_symbol_is_not_a_production_reference() {
    for body in [
        "fn check() { let _ = \"production::is_supported\"; }\n",
        "fn check() { production::unrelated(); }\n",
    ] {
        assert_blocked(&format!("{BINDING}{body}"), BlockReason::VacuousProof);
    }
}

#[test]
fn imported_production_symbols_count_as_references() {
    for import in [
        "use production::is_supported;\n",
        "use production::{other, is_supported};\n",
        "use production::*;\n",
        "pub assume_specification[ production::is_supported ](v: u32) -> bool;\n",
    ] {
        let waiver = Waiver::new("OB-1", TrustMarker::AssumeSpecification, "lewis", "reviewed");
        let found = verdict(&format!("{BINDING}{import}"), &[], &[waiver]);
        assert!(matches!(found, BindingVerdict::SourceLinked { .. }), "{import}: {found:?}");
    }
}

#[test]
fn the_production_module_must_load_the_exact_production_file() {
    let real = "../../crates/titania-core/src/receipt/schema.rs";
    for module in [
        format!("#[path = \"{real}\"]\nmod decoy;\n#[path = \"fake.rs\"]\nmod production;\n"),
        format!("#[path = \"fake.rs\"]\n#[path = \"{real}\"]\nmod production;\n"),
        format!("#[path = \"{real}.fake.rs\"]\nmod production;\n"),
        format!("#[path = \"fake/crates/titania-core/src/receipt/schema.rs\"]\nmod production;\n"),
        format!("#[path = \"../../../../../{real}\"]\nmod production;\n"),
        format!("#[path = \"{real}\"]\nmod production {{ pub fn is_supported(_: u32) {{}} }}\n"),
        format!("mod nested {{\n#[path = \"{real}\"]\nmod production;\n}}\n"),
        format!(
            "#[cfg_attr(feature = \"a\", path = \"fake.rs\")]\n#[path = \"{real}\"]\nmod production;\n"
        ),
        "mod production { pub fn is_supported(_: u32) {} }\n".to_owned(),
        "verus! { mod production { pub fn is_supported(_: u32) {} } }\n".to_owned(),
        "const REAL: &str = \"schema.rs\"; #[path = \"fake.rs\"] mod production;\n".to_owned(),
    ] {
        assert_blocked(&format!("{module}{CALL}"), BlockReason::MissingBinding);
    }
}

#[test]
fn honest_bindings_in_other_spellings_verify() {
    let real = "../../crates/titania-core/src/receipt/schema.rs";
    for module in [
        BINDING.to_owned(),
        format!("#[path = \"helper.rs\"]\nmod helper;\n{BINDING}"),
        format!("#[path\n  =\n  \"{real}\"]\n/* bound */\n#[cfg(all())]\nmod production;\n"),
        "#[path = \".././../crates/titania-core/src/receipt/schema.rs\"]\nmod production;\n"
            .to_owned(),
    ] {
        assert_verified(&format!("{module}{CALL}"));
    }
}

#[test]
fn a_passing_record_does_not_hide_a_failed_or_stale_one() {
    let content = format!("{BINDING}{CALL}");
    for (other, reason) in [
        (evidence(REVISION, 1), BlockReason::MissingEvidence),
        (evidence("rev-0", 0), BlockReason::MirrorDrift),
    ] {
        let records = [evidence(REVISION, 0), other];
        assert_eq!(verdict(&content, &records, &[]), BindingVerdict::Blocked { reason });
    }
    let repeated = [evidence(REVISION, 0), evidence(REVISION, 0)];
    assert!(verdict(&content, &repeated, &[]).is_verified_production());
}

#[test]
fn a_blank_waiver_is_not_explicit() {
    assert!(!Waiver::new("OB-1", TrustMarker::Assume, " \t", "reviewed").is_explicit());
    assert!(!Waiver::new("OB-1", TrustMarker::Assume, "lewis", "\n ").is_explicit());
    assert!(Waiver::new("OB-1", TrustMarker::Assume, "lewis", "reviewed").is_explicit());
}
