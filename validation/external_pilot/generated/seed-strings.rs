fn label(name: &str, count: usize) -> String {
    let mut text = String::from(name);
    if count == 0 {
        text.push_str(": empty");
    } else {
        text.push_str(": full");
    }
    text
}
fn main() { println!("{}", label("items", 2)); }
