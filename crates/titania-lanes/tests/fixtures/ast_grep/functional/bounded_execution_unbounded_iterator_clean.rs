pub fn first_three(values: &[u32]) -> Vec<u32> {
    values.iter().copied().take(3).collect()
}
