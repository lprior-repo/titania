pub fn first_three(values: &[u32]) -> Vec<u32> {
    values.iter().copied().take(3).collect()
}

pub fn repeat_prefix(values: &[u32]) -> usize {
    values.len()
}

pub const NOTE: &str = "std::iter::repeat_with and successors appear only in this string";
