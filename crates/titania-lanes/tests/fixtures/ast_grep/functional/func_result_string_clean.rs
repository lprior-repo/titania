#[derive(Debug)]
pub enum ParseError {
    Empty,
}

pub fn parse_nonempty(input: &str) -> Result<&str, ParseError> {
    if input.is_empty() { Err(ParseError::Empty) } else { Ok(input) }
}
