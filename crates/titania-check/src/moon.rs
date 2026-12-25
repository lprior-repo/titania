use std::{
    env, io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
};

use titania_core::{GateScope, LaneFailure, LaneOutcome, PerLaneEntry};

use crate::{atomic_file, profile_paths};

pub(crate) const MISSING_INSTALL_HINT: &str = concat!(
    "Moon CI/CD is required to run scoped lanes (v1-spec §14). ",
    "Install Moon: https://moonrepo.dev/moon/install"
);

const MOON_BIN_ENV: &str = "TITANIA_MOON_BIN";

const OUT_DIR: &str = ".titania/out";

const DEFAULT_MOON_BIN: &str = "moon";

#[must_use]
pub(crate) fn binary_path() -> String {
    if let Ok(value) = env::var(MOON_BIN_ENV) {
        return value;
    }
    String::from(DEFAULT_MOON_BIN)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HermeticEnv {
    cargo_home: Option<PathBuf>,
    rustup_home: Option<PathBuf>,
}

impl HermeticEnv {
    #[must_use]
    pub(crate) fn detect(target_root: &std::path::Path) -> Self {
        let hermetic_dir = target_root.join(".titania").join("hermetic");
        Self {
            cargo_home: existing_path(&hermetic_dir.join("cargo-home")),
            rustup_home: existing_path(&hermetic_dir.join("rustup-home")),
        }
    }

    #[must_use]
    pub(crate) const fn is_complete(&self) -> bool {
        self.cargo_home.is_some() && self.rustup_home.is_some()
    }

    fn apply_to(&self, cmd: &mut std::process::Command) {
        apply_env_var(cmd, "CARGO_HOME", self.cargo_home.as_ref());
        apply_env_var(cmd, "RUSTUP_HOME", self.rustup_home.as_ref());
    }
}

fn existing_path(path: &std::path::Path) -> Option<PathBuf> {
    path.is_dir().then(|| path.to_path_buf())
}

fn apply_env_var(cmd: &mut std::process::Command, name: &str, hermetic: Option<&PathBuf>) {
    let Some(path) = hermetic else { return };
    if env_already_correct(name, path) {
        return;
    }
    let _ = cmd.env(name, path);
}

fn env_already_correct(name: &str, expected: &std::path::Path) -> bool {
    env::var(name).is_ok_and(|value| std::path::Path::new(&value) == expected)
}

#[must_use]
pub(crate) fn tasks_for_scope(scope: GateScope) -> Vec<&'static str> {
    let mut tasks = Vec::new();
    tasks.extend_from_slice(EDIT_TASKS);
    if includes_prepush(scope) {
        tasks.extend_from_slice(PREPUSH_TASKS);
    }
    if includes_release(scope) {
        tasks.extend_from_slice(RELEASE_TASKS);
    }
    tasks
}

const fn includes_prepush(scope: GateScope) -> bool {
    matches!(scope, GateScope::Prepush | GateScope::Release)
}

const fn includes_release(scope: GateScope) -> bool {
    matches!(scope, GateScope::Release)
}

const EDIT_TASKS: &[&str] = &[
    ":titania-fmt",
    ":titania-compile",
    ":titania-clippy",
    ":titania-ast-grep",
    ":titania-dylint",
    ":titania-panic-scan",
    ":titania-policy-scan",
];

const PREPUSH_TASKS: &[&str] = &[":titania-test", ":titania-deny"];

const RELEASE_TASKS: &[&str] = &[":titania-build"];

const TIMEOUT_ENV: &str = "TITANIA_MOON_TIMEOUT_SECS";
const DEFAULT_TIMEOUT_SECS: u64 = 600;
const MAX_TIMEOUT_SECS: u64 = 24 * 60 * 60;

#[must_use]
pub(crate) fn timeout_seconds() -> u64 {
    let Ok(raw) = env::var(TIMEOUT_ENV) else {
        return DEFAULT_TIMEOUT_SECS;
    };
    let Ok(parsed) = raw.trim().parse::<u64>() else {
        return DEFAULT_TIMEOUT_SECS;
    };
    if parsed > 0 && parsed <= MAX_TIMEOUT_SECS { parsed } else { DEFAULT_TIMEOUT_SECS }
}

#[derive(Debug)]
pub(crate) enum MoonSpawnError {
    NotFound,
    TimedOut { seconds: u64 },
    Failed(io::Error),
}

fn spawn(
    binary: &str,
    tasks: &[&str],
    hermetic: &HermeticEnv,
) -> Result<ExitStatus, MoonSpawnError> {
    use wait_timeout::ChildExt;

    let mut command = std::process::Command::new(binary);
    let _ = command.arg("run");
    let _ = command.args(tasks);
    let _ = command.stdin(Stdio::null());
    let _ = command.stdout(Stdio::null());
    let _ = command.stderr(Stdio::inherit());
    hermetic.apply_to(&mut command);

    let mut child = command.spawn().map_err(map_spawn_error)?;
    let seconds = timeout_seconds();
    match child.wait_timeout(std::time::Duration::from_secs(seconds)) {
        Ok(Some(status)) => Ok(status),
        Ok(None) => {
            drop(child.kill());
            drop(child.wait());
            Err(MoonSpawnError::TimedOut { seconds })
        }
        Err(error) => {
            drop(child.kill());
            drop(child.wait());
            Err(MoonSpawnError::Failed(error))
        }
    }
}

pub(crate) fn spawn_all(
    binary: &str,
    tasks: &[&str],
    hermetic: &HermeticEnv,
) -> Result<(), MoonSpawnError> {
    tasks.iter().try_for_each(|task| {
        let status = spawn(binary, &[*task], hermetic)?;
        distrust_clean_artifacts(Path::new(OUT_DIR), task, status).map_err(MoonSpawnError::Failed)
    })
}

fn distrust_clean_artifacts(out_dir: &Path, task: &str, status: ExitStatus) -> io::Result<()> {
    if status.success() {
        return Ok(());
    }
    let file = format!("{}.json", task.trim_start_matches(":titania-"));
    let reason = format!("moon run {task} failed ({status}) although the lane output is clean");
    [GateScope::Edit, GateScope::Prepush, GateScope::Release]
        .iter()
        .try_for_each(|scope| distrust_if_clean(&out_dir.join(scope.name()).join(&file), &reason))
}

fn distrust_if_clean(path: &Path, reason: &str) -> io::Result<()> {
    let text = profile_paths::read_optional(path)?;
    let Some(entry) = text.and_then(|text| clean_entry(&text)) else {
        return Ok(());
    };
    let failure = LaneFailure::Infra { tool: String::from("moon"), reason: reason.to_owned() };
    let failed = PerLaneEntry::new(*entry.lane(), LaneOutcome::Failed { failure });
    atomic_file::write_atomically(path, &serde_json::to_string(&failed)?)
}

fn clean_entry(text: &str) -> Option<PerLaneEntry> {
    let Ok(entry) = serde_json::from_str::<PerLaneEntry>(text) else {
        return None;
    };
    Some(entry).filter(|entry| is_clean_exit(entry.outcome()))
}

const fn is_clean_exit(outcome: &LaneOutcome) -> bool {
    matches!(outcome, LaneOutcome::Clean { .. } | LaneOutcome::Skipped { .. })
}

fn map_spawn_error(error: io::Error) -> MoonSpawnError {
    if error.kind() == io::ErrorKind::NotFound {
        MoonSpawnError::NotFound
    } else {
        MoonSpawnError::Failed(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{HermeticEnv, MAX_TIMEOUT_SECS};

    #[test]
    fn hermetic_env_is_complete_only_with_both_homes() {
        let root = std::env::temp_dir().join(format!(
            "titania-hermetic-{}-{}",
            std::process::id(),
            line!()
        ));
        drop(std::fs::remove_dir_all(&root));
        let hermetic = root.join(".titania").join("hermetic");
        std::fs::create_dir_all(&root).expect("create root");
        assert!(!HermeticEnv::detect(&root).is_complete());
        std::fs::create_dir_all(hermetic.join("cargo-home")).expect("create cargo home");
        assert!(!HermeticEnv::detect(&root).is_complete());
        std::fs::create_dir_all(hermetic.join("rustup-home")).expect("create rustup home");
        let complete = HermeticEnv::detect(&root).is_complete();
        drop(std::fs::remove_dir_all(&root));
        assert!(complete);
    }

    #[test]
    fn moon_timeout_cap_is_one_day() {
        assert_eq!(MAX_TIMEOUT_SECS, 86_400);
    }
}
