fn main() {
    println!("{}", corpus_answer::greeting("compiler"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn dependency_result_is_exact() {
        assert_eq!(corpus_answer::answer(), 42);
        assert_eq!(corpus_answer::greeting("compiler"), "Hello, compiler! 42");
        let total: u32 = (0..4).map(|_| corpus_answer::answer()).sum();
        assert_eq!(total, 168);
    }
}
