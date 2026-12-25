use std::{io, path::Path, process::ExitStatus, time::Duration};

use titania_core::TargetProject;

use super::{
    constants::{
        CGROUP_MEMORY_HIGH, CGROUP_MEMORY_MAX, MACHINE_ENV_KEYS, MAX_OUTPUT_BYTES,
        MUTANTS_OUTPUT_DIR, MUTANTS_WALLCLOCK_TIMEOUT_SECS,
    },
    error::MutantsLaneError,
};
use crate::{CommandBudget, CommandIn, CommandOutput, LaneError};

#[must_use]
pub(super) fn cgroup_argv() -> Vec<String> {
    Vec::from([
        String::from("systemd-run"),
        String::from("--user"),
        String::from("--scope"),
        String::from("-p"),
        format!("MemoryHigh={CGROUP_MEMORY_HIGH}"),
        String::from("-p"),
        format!("MemoryMax={CGROUP_MEMORY_MAX}"),
        String::from("-p"),
        String::from("MemorySwapMax=0"),
        String::from("--"),
        String::from("cargo"),
        String::from("mutants"),
        String::from("--no-shuffle"),
        String::from("--output"),
        String::from(MUTANTS_OUTPUT_DIR),
        String::from("--workspace"),
    ])
}

#[must_use]
pub(super) fn bare_argv() -> Vec<String> {
    Vec::from([
        String::from("cargo"),
        String::from("mutants"),
        String::from("--no-shuffle"),
        String::from("--output"),
        String::from(MUTANTS_OUTPUT_DIR),
        String::from("--workspace"),
    ])
}

pub(in crate::run_lane) fn run_argv(
    target: &TargetProject,
    argv: &[String],
    timeout: Duration,
) -> Result<CommandOutput, LaneError> {
    let (program, rest) = argv.split_first().ok_or(LaneError::EmptyProgram)?;
    let machine: Vec<(&str, String)> =
        MACHINE_ENV_KEYS.iter().filter_map(|key| machine_pair(key)).collect();
    let mut command = CommandIn::new(target, program)?;
    let _ = command.inherit_env().args_strings(rest).budget(CommandBudget {
        timeout,
        max_stdout: MAX_OUTPUT_BYTES,
        max_stderr: MAX_OUTPUT_BYTES,
    });
    machine
        .iter()
        .fold(&mut command, |command, (key, value)| command.env(key, value))
        .run_capture_raw()
}

fn machine_pair(key: &'static str) -> Option<(&'static str, String)> {
    let Ok(value) = std::env::var(key) else {
        return None;
    };
    Some((key, value))
}

pub(super) fn run_workspace_command(
    target: &TargetProject,
    cgroup_used: bool,
) -> Result<i32, MutantsLaneError> {
    remove_stale_output_dir(&target.as_std_path().join(MUTANTS_OUTPUT_DIR))?;
    let argv = if cgroup_used { cgroup_argv() } else { bare_argv() };
    let output = run_argv(target, &argv, Duration::from_secs(MUTANTS_WALLCLOCK_TIMEOUT_SECS))
        .map_err(|error| MutantsLaneError::Run(error.to_string().into_boxed_str()))?;
    Ok(exit_code_from_status(output.status()))
}

fn remove_stale_output_dir(output_dir: &Path) -> Result<(), MutantsLaneError> {
    match std::fs::remove_dir_all(output_dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(MutantsLaneError::OutputDirRemove {
            path: output_dir.display().to_string(),
            kind: error.kind(),
        }),
    }
}

fn exit_code_from_status(status: ExitStatus) -> i32 {
    status.code().map_or(-1, |code| code)
}

#[cfg(test)]
mod tests {
    use super::{
        CGROUP_MEMORY_HIGH, CGROUP_MEMORY_MAX, CommandOutput, Duration, LaneError,
        MUTANTS_OUTPUT_DIR, cgroup_argv, exit_code_from_status, remove_stale_output_dir, run_argv,
    };

    #[test]
    fn cgroup_argv_first_arg_matches_systemd_run_executable() {
        let argv = cgroup_argv();
        assert_eq!(argv.first().map(String::as_str), Some("systemd-run"));
        assert!(argv.iter().any(|arg| arg == "--user"));
        assert!(argv.iter().any(|arg| arg == "--scope"));
        assert!(argv.iter().any(|arg| arg.starts_with("MemoryHigh=")));
        assert!(argv.iter().any(|arg| arg.starts_with("MemoryMax=")));
        assert!(argv.iter().any(|arg| arg == "MemorySwapMax=0"));
        assert!(argv.iter().any(|arg| arg == "--"));
        assert!(argv.iter().any(|arg| arg == "cargo"));
        assert!(argv.iter().any(|arg| arg == "mutants"));
        assert!(argv.iter().any(|arg| arg == "--no-shuffle"));
        assert!(argv.iter().any(|arg| arg == "--output"));
        assert!(argv.iter().any(|arg| arg == "--workspace"));
    }

    #[test]
    fn cgroup_argv_memory_limits_match_brief() {
        let argv = cgroup_argv();
        assert!(argv.iter().any(|arg| arg == &*format!("MemoryHigh={CGROUP_MEMORY_HIGH}")));
        assert!(argv.iter().any(|arg| arg == &*format!("MemoryMax={CGROUP_MEMORY_MAX}")));
        assert!(argv.iter().any(|arg| arg == "MemorySwapMax=0"));
    }

    #[test]
    fn cgroup_argv_preserves_direct_flag_order() {
        let argv = cgroup_argv();
        let no_shuffle_idx = argv
            .iter()
            .position(|arg| arg == "--no-shuffle")
            .unwrap_or_else(|| panic!("cgroup argv must contain --no-shuffle"));
        let output_idx = argv
            .iter()
            .position(|arg| arg == "--output")
            .unwrap_or_else(|| panic!("cgroup argv must contain --output"));
        assert!(no_shuffle_idx < output_idx, "--no-shuffle must precede --output");
    }

    #[test]
    fn cgroup_argv_output_uses_locked_spec_directory_name() {
        let argv = cgroup_argv();
        let output_idx = argv
            .iter()
            .position(|arg| arg == "--output")
            .unwrap_or_else(|| panic!("cgroup argv must contain --output"));
        let value = argv
            .get(output_idx + 1)
            .unwrap_or_else(|| panic!("--output must be followed by a directory"));
        assert_eq!(value, MUTANTS_OUTPUT_DIR);
    }

    #[test]
    fn removing_a_missing_output_dir_is_fine() {
        let parent = tempfile::tempdir().expect("tempdir");
        assert!(remove_stale_output_dir(&parent.path().join("never-created")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_signalled_process_has_exit_code_minus_one() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(exit_code_from_status(std::process::ExitStatus::from_raw(9)), -1);
        assert_eq!(exit_code_from_status(std::process::ExitStatus::from_raw(2 << 8)), 2);
    }

    fn shell(script: &str, timeout: Duration) -> Result<CommandOutput, LaneError> {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Cargo.toml"), "[workspace]\n").expect("manifest");
        let target = crate::discover::try_from_path(dir.path()).expect("target");
        let argv = ["sh", "-c", script].map(String::from);
        run_argv(&target, &argv, timeout)
    }

    #[test]
    fn a_run_does_not_see_the_callers_cargo_environment() {
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let output = shell("printf %s \"[$CARGO_MANIFEST_DIR]\"", Duration::from_secs(30))
            .expect("shell runs");
        assert_eq!(output.stdout(), b"[]");
    }

    #[test]
    fn a_timed_out_run_also_stops_its_children() {
        let started = std::time::Instant::now();
        let result = shell("sleep 40 & sleep 40", Duration::from_millis(300));
        assert!(matches!(result, Err(LaneError::Timeout { .. })), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn an_empty_argv_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Cargo.toml"), "[workspace]\n").expect("manifest");
        let target = crate::discover::try_from_path(dir.path()).expect("target");
        let result = run_argv(&target, &[], Duration::from_secs(1));
        assert!(matches!(result, Err(LaneError::EmptyProgram)), "{result:?}");
    }
}
