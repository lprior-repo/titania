#![forbid(unsafe_code)]

pub fn guarded() -> bool {
    false
}

pub const NOTE: &str = "#![expect(dead_code)] inside a string literal";
