#[cfg_attr(test, derive(Debug))]
pub struct Probe {
    pub value: u32,
}

#[cfg_attr(test, deny(dead_code))]
pub struct Strict;

pub const NOTE: &str = "#[cfg_attr(test, allow(dead_code))] inside a string literal";
