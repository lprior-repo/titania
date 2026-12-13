#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![deny(clippy::todo)]
#![deny(clippy::unimplemented)]
#![deny(clippy::indexing_slicing)]
#![deny(clippy::string_slice)]
#![deny(clippy::get_unwrap)]
#![deny(clippy::arithmetic_side_effects)]
#![deny(clippy::dbg_macro)]
#![deny(clippy::as_conversions)]
#![forbid(unsafe_code)]

mod audit;
mod digest;
mod exceptions;
mod profile;
mod prune;
mod scaffold;

pub use audit::{
    ExpiringException, PolicyAuditError, PolicyAuditInputs, PolicyAuditReport, add_days_iso,
    audit_policy_files, civil_from_days, days_between_iso_dates, days_from_civil, parse_iso_days,
};
pub use digest::PolicyDigest;
pub use exceptions::{Exception, ExceptionError, parse_exceptions};
pub use profile::{PolicyArchitecture, PolicyProfile, PolicyValue, ProfileError, parse_profile};
pub use prune::{PruneError, PruneReport, PrunedExceptionEntry, prune_expired_exceptions};
pub use scaffold::{
    AppendExceptionError, ExceptionDraft, ScaffoldError, append_exception_toml,
    build_exception_toml,
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitecturePolicy {
    pub core_dirs: Vec<String>,
    pub infra_crates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDefaults {
    pub schema_version: u32,
    pub profile_name: String,
    pub sources: Vec<String>,
    pub architecture: ArchitecturePolicy,
    pub embedded: bool,
}

impl PolicyDefaults {
    #[must_use]
    pub fn embedded() -> Self {
        Self {
            schema_version: 1,
            profile_name: String::from("strict-ai"),
            sources: vec![String::from("v1-spec.md"), String::from("AGENTS.md")],
            architecture: ArchitecturePolicy {
                core_dirs: vec![
                    String::from("src/core"),
                    String::from("src/domain"),
                    String::from("crates/*-core/src"),
                ],
                infra_crates: vec![
                    String::from("tokio"),
                    String::from("axum"),
                    String::from("sqlx"),
                    String::from("reqwest"),
                ],
            },
            embedded: true,
        }
    }

    #[must_use]
    pub const fn no_fs_access(&self) -> bool {
        self.embedded
    }

    #[must_use]
    pub fn sources(&self) -> &[String] {
        &self.sources
    }
}
