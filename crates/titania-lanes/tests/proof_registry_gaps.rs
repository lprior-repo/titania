use std::{fs, os::unix::fs::symlink, path::Path};

use tempfile::{TempDir, tempdir};
use titania_lanes::proof_registry::{AuditFailure, audit_workspace};

const PROOF: &str = "proof fn hidden()\n    ensures\n        3 == 3,\n{\n}\n";

fn write(root: &Path, name: &str, content: impl AsRef<[u8]>) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
    fs::write(path, content).expect("write file");
}

fn registered_workspace() -> TempDir {
    let dir = tempdir().expect("tempdir");
    write(
        dir.path(),
        "contracts/proof_obligations.yaml",
        "version: 1\ntargets:\n  - path: verification/verus/receipt_schema.rs\n    authority: production\n",
    );
    write(dir.path(), "verification/verus/receipt_schema.rs", PROOF);
    dir
}

fn failures(root: &Path) -> Vec<AuditFailure> {
    audit_workspace(root).expect("audit runs").failures().to_vec()
}

fn needs_disposition(name: &str) -> Vec<AuditFailure> {
    vec![AuditFailure::UnregisteredProductionProof { path: format!("verification/verus/{name}") }]
}

#[test]
fn a_smoke_comment_does_not_hide_an_unregistered_proof() {
    let dir = registered_workspace();
    write(dir.path(), "verification/verus/ledger.rs", format!("// fixture-smoke\n{PROOF}"));
    assert_eq!(failures(dir.path()), needs_disposition("ledger.rs"));
}

#[test]
fn an_unreadable_unregistered_file_needs_disposition() {
    let dir = registered_workspace();
    write(dir.path(), "verification/verus/ledger.rs", [b"// \xff\n", PROOF.as_bytes()].concat());
    assert_eq!(failures(dir.path()), needs_disposition("ledger.rs"));
}

#[test]
fn a_filled_proof_folder_needs_disposition() {
    let dir = registered_workspace();
    write(dir.path(), "verification/verus/nested/ledger.rs", PROOF);
    assert_eq!(failures(dir.path()), needs_disposition("nested"));
}

#[test]
fn symlinked_proofs_and_folders_need_disposition() {
    for (target, link) in [("elsewhere/ledger.rs", "ledger.rs"), ("elsewhere", "folder")] {
        let dir = registered_workspace();
        write(dir.path(), "elsewhere/ledger.rs", PROOF);
        symlink(dir.path().join(target), dir.path().join("verification/verus").join(link))
            .expect("symlink");
        assert_eq!(failures(dir.path()), needs_disposition(link));
    }
}

#[test]
fn a_registered_proof_must_be_the_file_itself() {
    let receipt = "verification/verus/receipt_schema.rs";
    let dir = registered_workspace();
    write(dir.path(), "elsewhere/ledger.rs", PROOF);
    fs::remove_file(dir.path().join(receipt)).expect("remove");
    symlink(dir.path().join("elsewhere/ledger.rs"), dir.path().join(receipt)).expect("symlink");
    assert_eq!(
        failures(dir.path()),
        vec![AuditFailure::RegisteredUnreadable { obligation: receipt.to_owned() }]
    );
}

#[test]
fn registered_paths_may_not_climb_out_of_the_workspace() {
    let dir = registered_workspace();
    let root = dir.path().join("verification");
    write(&root, "verus/receipt_schema.rs", PROOF);
    write(
        &root,
        "contracts/proof_obligations.yaml",
        "version: 1\ntargets:\n  - path: ../outside.rs\n    authority: smoke-fixture\n",
    );
    write(dir.path(), "outside.rs", PROOF);
    fs::create_dir_all(root.join("verification/verus")).expect("proof root");
    assert!(
        failures(&root)
            .contains(&AuditFailure::RegisteredUnreadable { obligation: "../outside.rs".into() })
    );
}

#[test]
fn proof_free_helpers_and_empty_folders_stay_clean() {
    let dir = registered_workspace();
    write(dir.path(), "verification/verus/helper.rs", "fn main() {}\n");
    write(dir.path(), "verification/verus/README.txt", "proof notes\n");
    fs::create_dir(dir.path().join("verification/verus/empty")).expect("empty folder");
    assert_eq!(failures(dir.path()), Vec::new());
}
