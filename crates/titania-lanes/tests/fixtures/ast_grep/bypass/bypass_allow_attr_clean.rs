#[must_use]
pub fn plain_value() -> u32 {
    42
}

pub const NOTE: &str = "#[allow(dead_code)] inside a string literal";

#[deny(dead_code)]
pub struct Guarded;
