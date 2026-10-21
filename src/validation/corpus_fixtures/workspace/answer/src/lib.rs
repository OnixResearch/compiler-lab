pub fn answer() -> u32 {
    6 * 7
}

pub fn greeting(name: &str) -> String {
    format!("Hello, {name}! {}", answer())
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_answer() {
        assert_eq!(super::answer(), 42);
    }

    #[test]
    fn exact_unicode_text() {
        assert_eq!(super::greeting("世界"), "Hello, 世界! 42");
    }
}
