pub(super) const MUTANTS_OUTPUT_DIR: &str = "mutants.out";

pub(super) const MUTANTS_WALLCLOCK_TIMEOUT_SECS: u64 = 1800;

pub(super) const MUTANTS_VERSION_FLOOR_MAJOR: u32 = 25;

pub(super) const MUTANTS_TOOL: &str = "cargo-mutants";

pub(super) const CGROUP_MEMORY_HIGH: &str = "20G";

pub(super) const CGROUP_MEMORY_MAX: &str = "24G";

pub(super) const RULE_MUTANT_SURVIVED: &str = "MUTANT_SURVIVED";

pub(super) const RULE_MUTANT_BASELINE_MISSING: &str = "MUTANT_BASELINE_MISSING";

pub(super) const MACHINE_ENV_KEYS: &[&str] =
    &["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS", "KANI_HOME"];

pub(super) const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

pub(super) const MAX_ARTIFACT_BYTES: usize = 256 * 1024 * 1024;
