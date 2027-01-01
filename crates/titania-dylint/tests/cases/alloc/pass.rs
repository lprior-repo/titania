#![crate_type = "lib"]

use std::collections::VecDeque;

pub fn empty() -> (Vec<u8>, String, VecDeque<u8>) {
    (Vec::new(), String::new(), VecDeque::new())
}

pub fn empty_macro() -> Vec<u8> {
    vec![]
}

pub struct Buffer;

impl Buffer {
    pub fn with_capacity(_: usize) -> Self {
        Self
    }

    pub fn reserve(&mut self, _: usize) {}
}

pub fn local() {
    Buffer::with_capacity(4).reserve(2);
}

#[cfg(test)]
mod tests {
    #[test]
    fn allocates() {
        assert_eq!(vec![1], [1]);
    }
}
