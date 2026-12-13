pub fn port_from_text(raw: &str) -> Result<u16, std::num::ParseIntError> {
    raw.parse::<u16>()
}

pub fn port_or_default(raw: Option<u16>) -> u16 {
    match raw {
        Some(port) => port,
        None => 8080,
    }
}

pub fn port_mapped(raw: Option<u16>) -> u16 {
    raw.map_or_else(|| 8080, |port| port)
}

pub const NOTE: &str = "raw.unwrap_or(0) and unwrap_or_default() appear in this string";
