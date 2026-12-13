pub fn total_bounded(values: &[u32]) -> Option<u32> {
    let mut total: u32 = 0;
    for value in values {
        total = total.checked_add(*value)?;
    }
    Some(total)
}
