pub fn total_bounded(values: &[u32]) -> Option<u32> {
    let mut total: u32 = 0;
    for value in values {
        total = total.checked_add(*value)?;
    }
    Some(total)
}

pub fn drain(mut queue: Vec<u32>) -> u32 {
    let mut sum: u32 = 0;
    while let Some(next) = queue.pop() {
        sum = sum.saturating_add(next);
    }
    sum
}

pub const NOTE: &str = "loop { } and while true { } in a string are not loops";

#[cfg(test)]
mod tests {
    #[test]
    fn spin_once() {
        loop {
            break;
        }
    }
}
