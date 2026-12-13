use std::path::Path;

pub const TABLE: &str = include_str!("frozen/table.txt");

pub fn extension_of(path: &Path) -> Option<&str> {
    path.extension().and_then(|ext| ext.to_str())
}

pub const NOTE: &str = "use std::fs::read_to_string; use std::env::var; in a string";
