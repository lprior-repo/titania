#[derive(Debug)]
pub struct DiagnosticError {
    pub code: u32,
}

pub fn diagnose(code: u32) -> Result<(), DiagnosticError> {
    if code == 0 { Ok(()) } else { Err(DiagnosticError { code }) }
}
