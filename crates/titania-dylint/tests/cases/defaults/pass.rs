pub struct Policy(pub u8);

impl Policy {
    pub fn default() -> Self {
        Self(7)
    }
}

pub fn explicit() -> Policy {
    Policy::default()
}

pub trait Choice {
    fn default(self) -> u8;
}

pub fn chosen(value: impl Choice) -> u8 {
    value.default()
}
