use vstd::prelude::*;

verus! {
pub fn identity(value: u64) -> (result: u64)
    ensures result == value,
{
    value
}
}
