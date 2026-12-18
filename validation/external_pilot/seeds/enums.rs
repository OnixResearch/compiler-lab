#[derive(Debug)]
enum Shape { Square(u32), Line(u32), Empty }
fn area(shape: &Shape) -> u32 {
    match shape {
        Shape::Square(side) => side * side,
        Shape::Line(length) => *length,
        Shape::Empty => 0,
    }
}
fn main() { println!("{}", area(&Shape::Square(3))); }
