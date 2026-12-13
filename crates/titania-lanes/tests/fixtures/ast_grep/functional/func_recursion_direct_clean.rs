pub fn factorial_bounded(n: u32) -> Option<u32> {
    (1..=n).try_fold(1_u32, |acc, k| acc.checked_mul(k))
}

pub fn outer(n: u32) -> u32 {
    inner(n)
}

fn inner(n: u32) -> u32 {
    n.saturating_add(1)
}

pub const NOTE: &str = "fn loop_forever() { loop_forever() } is only text";
