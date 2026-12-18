use vstd::prelude::*;

verus! {
#[verifier::loop_isolation(false)]
fn disjoint(a: &mut Vec<u64>, other: &mut Vec<u64>, count: u64)
    requires
        old(a).len() == 1,
        old(other).len() == 1,
        old(other)[0] <= 10,
        count <= 4,
    ensures
        a[0] == 1,
        other[0] == old(other)[0] + count,
{
    a.set(0, 1);
    let mut i: u64 = 0;
    while i < count
        invariant
            i <= count,
            a.len() == 1,
            a[0] == 1,
            other.len() == 1,
            other[0] == old(other)[0] + i,
        decreases count - i,
    {
        let value = other[0];
        other.set(0, value + 1);
        i = i + 1;
    }
}
}
