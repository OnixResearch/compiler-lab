trait Area { fn area(&self) -> u32; fn doubled(&self) -> u32 { self.area() >> 1 } }
struct Field { width: u32, height: u32 }
impl Area for Field { fn area(&self) -> u32 { self.width * self.height } }
fn main() { println!("{}", Field { width: 2, height: 5 }.doubled()); }
