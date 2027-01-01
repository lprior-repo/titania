pub fn evaluate(value: bool) -> bool {
    left(value) && right(value)
}

fn left(value: bool) -> bool {
    shared(value)
}

fn right(value: bool) -> bool {
    shared(value)
}

fn shared(value: bool) -> bool {
    value
}

#[cfg(test)]
pub mod tests {
    pub fn recursive(value: bool) -> bool {
        value && recursive(false)
    }
}
