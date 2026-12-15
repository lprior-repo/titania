use std::collections::BTreeMap;

pub fn index(values: &[u32]) -> BTreeMap<u32, usize> {
    values.iter().enumerate().map(|(i, v)| (*v, i)).collect()
}

pub const NOTE: &str = "use tokio::sync::Mutex; use reqwest::Client; in a string";
