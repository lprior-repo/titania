pub fn classify(value: Option<u32>) -> &'static str {
    match value {
        Some(n) if n > 10 => "large",
        Some(_) => "small",
        None => "absent",
    }
}
