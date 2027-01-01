use std::{ffi::OsStr, fs, process::Command};

use titania_core::{Lane, LaneArtifact, LaneFailure, LaneOutcome};

const SELECTOR: &str = "TITANIA_DYLINT_NIGHTLY";
const PIN: &str = "nightly-2026-08-21";

fn assert_rejected(nightly: &OsStr, library: Option<&str>) {
    let sandbox = tempfile::tempdir().expect("create isolated project");
    let root = sandbox.path();
    fs::create_dir(root.join("src")).expect("create source directory");
    fs::write(root.join("src/lib.rs"), "").expect("create library target");
    fs::write(root.join("Cargo.toml"), "[package]\nname = 'selection'\nversion = '0.1.0'\n")
        .expect("create manifest");
    let mut command = Command::new(env!("CARGO_BIN_EXE_titania-check"));
    let _ = command
        .current_dir(root)
        .args(["run-lane", "dylint"])
        .env_clear()
        .env("PATH", root)
        .env("HOME", root)
        .env("CARGO_NET_OFFLINE", "true")
        .env(SELECTOR, nightly);
    if let Some(value) = library {
        let _ = command.env("TITANIA_DYLINT_LIB", value);
    }
    let output = command.output().expect("run titania-check");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "{nightly:?}, {library:?}: {stderr}");
    assert!(stderr.contains(SELECTOR), "{nightly:?}, {library:?}: {stderr}");
    let bytes =
        fs::read(root.join(".titania/out/prepush/dylint.json")).expect("read lane artifact");
    let artifact: LaneArtifact = serde_json::from_slice(&bytes).expect("decode lane artifact");
    assert_eq!(artifact.lane(), Lane::Dylint);
    let outcome = artifact.into_outcome().into_lane_outcome().expect("valid lane outcome");
    let LaneOutcome::Failed { failure: LaneFailure::Infra { reason, .. } } = outcome else {
        panic!("expected infrastructure failure, got {outcome:?}");
    };
    assert!(reason.contains(SELECTOR), "{nightly:?}, {library:?}: {reason}");
}

#[test]
fn rejects_non_exact_nightly_selections() {
    [
        "",
        "nightly",
        "unknown",
        "nightly-2026-08-20",
        "--help",
        " nightly-2026-08-21",
        "nightly-2026-08-21 ",
    ]
    .into_iter()
    .for_each(|value| assert_rejected(OsStr::new(value), None));
}

#[test]
fn rejects_pinned_nightly_with_even_an_empty_library_override() {
    ["", "libtitania_dylint.so"]
        .into_iter()
        .for_each(|value| assert_rejected(OsStr::new(PIN), Some(value)));
}

#[cfg(unix)]
#[test]
fn rejects_non_unicode_nightly_instead_of_using_default() {
    use std::os::unix::ffi::OsStrExt;

    assert_rejected(OsStr::from_bytes(b"nightly-\xff"), None);
}
