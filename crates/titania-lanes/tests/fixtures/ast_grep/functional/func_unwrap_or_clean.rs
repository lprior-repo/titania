pub fn port_from_text(raw: &str) -> Result<u16, std::num::ParseIntError> {
    raw.parse::<u16>()
}

pub fn port_or_default(raw: Option<u16>) -> u16 {
    match raw {
        Some(port) => port,
        None => 8080,
    }
}
