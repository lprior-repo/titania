#[must_use]
pub fn checked_value(limit: u32) -> u32 {
    limit.min(100)
}

pub const NOTE: &str = "#[expect(dead_code)] inside a string literal";
