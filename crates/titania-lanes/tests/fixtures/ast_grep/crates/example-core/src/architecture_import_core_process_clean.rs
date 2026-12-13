use std::ops::Range;

pub fn window(start: usize, len: usize) -> Range<usize> {
    start..start.saturating_add(len)
}

pub const NOTE: &str = "use std::process::Command; in a string";
