#[inline(never)]
fn apply_mut<F: FnMut(i64) -> i64>(mut function: F) -> (i64, i64) {
    (function(3), function(4))
}
#[inline(never)]
fn apply_once<F: FnOnce() -> String>(function: F) -> String { function() }
fn main() {
    let mut state = std::hint::black_box(5);
    let pair = apply_mut(|value| { state += value; state });
    assert_eq!(pair, (8, 12));
    assert_eq!(state, 12);
    let owned = String::from("closure");
    let text = apply_once(move || owned);
    assert_eq!(text, "closure");
    let offset = std::hint::black_box(9);
    let dynamic: Box<dyn Fn(i64) -> i64> = Box::new(move |value| value + offset);
    assert_eq!(std::hint::black_box(dynamic)(7), 16);
    println!("closures:8:12:closure:16");
}
