pub fn value() -> u32 {
    41
}

#[test]
fn value_is_in_range() {
    assert!((41..=42).contains(&value()));
}
