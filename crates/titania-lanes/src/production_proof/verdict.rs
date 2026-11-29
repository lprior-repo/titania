use std::{borrow::Cow, fmt, marker::PhantomData};

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};

struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = Object<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, access: A) -> Result<Self::Value, A::Error> {
        T::deserialize(MapAccessDeserializer::new(access)).map(Object)
    }
}

pub(super) const VERUS_VERSION: &str = "0.2026.05.05.d03e906";
pub(super) const VERUS_TOOLCHAIN: &str = "1.95.0-x86_64-unknown-linux-gnu";
const VERUS_COMMIT: &str = "d03e9063f15af2b5d1668be45bb7ccd5e8544f4c";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Execution {
    Success,
    Failure,
    TimedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Custody {
    Current,
    Changed,
}

#[derive(Debug, thiserror::Error)]
pub enum VerdictError {
    #[error("Verus did not emit exactly one complete structured result: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Verus did not verify the entire crate successfully with a positive proof count")]
    Incomplete,
    #[error("Verus exited unsuccessfully")]
    Failed,
    #[error("Verus timed out")]
    TimedOut,
    #[error("production proof input or verifier identity changed")]
    Identity,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Document<'a> {
    #[serde(rename = "func-details")]
    _details: Object<serde_json::Map<String, serde_json::Value>>,
    #[serde(rename = "times-ms")]
    _times: Option<serde_json::Value>,
    verification_results: Object<Verification>,
    #[serde(borrow)]
    verus: Object<Tool<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tool<'a> {
    #[serde(borrow)]
    profile: Cow<'a, str>,
    #[serde(borrow)]
    version: Cow<'a, str>,
    #[serde(borrow)]
    toolchain: Cow<'a, str>,
    #[serde(borrow)]
    commit: Cow<'a, str>,
    #[serde(borrow)]
    platform: Object<Platform<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Platform<'a> {
    #[serde(borrow)]
    os: Cow<'a, str>,
    #[serde(borrow)]
    arch: Cow<'a, str>,
}

impl Tool<'_> {
    fn custody(&self) -> Custody {
        let current = self.profile == "release"
            && self.version == VERUS_VERSION
            && self.toolchain == VERUS_TOOLCHAIN
            && self.commit == VERUS_COMMIT
            && self.platform.0.os == "linux"
            && self.platform.0.arch == "x86_64";
        custody_from_current(current)
    }
}

const fn custody_from_current(current: bool) -> Custody {
    if current { Custody::Current } else { Custody::Changed }
}

#[derive(Deserialize)]
#[serde(transparent)]
struct WholeCrate(bool);

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Verification {
    encountered_error: bool,
    encountered_vir_error: bool,
    is_verifying_entire_crate: WholeCrate,
    success: bool,
    verified: u64,
    errors: u64,
}

const fn require_success(execution: Execution) -> Result<(), VerdictError> {
    match execution {
        Execution::Success => Ok(()),
        Execution::Failure => Err(VerdictError::Failed),
        Execution::TimedOut => Err(VerdictError::TimedOut),
    }
}

const fn require_current(custody: Custody) -> Result<(), VerdictError> {
    match custody {
        Custody::Current => Ok(()),
        Custody::Changed => Err(VerdictError::Identity),
    }
}

fn decide(
    execution: Execution,
    custody: Custody,
    report: &Verification,
) -> Result<u64, VerdictError> {
    require_success(execution)?;
    require_current(custody)?;
    let complete = report.is_verifying_entire_crate.0 && report.success;
    let clean = !report.encountered_error && !report.encountered_vir_error && report.errors == 0;
    if complete && clean && report.verified > 0 {
        Ok(report.verified)
    } else {
        Err(VerdictError::Incomplete)
    }
}

pub(super) fn adjudicate(
    bytes: &[u8],
    execution: Execution,
    custody: Custody,
) -> Result<u64, VerdictError> {
    require_success(execution)?;
    require_current(custody)?;
    let Object(report): Object<Document<'_>> = serde_json::from_slice(bytes)?;
    require_current(report.verus.0.custody())?;
    decide(execution, custody, &report.verification_results.0)
}

pub fn decode_verifier_verdict(bytes: &[u8]) -> Result<u64, VerdictError> {
    adjudicate(bytes, Execution::Success, Custody::Current)
}

#[cfg(kani)]
mod kani_proofs {
    use super::{Custody, Execution, Verification, WholeCrate, decide};

    #[kani::proof]
    fn verifier_success_requires_complete_positive_result() {
        let execution = match (kani::any::<bool>(), kani::any::<bool>()) {
            (true, _) => Execution::TimedOut,
            (false, true) => Execution::Success,
            (false, false) => Execution::Failure,
        };
        let identity_current: bool = kani::any();
        let custody = if identity_current { Custody::Current } else { Custody::Changed };
        let report = Verification {
            encountered_error: kani::any(),
            encountered_vir_error: kani::any(),
            is_verifying_entire_crate: WholeCrate(kani::any()),
            success: kani::any(),
            verified: kani::any(),
            errors: kani::any(),
        };
        let complete = match &report {
            Verification {
                encountered_error: false,
                encountered_vir_error: false,
                is_verifying_entire_crate: WholeCrate(true),
                success: true,
                errors: 0,
                verified,
            } => *verified > 0,
            _ => false,
        };
        let expected = matches!(execution, Execution::Success) && identity_current && complete;
        let actual = decide(execution, custody, &report);
        kani::cover!(expected, "a complete current attempt");
        kani::cover!(
            complete && identity_current && matches!(execution, Execution::TimedOut),
            "a complete timed-out report"
        );
        kani::cover!(
            complete && !identity_current && matches!(execution, Execution::Success),
            "a complete report for different inputs"
        );
        kani::cover!(
            complete && identity_current && matches!(execution, Execution::Failure),
            "a complete report with failed exit status"
        );
        kani::assert(actual.is_ok() == expected, "only complete current successful attempts pass");
        if let Ok(count) = actual {
            kani::assert(count == report.verified, "acceptance preserves the verified count");
        }
    }
}
