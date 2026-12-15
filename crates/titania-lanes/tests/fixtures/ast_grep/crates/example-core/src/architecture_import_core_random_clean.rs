pub fn next_seed(seed: u64) -> u64 {
    seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1)
}

pub const NOTE: &str = "use rand::thread_rng; in a string";
