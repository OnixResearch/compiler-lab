#[derive(Debug, Clone, Copy, PartialEq)]
struct Point { x: i32, y: i32 }
impl Point {
    fn scaled(self, factor: i32) -> Self { Self { x: self.x * factor, y: self.y * factor } }
}
fn main() { println!("{:?}", Point { x: 2, y: 3 }.scaled(4)); }
