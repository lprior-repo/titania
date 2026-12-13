use std::fmt::Write;

#[derive(Debug)]
pub struct DiagnosticError {
    pub code: u32,
}

pub fn diagnose(code: u32) -> Result<(), DiagnosticError> {
    if code == 0 { Ok(()) } else { Err(DiagnosticError { code }) }
}

pub fn render(out: &mut String, code: u32) -> std::fmt::Result {
    write!(out, "eprintln!({code}) is only text here")
}

#[cfg(test)]
mod tests {
    #[test]
    fn prints_in_tests_are_exempt() {
        eprintln!("diagnostic");
    }
}
