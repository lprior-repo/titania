use std::path::{Path, PathBuf};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod files;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod gate;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod snapshot;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod verdict;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod worker;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use verdict::{VerdictError, decode_verifier_verdict};

#[derive(Debug)]
pub struct ProofAcceptance {
    pub verified: u64,
    pub evidence: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum ProofError {
    #[error("production Verus enforcement requires Linux x86_64")]
    Platform,
    #[error("configure TITANIA_VERUS_ROOT with the pinned official Verus distribution")]
    ToolRoot,
    #[error("expected an absolute path: {0}")]
    AbsolutePath(PathBuf),
    #[error("evidence directory is writable by a different user: {0}")]
    MutableEvidence(PathBuf),
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[error("cannot open confined path {path}: {source}")]
    Confined { path: PathBuf, source: rustix::io::Errno },
    #[error("expected a regular file: {0}")]
    NotRegular(PathBuf),
    #[error("proof input or output limit reached: {0}")]
    Limit(PathBuf),
    #[error("production verifier output limit reached")]
    OutputLimit,
    #[error("trusted SHA-256 command did not return one digest")]
    Hash,
    #[error("production proof digest pin mismatch: {0}")]
    Pin(PathBuf),
    #[error("unsupported proof registry version: {0}")]
    RegistryVersion(u32),
    #[error("invalid proof registry path: {0}")]
    RegistryPath(String),
    #[error("production proof inventory rejected: {0}")]
    Inventory(String),
    #[error("pinned Rustup/Rust worker infrastructure not found")]
    RustInfrastructure,
    #[error("Rust toolchain identity probe failed: {0}")]
    RustProbe(String),
    #[error("production verifier process group could not be reaped")]
    ProcessGroup,
    #[error("workspace or verifier inputs changed during the attempt")]
    Drift,
    #[error(transparent)]
    Registry(#[from] crate::proof_registry::RegistryError),
    #[error(transparent)]
    Audit(#[from] crate::proof_registry::WorkspaceAuditError),
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[error(transparent)]
    Verdict(#[from] VerdictError),
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[error(transparent)]
    Unix(#[from] rustix::io::Errno),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Utf8(#[from] std::str::Utf8Error),
    #[error(transparent)]
    OwnedUtf8(#[from] std::string::FromUtf8Error),
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
}

pub fn verify_production_proofs(root: &Path) -> Result<ProofAcceptance, ProofError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        gate::verify(root)
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _root = root;
        Err(ProofError::Platform)
    }
}
