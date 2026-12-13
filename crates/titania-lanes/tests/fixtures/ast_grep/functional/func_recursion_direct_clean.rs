pub fn factorial_bounded(n: u32) -> Option<u32> {
    (1..=n).try_fold(1_u32, |acc, k| acc.checked_mul(k))
}
