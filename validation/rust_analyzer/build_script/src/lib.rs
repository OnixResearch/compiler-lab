pub const LAB: &str = env!("LAB_BUILD");

pub fn value() -> &'static str {
    LAB
}
