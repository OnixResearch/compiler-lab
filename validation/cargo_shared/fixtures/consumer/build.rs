fn main() {
    println!("cargo:rerun-if-env-changed=LAB_BUILD_INPUT");
    let value = std::env::var("LAB_BUILD_INPUT").unwrap_or_else(|_| "0".into());
    println!("cargo:rustc-env=LAB_BUILD_VALUE={value}");
}
