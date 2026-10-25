use vstd::prelude::*;
verus! {
fn last_push_wrong() -> (result: Vec<u64>)
    ensures
        result@.last() == 3,
{
    let mut result = Vec::new();
    result.push(3);
    result.push(7);
    result
}
}
