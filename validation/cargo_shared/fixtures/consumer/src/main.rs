fn main() {
    let base = shared_answer::answer();
    let featured = if cfg!(feature = "extra") { 100 } else { 0 };
    let build: u32 = env!("LAB_BUILD_VALUE").parse().unwrap();
    let macro_value: u32 = lab_macro::lab_value!();
    println!("{}", base + featured + build + macro_value);
}
