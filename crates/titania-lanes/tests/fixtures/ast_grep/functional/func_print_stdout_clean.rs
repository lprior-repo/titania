use std::fmt::Write;

pub fn render_report(count: usize) -> Result<String, std::fmt::Error> {
    let mut out = String::new();
    write!(out, "count={count}")?;
    Ok(out)
}
