#![crate_type = "lib"]

use std::{
    collections::{BinaryHeap, VecDeque},
    vec::Vec as Buffer,
};

pub fn boxed() -> Box<u32> {
    Box::new(42)
}

pub fn buffers(n: usize) -> (Buffer<u8>, String) {
    (Buffer::with_capacity(n), String::with_capacity(n))
}

pub fn heap(n: usize) -> BinaryHeap<u8> {
    BinaryHeap::with_capacity(n)
}

pub fn reserve(queue: &mut VecDeque<u8>, text: &mut String) {
    queue.reserve(1);
    String::reserve_exact(text, 4);
}

pub fn vectors(n: usize) -> (Vec<u8>, Vec<u8>) {
    (vec![1, 2], vec![0; n])
}

pub fn owned(s: &str) -> String {
    String::from(s)
}
