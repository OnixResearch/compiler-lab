pub fn mix(a: u32, b: u32) -> u32 {
    (a << b) ^ (a >> b)
}

pub fn nested(a: u32, b: u32, c: u32) -> u32 {
    (a << b) >> c
}
