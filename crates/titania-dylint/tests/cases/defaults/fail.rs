use core::default::Default as Initial;

#[derive(Default)]
pub struct Policy {
    pub level: u8,
    pub limit: u8,
}

pub fn qualified() -> Policy {
    <Policy as core::default::Default>::default()
}

pub fn aliased() -> Policy {
    Initial::default()
}

pub fn updated() -> Policy {
    Policy { level: 7, ..Default::default() }
}

pub fn fallback(value: Option<Policy>) -> Policy {
    value.unwrap_or_default()
}

pub fn factory(value: Option<Policy>) -> Policy {
    value.unwrap_or_else(Policy::default)
}
