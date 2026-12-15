use std::collections::HashMap;
use std::collections::HashMap as Index;

pub fn index_names(names: &[&str]) -> HashMap<String, usize> {
    names.iter().enumerate().map(|(i, name)| ((*name).to_owned(), i)).collect()
}

pub fn product(a: u32, b: u32) -> u32 {
    a.saturating_mul(b)
}

pub fn spare() -> Index<u8, u8> {
    Index::new()
}

pub const NOTE: &str = "use std::collections::*; is only text";
