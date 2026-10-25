use vstd::prelude::*;

verus! {
fn increment(value: &mut u64)
    requires *old(value) < 10,
    ensures *value == *old(value),
{
    *value = *value + 1;
}
}
