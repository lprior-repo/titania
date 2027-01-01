use std::path::{Path, PathBuf};

use titania_policy::Exception;

use crate::{Finding, LaneReport, RuleIdError};

pub mod async_sim;
pub mod cargo_config;
pub mod cargo_lints;
pub mod env_vars;
pub mod exceptions;
pub mod invocation;

pub fn scan_policy_inputs<'a>(
    root: &Path,
    manifest_paths: impl IntoIterator<Item = &'a Path>,
    report: &mut LaneReport,
) -> Result<(), RuleIdError> {
    scan_policy_inputs_with_exceptions(root, manifest_paths, &[], &env_vars::real_env, report)
}

pub fn scan_policy_inputs_with_exceptions<'a>(
    root: &Path,
    manifest_paths: impl IntoIterator<Item = &'a Path>,
    active_exceptions: &[Exception],
    env: &env_vars::EnvReader,
    report: &mut LaneReport,
) -> Result<(), RuleIdError> {
    let mut raw_report = LaneReport::new();
    cargo_config::scan_cargo_config_from(root, &mut raw_report)?;
    let normalized_manifests = manifest_paths
        .into_iter()
        .map(|manifest_path| normalize_manifest_path(root, manifest_path))
        .collect::<Vec<_>>();
    normalized_manifests.iter().try_for_each(|manifest_path| {
        cargo_lints::scan_broken_manifest(root, manifest_path, &mut raw_report)?;
        cargo_lints::scan_cargo_lints_weakening(root, manifest_path, &mut raw_report).map(|_| ())
    })?;
    normalized_manifests.iter().try_for_each(|manifest_path| {
        async_sim::scan_async_simulation(root, manifest_path, &mut raw_report).map(|_| ())
    })?;
    env_vars::scan_env_vars_with_target(&mut raw_report, env, root)?;
    report.extend_finding(filtered_findings(&raw_report, active_exceptions));
    Ok(())
}

fn normalize_manifest_path(root: &Path, manifest_path: &Path) -> PathBuf {
    manifest_path.strip_prefix(root).map_or_else(|_| manifest_path.to_path_buf(), Path::to_path_buf)
}

fn filtered_findings(report: &LaneReport, active_exceptions: &[Exception]) -> Vec<Finding> {
    report
        .findings()
        .iter()
        .filter(|finding| !exceptions::finding_is_excepted(finding, active_exceptions))
        .cloned()
        .collect()
}
