pub fn direct(value: bool) -> bool {
    value && direct(false)
}

pub fn first(value: bool) -> bool {
    second(value)
}

fn second(value: bool) -> bool {
    value && first(false)
}

pub struct Step;

impl Step {
    pub fn advance(&self, value: bool) -> bool {
        value && self.advance(false)
    }
}
