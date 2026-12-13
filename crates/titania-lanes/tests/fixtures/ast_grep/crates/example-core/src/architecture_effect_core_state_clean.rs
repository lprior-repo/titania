use std::sync::LazyLock;

static FROZEN: LazyLock<Vec<u32>> = LazyLock::new(|| vec![1, 2, 3]);

pub fn pure_count(values: &[u32]) -> usize {
    values.len()
}

pub fn frozen_len() -> usize {
    FROZEN.len()
}

pub const NOTE: &str = "static mut COUNTER: u32 and Mutex<u32> and RefCell appear in a string";
