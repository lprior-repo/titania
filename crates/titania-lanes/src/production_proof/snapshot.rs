use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStrExt as _, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

use rustix::fs::{Dir, DirEntry, FileType};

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
    if proof_extension(name) || is_irregular(name, entry.file_type()) {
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

fn is_irregular(name: &Path, kind: FileType) -> bool {
    !matches!(kind, FileType::RegularFile | FileType::Unknown)
        && ![Path::new("."), Path::new("..")].contains(&name)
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

#[cfg(test)]
mod tests {
    use super::{
        LOCK_PATH, SOURCE_LIMIT, TOOL_LIMIT, candidates, canonical_registered, match_pin, pins,
        proof_extension, source, valid_digest, validate_registry,
    };
    use crate::production_proof::{ProofError, files};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
    };

    const SOURCE_PINS: [&str; 6] = [
        super::RECEIPT,
        "crates/titania-core/Cargo.toml",
        "crates/titania-core/src/lib.rs",
        "crates/titania-core/src/receipt.rs",
        "crates/titania-core/src/receipt/schema.rs",
        "crates/titania-core/src/receipt/serde_support.rs",
    ];

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("workspace")
    }

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("titania-proof-snapshot-{label}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir(&dir).expect("scratch dir");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("private scratch");
        dir
    }

    #[test]
    fn size_limits_are_one_and_sixty_four_mebibytes() {
        assert_eq!(SOURCE_LIMIT, 1_048_576);
        assert_eq!(TOOL_LIMIT, 67_108_864);
    }

    #[test]
    fn proof_extensions_are_rust_and_verus_in_any_case() {
        assert!(proof_extension(Path::new("a.rs")));
        assert!(proof_extension(Path::new("a.VR")));
        assert!(!proof_extension(Path::new("a.txt")));
        assert!(!proof_extension(Path::new("rs")));
    }

    #[test]
    fn registered_proofs_sit_directly_in_the_verus_directory() {
        assert!(canonical_registered("verification/verus/a.rs"));
        assert!(canonical_registered("verification/verus/a.vr"));
        assert!(!canonical_registered("verification/verus/sub/a.rs"));
        assert!(!canonical_registered("verification/verus/a.txt"));
        assert!(!canonical_registered("verification/other/a.rs"));
    }

    #[test]
    fn candidates_keep_only_proof_files_and_cap_the_listing() {
        let dir = scratch("candidates");
        fs::write(dir.join("a.rs"), b"").expect("a");
        fs::write(dir.join("b.vr"), b"").expect("b");
        fs::write(dir.join("notes.txt"), b"").expect("notes");
        let fd = files::open_absolute(&dir).expect("open");
        let names = candidates(&fd).expect("candidates");
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            vec![PathBuf::from("a.rs"), PathBuf::from("b.vr")]
        );
        (0..70).for_each(|index| {
            fs::write(dir.join(format!("extra-{index}.rs")), b"").expect("extra");
        });
        let fd = files::open_absolute(&dir).expect("reopen");
        assert!(matches!(candidates(&fd), Err(ProofError::Limit(_))));
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn lock_pins_match_their_sections() {
        assert_eq!(pins("source", &SOURCE_PINS).expect("source pins").len(), 6);
        let tool = [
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
        assert_eq!(pins("tool", &tool).expect("tool pins").len(), 10);
        assert!(pins("source", &SOURCE_PINS[..5]).is_err());
        let unknown = ["a", "b", "c", "d", "e", "f"];
        assert!(pins("source", &unknown).is_err());
    }

    #[test]
    fn workspace_source_snapshot_captures_fixed_files_and_proofs() {
        let root = files::open_absolute(&workspace_root()).expect("open workspace");
        let manifest = source(&root, None).expect("source snapshot");
        assert!(manifest.contains_key(Path::new(LOCK_PATH)));
        assert!(manifest.contains_key(Path::new(super::RECEIPT)));
        assert!(manifest.values().all(|digest| digest.len() == 64));
    }

    #[test]
    fn source_snapshot_rejects_a_changed_lock() {
        let dir = scratch("lock");
        fs::create_dir(dir.join(".titania")).expect("titania dir");
        fs::write(dir.join(LOCK_PATH), b"tampered\n").expect("lock");
        let fd = files::open_absolute(&dir).expect("open");
        assert!(matches!(source(&fd, None), Err(ProofError::Pin(_))));
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_pin_matches_only_the_same_digest() {
        assert!(match_pin("a", "abc", Some("abc")).is_ok());
        assert!(matches!(match_pin("a", "abc", Some("abd")), Err(ProofError::Pin(_))));
        assert!(matches!(match_pin("a", "abc", None), Err(ProofError::Pin(_))));
    }

    #[test]
    fn the_registry_line_limit_is_128() {
        let at_limit = "\n".repeat(127);
        assert!(!matches!(validate_registry(at_limit.as_bytes()), Err(ProofError::Limit(_))));
        let over_limit = "\n".repeat(128);
        assert!(matches!(validate_registry(over_limit.as_bytes()), Err(ProofError::Limit(_))));
    }

    #[test]
    fn a_digest_is_64_hex_characters() {
        assert!(valid_digest(&"a".repeat(64)));
        assert!(!valid_digest(&"g".repeat(64)));
        assert!(!valid_digest(&"a".repeat(63)));
    }

    #[test]
    fn folders_and_links_in_the_proof_folder_are_refused() {
        for link in [false, true] {
            let dir = scratch(if link { "listing-link" } else { "listing-folder" });
            let proofs = dir.join(super::PROOF_SOURCE_ROOT);
            fs::create_dir_all(&proofs).expect("proof folder");
            fs::write(proofs.join("notes.txt"), b"").expect("notes");
            let root = files::open_absolute(&dir).expect("open");
            assert!(super::capture_proofs(&root, None, super::Manifest::new()).is_ok());
            if link {
                std::os::unix::fs::symlink("/", proofs.join("nested")).expect("link");
            } else {
                fs::create_dir(proofs.join("nested")).expect("folder");
            }
            let refused = super::capture_proofs(&root, None, super::Manifest::new());
            assert!(matches!(
                refused,
                Err(ProofError::NotRegular(_) | ProofError::Confined { .. })
            ));
            drop(fs::remove_dir_all(&dir));
        }
    }
}
