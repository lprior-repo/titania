pub fn classify(value: Option<u32>) -> &'static str {
    match value {
        Some(n) if n > 10 => "large",
        Some(_) => "small",
        None => "absent",
    }
}

pub fn two_levels(value: Option<u32>) -> u32 {
    match value {
        Some(n) => {
            if n > 3 {
                n
            } else {
                0
            }
        }
        None => 0,
    }
}
