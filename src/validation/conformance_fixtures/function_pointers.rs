#[inline(never)]
fn add(left: i64, right: i64) -> i64 { left + right }
#[inline(never)]
fn multiply(left: i64, right: i64) -> i64 { left * right }
extern "C" fn difference(left: i64, right: i64) -> i64 { left - right }
#[inline(never)]
fn invoke(function: fn(i64, i64) -> i64, pair: (i64, i64)) -> i64 {
    function(pair.0, pair.1)
}
fn main() {
    let functions: [fn(i64, i64) -> i64; 2] = std::hint::black_box([add, multiply]);
    assert_eq!(invoke(functions[0], (7, 6)), 13);
    assert_eq!(invoke(functions[1], (7, 6)), 42);
    let foreign: extern "C" fn(i64, i64) -> i64 = std::hint::black_box(difference);
    assert_eq!(foreign(7, 6), 1);
    let closure: fn(i64, i64) -> i64 = |left, right| left ^ right;
    assert_eq!(invoke(std::hint::black_box(closure), (7, 6)), 1);
    println!("function-pointers:13:42:1:1");
}
