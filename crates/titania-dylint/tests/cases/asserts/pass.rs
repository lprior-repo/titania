#![crate_type = "lib"]

const _: () = assert!("&& ||".len() == 5, "{}", if true || false { "ok" } else { "bad" });

pub fn ready(left: bool, right: bool) -> bool {
    left && right
}

#[cfg(test)]
mod tests {
    #[test]
    fn checks() {
        let ready = super::ready(true, true);
        assert!(ready && ready);
        debug_assert!(ready);
    }
}
