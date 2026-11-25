use vstd::prelude::*;

verus! {

pub fn bounded_add(a: u64, b: u64) -> (result: u64)
    requires
        a < 100,
        b < 100,
    ensures
        result == a + b,
{
    a + b
}

fn main() {}

}
