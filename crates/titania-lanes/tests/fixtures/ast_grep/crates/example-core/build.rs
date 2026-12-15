fn spin_in_crate_build_script(limit: u32) -> u32 {
    let mut n = 0;
    loop {
        n += 1;
        if n >= limit {
            break n;
        }
    }
}
