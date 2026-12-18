mod inner {
    pub fn helper(x: u32) -> u32 {
        x + 1
    }
}

#[derive(Clone, Copy)]
struct Pair {
    left: u32,
    right: u32,
}

fn combine(pair: Pair) -> u32 {
    if pair.left > pair.right {
        pair.left - pair.right
    } else {
        pair.right - pair.left
    }
}

fn wrap<T: Copy>(value: T) -> (T, T) {
    (value, value)
}

extern "C" {
    fn foreign(value: u32) -> u32;
}

pub fn run() -> u32 {
    let pair = Pair { left: inner::helper(2), right: 5 };
    let out = combine(pair) + wrap(7u32).0;
    unsafe { out.wrapping_add(foreign(out)) }
}
