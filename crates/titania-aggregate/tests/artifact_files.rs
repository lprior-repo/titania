#![cfg(unix)]

use std::{fs, os::unix::fs::symlink, path::PathBuf};

use tempfile::TempDir;
use titania_aggregate::{ReaderError, read_lane_artifacts};
use titania_core::{GateScope, Lane, LaneOutcome};

const SKIPPED_FMT: &str = "{\"lane\":\"Fmt\",\"outcome\":{\"Skipped\":\"NotApplicable\"}}";

fn edit_dir() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".titania/out/edit");
    fs::create_dir_all(&dir).expect("artifact dir");
    (tmp, dir)
}

fn refusal(tmp: &TempDir) -> (Lane, String) {
    match read_lane_artifacts(tmp.path(), GateScope::Edit) {
        Err(ReaderError::InputError { lane, cause }) => (lane, cause),
        other => panic!("expected InputError, got {other:?}"),
    }
}

#[test]
fn a_symlinked_artifact_is_refused() {
    let (tmp, dir) = edit_dir();
    let elsewhere = tmp.path().join("elsewhere");
    fs::write(&elsewhere, SKIPPED_FMT).expect("target");
    symlink(&elsewhere, dir.join("fmt.json")).expect("link");
    assert_eq!(
        refusal(&tmp),
        (Lane::Fmt, "IO error reading artifact: not a regular file".to_owned())
    );
}

#[test]
fn a_broken_artifact_symlink_is_refused() {
    let (tmp, dir) = edit_dir();
    symlink(tmp.path().join("missing"), dir.join("dylint.json")).expect("link");
    assert_eq!(refusal(&tmp).0, Lane::Dylint);
}

#[test]
fn a_socket_in_place_of_an_artifact_is_refused() {
    let (tmp, dir) = edit_dir();
    let _listener = std::os::unix::net::UnixListener::bind(dir.join("fmt.json")).expect("socket");
    assert_eq!(refusal(&tmp).0, Lane::Fmt);
}

#[test]
fn an_oversized_artifact_is_refused() {
    let (tmp, dir) = edit_dir();
    let file = fs::File::create(dir.join("fmt.json")).expect("file");
    file.set_len(64 * 1024 * 1024 + 1).expect("sparse file");
    assert_eq!(
        refusal(&tmp),
        (Lane::Fmt, "IO error reading artifact: larger than 67108864 bytes".to_owned())
    );
}

#[test]
fn a_regular_artifact_is_still_read() {
    let (tmp, dir) = edit_dir();
    fs::write(dir.join("fmt.json"), SKIPPED_FMT).expect("artifact");
    let records = read_lane_artifacts(tmp.path(), GateScope::Edit).expect("records");
    assert_eq!(records.len(), GateScope::Edit.lanes().len());
    assert!(matches!(records[0], (Lane::Fmt, LaneOutcome::Skipped { .. })));
}
