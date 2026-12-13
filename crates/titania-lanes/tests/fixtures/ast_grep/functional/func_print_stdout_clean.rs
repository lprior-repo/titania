use std::fmt::Write;

pub fn render_report(count: usize) -> Result<String, std::fmt::Error> {
    let mut out = String::new();
    write!(out, "count={count}")?;
    Ok(out)
}

pub const NOTE: &str = "println!(\"x\") and print!(\"y\") inside a string literal";

#[cfg(test)]
mod tests {
    #[test]
    fn prints_in_tests_are_exempt() {
        println!("report");
    }
}
