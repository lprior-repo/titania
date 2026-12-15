use std::time::Duration;

pub fn timeout_budget(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

pub const NOTE: &str = "use std::time::SystemTime; use std::time::Instant; in a string";
