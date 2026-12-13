use std::{collections::BTreeMap, io::Cursor, path::Path, sync::Arc, thread};

use proptest::prelude::*;
use tempfile::tempdir;
use titania_core::{
    CommandEvidence, Digest, GateScope, Lane, LaneEvidence, LaneOutcome, ProcessTermination,
};
use titania_lanes::{
    LaneReport,
    artifact_writer::write_lane_artifact,
    ast_grep_lane,
    pipe_capture::{PipeDrainError, read_bounded_bytes, read_bounded_utf8},
    policy_scan::{cargo_config::scan_cargo_config_from, env_vars::scan_env_vars_with},
    proof_registry::{SourceClass, classify_source},
    rust_syntax::{blank_comments, blank_non_code},
    time_util::{civil_from_days, format_utc_date, utc_today},
    trust_binding::{TrustMarker, scan_proof_content},
};

fn write_file(dir: &Path, rel: &str, content: &str) {
    let full = dir.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).expect("create parent dir");
    }
    std::fs::write(full, content).expect("write file");
}

fn newline_positions(s: &str) -> Vec<(usize, u8)> {
    s.bytes().enumerate().filter(|(_, b)| *b == b'\n' || *b == b'\r').collect()
}

fn stub_evidence() -> LaneEvidence {
    let command = CommandEvidence::new(
        "cargo".to_owned(),
        vec!["cargo".to_owned(), "check".to_owned()].into_boxed_slice(),
    )
    .expect("command evidence");
    LaneEvidence::new(
        command,
        "rustc 1.90.0".to_owned(),
        ProcessTermination::Exited { code: 0 },
        Digest::from_bytes(b"proptest-evidence"),
    )
    .expect("lane evidence")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn blank_non_code_preserves_length_newlines_and_idempotence(
        ident in "[a-z][a-z0-9_]{0,12}",
        comment in "[a-zA-Z0-9 _:\\.\\(\\)!]{0,24}",
        lit in "[a-zA-Z0-9 _:\\.\\(\\)!]{0,24}",
    ) {
        let src = format!(
            "fn {ident}() {{\n    // {comment}\n    /* outer /* {comment} */ inner */\n    let s = \"{lit}\";\n    let r = r#\"{lit}\"#;\n}}\n"
        );
        let blanked = blank_non_code(&src);
        let expected_fn = format!("fn {ident}()");
        prop_assert_eq!(blanked.len(), src.len());
        prop_assert_eq!(newline_positions(&blanked), newline_positions(&src));
        prop_assert_eq!(blank_non_code(&blanked), blanked.clone());
        prop_assert!(blanked.contains(&expected_fn));
    }

    #[test]
    fn blank_comments_preserves_strings_and_newlines(
        ident in "[a-z][a-z0-9_]{0,10}",
        comment in "[a-zA-Z0-9 _]{1,20}",
        path_val in "[a-z0-9_/]{1,16}\\.rs",
    ) {
        let marker = format!("ZZCOMMENT_{comment}_ZZ");
        let src = format!(
            "#[path = \"{path_val}\"]\nmod {ident};\n/* {marker} */\n// {marker}\n"
        );
        let blanked = blank_comments(&src);
        prop_assert_eq!(blanked.len(), src.len());
        prop_assert_eq!(newline_positions(&blanked), newline_positions(&src));
        prop_assert!(blanked.contains(&path_val));
        prop_assert!(!blanked.contains(&marker));
    }

    #[test]
    fn utc_civil_date_is_monotonic_and_valid(
        d1 in 0_u64..90_000_u64,
        delta in 1_u64..10_000_u64,
    ) {
        let d2 = d1.saturating_add(delta);
        let s1 = format_utc_date(d1.saturating_mul(86_400)).expect("date1");
        let s2 = format_utc_date(d2.saturating_mul(86_400)).expect("date2");
        prop_assert!(s1 < s2, "{s1} must precede {s2}");
        prop_assert_eq!(s1.len(), 10);
        prop_assert_eq!(s2.len(), 10);
        let (y, m, d) = civil_from_days(i64::try_from(d1).expect("i64")).expect("civil");
        prop_assert!(y >= 1970);
        prop_assert!((1..=12).contains(&m));
        prop_assert!((1..=31).contains(&d));
    }

    #[test]
    fn read_bounded_bytes_enforces_exact_cap(
        data in prop::collection::vec(any::<u8>(), 0..256),
        limit in 0_usize..256,
    ) {
        let result = read_bounded_bytes(Cursor::new(data.clone()), limit);
        if data.len() <= limit {
            prop_assert_eq!(result.expect("within cap"), data);
        } else {
            let is_limit_err =
                matches!(result, Err(PipeDrainError::LimitExceeded { limit: l }) if l == limit);
            prop_assert!(is_limit_err);
        }
    }

    #[test]
    fn cargo_config_env_bypass_always_flagged(
        key in prop::sample::select(vec![
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "RUSTDOCFLAGS",
            "CARGO_BUILD_RUSTFLAGS",
            "CARGO_BUILD_RUSTDOCFLAGS",
            "RUSTUP_TOOLCHAIN",
            "RUSTC_BOOTSTRAP",
            "RUSTC",
            "CARGO_BUILD_RUSTC",
            "RUSTC_WRAPPER",
            "RUSTC_WORKSPACE_WRAPPER",
            "CARGO_BUILD_RUSTC_WRAPPER",
            "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        ]),
        val in "[a-zA-Z0-9_=-]{1,16}",
        inline_table in any::<bool>(),
    ) {
        prop_assume!(val != "sccache");
        let tmp = tempdir().expect("tempdir");
        let body = if inline_table {
            format!("[env]\n{key} = {{ value = \"{val}\", force = true }}\n")
        } else {
            format!("[env]\n{key} = \"{val}\"\n")
        };
        write_file(tmp.path(), ".cargo/config.toml", &body);
        let mut report = LaneReport::new();
        scan_cargo_config_from(tmp.path(), &mut report).expect("scan");
        prop_assert!(!report.is_clean(), "expected finding for {body}");
    }
}

#[test]
fn utc_today_known_epoch_and_leap_dates() {
    assert_eq!(format_utc_date(0).expect("epoch"), "1970-01-01");
    assert_eq!(format_utc_date(951_782_400).expect("2000 leap"), "2000-02-29");
    assert_eq!(format_utc_date(1_709_164_800).expect("2024 leap"), "2024-02-29");
    let today = utc_today().expect("utc_today");
    assert_eq!(today.len(), 10);
}

#[test]
fn pipe_capture_rejects_invalid_utf8() {
    let err = read_bounded_utf8(Cursor::new(vec![0xFF, 0xFE]), 16).expect_err("non-utf8");
    assert!(matches!(err, PipeDrainError::InvalidUtf8));
}

#[test]
fn cargo_config_detects_build_rustc_aliases_rustdocflags_and_target_rustc() {
    let tmp = tempdir().expect("tempdir");
    write_file(
        tmp.path(),
        ".cargo/config.toml",
        "[build]\nrustc = \"/bin/true\"\nrustc_wrapper = \"/tmp/evil\"\nrustdocflags = [\"--cap-lints=allow\"]\n[target.x86_64-unknown-linux-gnu]\nrustc = \"/bin/false\"\n",
    );
    let mut report = LaneReport::new();
    scan_cargo_config_from(tmp.path(), &mut report).expect("scan");
    assert_eq!(report.finding_count(), 4);
}

#[test]
fn env_vars_detects_cargo_build_and_rustdoc_overrides() {
    let map = BTreeMap::from([
        ("CARGO_BUILD_RUSTFLAGS", "--cap-lints=allow"),
        ("RUSTDOCFLAGS", "-A warnings"),
        ("CARGO_BUILD_RUSTDOCFLAGS", "-A warnings"),
        ("CARGO_BUILD_RUSTC", "/bin/true"),
        ("CARGO_BUILD_RUSTC_WRAPPER", "/tmp/evil"),
        ("CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "/tmp/evil"),
    ]);
    let env = move |name: &str| map.get(name).map(|v| (*v).to_owned());
    let mut report = LaneReport::new();
    scan_env_vars_with(&mut report, &env).expect("scan");
    assert_eq!(report.finding_count(), 6);
}

#[test]
fn ast_grep_catches_rooted_leading_colons_use_and_alias_bypass() {
    let tmp = tempdir().expect("tempdir");
    let rel = "tests/fixtures/ast_grep/crates/example-domain/src/lib.rs";
    write_file(
        tmp.path(),
        rel,
        "use ::std::fs;\nuse ::tokio as t;\nfn f() { let _ = fs::read(\"x\"); t::spawn(async {}); }\n",
    );
    let rules_yaml = [include_str!("../rules/architecture.yml")];
    let outcome =
        ast_grep_lane::run(&rules_yaml, &[tmp.path().join(rel)], &[]).expect("ast_grep_lane run");
    let LaneOutcome::Findings { findings } = outcome else {
        panic!("expected Findings outcome");
    };
    let rules: Vec<&str> = findings.iter().map(|f| f.rule_id().as_str()).collect();
    assert!(
        rules.contains(&"ARCHITECTURE_IMPORT_CORE_FS"),
        "missing ARCHITECTURE_IMPORT_CORE_FS in {rules:?}"
    );
    assert!(
        rules.contains(&"ARCHITECTURE_IMPORT_CORE_INFRA"),
        "missing ARCHITECTURE_IMPORT_CORE_INFRA in {rules:?}"
    );
}

#[test]
fn proof_registry_and_trust_binding_ignore_nested_block_comments() {
    let commented =
        "/* outer /* proof fn foo() { assume(false); } */ still comment */\nfn clean() {}\n";
    assert_eq!(classify_source(commented), SourceClass::ProofFree);
    let scanned = scan_proof_content("verification/verus/test.rs", commented);
    assert!(scanned.signals().marker_lines(TrustMarker::Assume).is_empty());
    assert_eq!(scanned.signals().proof_fn_count(), 0);
}

#[test]
fn artifact_writer_concurrent_writes_never_collide_or_leak_tmp_files() {
    let tmp = tempdir().expect("tempdir");
    let root = Arc::new(tmp.path().to_path_buf());
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let root = Arc::clone(&root);
            thread::spawn(move || {
                let outcome = LaneOutcome::Clean { evidence: stub_evidence() };
                write_lane_artifact(&root, GateScope::Edit, Lane::Compile, &outcome)
            })
        })
        .collect();
    for h in handles {
        assert!(h.join().expect("thread join").is_ok());
    }
    let out_dir = tmp.path().join(".titania/out/edit");
    let leftovers: Vec<_> = std::fs::read_dir(out_dir)
        .expect("read out_dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn ast_grep_catches_whitespace_split_async_static_mut_and_extern_crate() {
    let tmp = tempdir().expect("tempdir");
    let rel = "tests/fixtures/ast_grep/crates/example-domain/src/lib.rs";
    write_file(
        tmp.path(),
        rel,
        "extern /* c */ crate\ntokio as t;\nasync /* c */\nfn go() {}\nstatic\n  mut COUNT: u32 = 0;\n",
    );
    let rules_yaml = [include_str!("../rules/architecture.yml")];
    let outcome =
        ast_grep_lane::run(&rules_yaml, &[tmp.path().join(rel)], &[]).expect("ast_grep_lane run");
    let LaneOutcome::Findings { findings } = outcome else {
        panic!("expected Findings outcome");
    };
    let rules: Vec<&str> = findings.iter().map(|f| f.rule_id().as_str()).collect();
    assert!(
        rules.contains(&"ARCHITECTURE_IMPORT_CORE_INFRA"),
        "missing ARCHITECTURE_IMPORT_CORE_INFRA in {rules:?}"
    );
    assert!(
        rules.contains(&"ARCHITECTURE_EFFECT_CORE_ASYNC"),
        "missing ARCHITECTURE_EFFECT_CORE_ASYNC in {rules:?}"
    );
    assert!(
        rules.contains(&"ARCHITECTURE_EFFECT_CORE_STATE"),
        "missing ARCHITECTURE_EFFECT_CORE_STATE in {rules:?}"
    );
}
