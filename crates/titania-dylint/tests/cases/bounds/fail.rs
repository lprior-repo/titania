#![crate_type = "lib"]

pub fn open_range() {
    for value in (0..).step_by(2) {
        std::hint::black_box(value);
    }
}

pub fn escaped(open: std::ops::RangeFrom<usize>) -> usize {
    open.map(std::convert::identity).count()
}

pub fn repeated(source: std::iter::Repeat<usize>) {
    source.for_each(|_| {});
}

pub fn cycling(source: std::iter::Cycle<std::vec::IntoIter<usize>>) {
    for value in source {
        std::hint::black_box(value);
    }
}
