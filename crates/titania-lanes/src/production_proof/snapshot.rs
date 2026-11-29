use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStrExt as _, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

use rustix::fs::{Dir, DirEntry};

use crate::proof_registry::{self, PROOF_OBLIGATIONS_PATH, PROOF_SOURCE_ROOT};

use super::{ProofError, files};

pub(super) const RECEIPT: &str = "verification/verus/receipt_schema.rs";
const LOCK_PATH: &str = ".titania/production-proof.lock";
const LOCK: &str = include_str!("../../../../.titania/production-proof.lock");
const SOURCE_LIMIT: u64 = 1024 * 1024;
const TOOL_LIMIT: u64 = 64 * 1024 * 1024;
const PROOF_DIR_ENTRY_LIMIT: usize = 64;
const FIXED: &[&str] = &[
    LOCK_PATH,
    PROOF_OBLIGATIONS_PATH,
    ".moon/tasks/all.yml",
    ".titania/profiles/strict-ai/policy.toml",
    ".titania/profiles/strict-ai/exceptions.toml",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/config.toml",
    "rust-toolchain.toml",
    "crates/titania-core/Cargo.toml",
    "crates/titania-core/src/lib.rs",
    "crates/titania-core/src/receipt.rs",
    "crates/titania-core/src/receipt/schema.rs",
    "crates/titania-core/src/receipt/serde_support.rs",
];

pub(super) type Manifest = BTreeMap<PathBuf, String>;

fn proof_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs") || ext.eq_ignore_ascii_case("vr"))
}

fn canonical_registered(path: &str) -> bool {
    path.strip_prefix("verification/verus/").is_some_and(|name| {
        !name.contains(['/', '\\', '\0'])
            && matches!(
                Path::new(name).extension().and_then(std::ffi::OsStr::to_str),
                Some("rs" | "vr")
            )
    })
}

fn validate_registry(bytes: &[u8]) -> Result<(), ProofError> {
    if bytes.split(|byte| *byte == b'\n').take(129).count() > 128 {
        return Err(ProofError::Limit(PROOF_OBLIGATIONS_PATH.into()));
    }
    let registry = proof_registry::parse_registry(std::str::from_utf8(bytes)?)?;
    if registry.version != 1 {
        return Err(ProofError::RegistryVersion(registry.version));
    }
    if let Some(entry) = registry.targets.iter().find(|entry| !canonical_registered(&entry.path)) {
        return Err(ProofError::RegistryPath(entry.path.clone()));
    }
    Ok(())
}

fn candidates(directory: &OwnedFd) -> Result<BTreeSet<PathBuf>, ProofError> {
    Dir::read_from(directory)?
        .take(PROOF_DIR_ENTRY_LIMIT)
        .enumerate()
        .try_fold(BTreeSet::new(), collect_candidate)
}

fn collect_candidate(
    mut paths: BTreeSet<PathBuf>,
    (index, entry): (usize, Result<DirEntry, rustix::io::Errno>),
) -> Result<BTreeSet<PathBuf>, ProofError> {
    if index == PROOF_DIR_ENTRY_LIMIT.saturating_sub(1) {
        return Err(ProofError::Limit(PROOF_SOURCE_ROOT.into()));
    }
    let entry = entry?;
    let name = Path::new(std::ffi::OsStr::from_bytes(entry.file_name().to_bytes()));
    if proof_extension(name) {
        let _new_entry = paths.insert(name.into());
    }
    Ok(paths)
}

pub(super) fn source(root: &OwnedFd, dest: Option<&Path>) -> Result<Manifest, ProofError> {
    let lock = files::read(root, Path::new(LOCK_PATH), SOURCE_LIMIT)?;
    if lock != LOCK.as_bytes() {
        return Err(ProofError::Pin(LOCK_PATH.into()));
    }
    let registration = Path::new(PROOF_OBLIGATIONS_PATH);
    validate_registry(&files::read(root, registration, SOURCE_LIMIT)?)?;
    let fixed = FIXED.iter().map(|name| capture(root, Path::new(name), Path::new(name), dest));
    let captured = fixed.collect::<Result<Manifest, ProofError>>()?;
    capture_proofs(root, dest, captured)
}

fn capture(
    root: &OwnedFd,
    relative: &Path,
    key: &Path,
    dest: Option<&Path>,
) -> Result<(PathBuf, String), ProofError> {
    let digest =
        files::capture(root, relative, files::destination(dest, key, false)?, SOURCE_LIMIT)?;
    Ok((key.into(), digest))
}

fn capture_proofs(
    root: &OwnedFd,
    dest: Option<&Path>,
    mut captured: Manifest,
) -> Result<Manifest, ProofError> {
    let proof_dir = Path::new(PROOF_SOURCE_ROOT);
    let directory = files::directory(root, proof_dir)?;
    let names = candidates(&directory)?;
    names.iter().try_for_each(|name| {
        let (path, hash) = capture(&directory, name, &proof_dir.join(name), dest)?;
        let _prior = captured.insert(path, hash);
        Ok::<(), ProofError>(())
    })?;
    let current = files::directory(root, proof_dir)?;
    let captured_dir = File::from(directory).metadata()?;
    let live_dir = File::from(current.try_clone()?).metadata()?;
    if (captured_dir.dev(), captured_dir.ino()) != (live_dir.dev(), live_dir.ino())
        || names != candidates(&current)?
    {
        return Err(ProofError::Drift);
    }
    Ok(captured)
}

pub(super) fn audit_and_pin(path: &Path, source: &Manifest) -> Result<(), ProofError> {
    let lock = std::fs::read(path.join(LOCK_PATH))?;
    if lock != LOCK.as_bytes() {
        return Err(ProofError::Pin(LOCK_PATH.into()));
    }
    let registry = std::fs::read(path.join(PROOF_OBLIGATIONS_PATH))?;
    validate_registry(&registry)?;
    let audit = proof_registry::audit_workspace(path)?;
    if !audit.is_clean() {
        return Err(ProofError::Inventory(
            audit.failures().iter().map(ToString::to_string).collect::<Vec<_>>().join("; "),
        ));
    }
    let expected = [
        RECEIPT,
        "crates/titania-core/Cargo.toml",
        "crates/titania-core/src/lib.rs",
        "crates/titania-core/src/receipt.rs",
        "crates/titania-core/src/receipt/schema.rs",
        "crates/titania-core/src/receipt/serde_support.rs",
    ];
    pins("source", &expected)?.into_iter().try_for_each(|(name, digest)| {
        match_pin(name, digest, source.get(Path::new(name)).map(String::as_str))
    })
}

fn match_pin(name: &str, pinned: &str, captured: Option<&str>) -> Result<(), ProofError> {
    if captured == Some(pinned) { Ok(()) } else { Err(ProofError::Pin(name.into())) }
}

fn entries(section: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    LOCK.lines().filter_map(move |line| {
        let (kind, fields) = line.split_once(' ')?;
        (kind == section).then_some(fields)?.split_once(' ')
    })
}

fn pins(
    section: &'static str,
    required: &[&str],
) -> Result<BTreeMap<&'static str, &'static str>, ProofError> {
    let (count, pins) =
        entries(section).fold((0_usize, BTreeMap::new()), |(count, mut pins), (hash, path)| {
            let _prior = pins.insert(path, hash);
            (count.saturating_add(1), pins)
        });
    if count != required.len()
        || pins.len() != required.len()
        || !required.iter().all(|name| pins.get(name).copied().is_some_and(valid_digest))
    {
        return Err(ProofError::Pin(LOCK_PATH.into()));
    }
    Ok(pins)
}

fn valid_digest(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn tool(root: &OwnedFd, dest: Option<&Path>) -> Result<Manifest, ProofError> {
    let expected = [
        "verus",
        "rust_verify",
        "z3",
        "verus-root",
        "version.json",
        "libverus_builtin.rlib",
        "libverus_builtin_macros.so",
        "libverus_state_machines_macros.so",
        "libvstd.rlib",
        "vstd.vir",
    ];
    pins("tool", &expected)?
        .into_iter()
        .map(|(name, pinned)| capture_tool(root, dest, name, pinned))
        .collect()
}

fn capture_tool(
    root: &OwnedFd,
    dest: Option<&Path>,
    name: &str,
    pinned: &str,
) -> Result<(PathBuf, String), ProofError> {
    let path = Path::new(name);
    let executable = matches!(name, "verus" | "rust_verify" | "z3");
    let hash = files::capture(root, path, files::destination(dest, path, executable)?, TOOL_LIMIT)?;
    match_pin(name, pinned, Some(&hash))?;
    Ok((path.into(), hash))
}
