#[derive(Debug)]
pub enum ParseError {
    Empty,
}

pub fn parse_nonempty(input: &str) -> Result<&str, ParseError> {
    if input.is_empty() { Err(ParseError::Empty) } else { Ok(input) }
}

pub fn owned_value(input: &str) -> Result<String, ParseError> {
    if input.is_empty() { Err(ParseError::Empty) } else { Ok(input.to_owned()) }
}

pub const NOTE: &str = "Result<u32, String> inside a string literal";
