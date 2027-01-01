#![crate_type = "lib"]

pub fn bounded(values: &[usize], n: usize, repeated: std::iter::Repeat<usize>) {
    for value in values {
        std::hint::black_box(value);
    }
    for value in (0..).map(std::convert::identity).take(n) {
        std::hint::black_box(value);
    }
    repeated.take(n).for_each(|_| {});
}
