#![crate_type = "lib"]

pub fn combined(left: bool, right: bool) {
    assert!(left && right);
    core::assert!(!(left || right));
}

pub fn debug_only(left: bool, right: bool) {
    debug_assert!(left);
    core::debug_assert_eq!(left, right);
    debug_assert_ne!(left, right);
}
