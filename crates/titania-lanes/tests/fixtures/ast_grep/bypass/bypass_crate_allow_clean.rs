#![deny(clippy::unwrap_used)]

pub fn guarded() -> bool {
    true
}

pub const NOTE: &str = "#![allow(clippy::all)] inside a string literal";
