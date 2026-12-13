use std::time::Duration;

pub fn timeout_budget(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}
