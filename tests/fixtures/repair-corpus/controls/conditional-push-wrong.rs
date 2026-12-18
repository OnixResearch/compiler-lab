use vstd::prelude::*;

verus! {
fn conditional_push(flags: &Vec<bool>, values: &Vec<u64>) -> (result: Vec<u64>)
    requires
        flags.len() == values.len(),
    ensures
        result.len() == values.len(),
        forall|k: int| 0 <= k < values.len() ==>
            result[k] == if flags[k] { values[k] } else { 0 },
{
    let mut result = Vec::new();
    let mut index: usize = 0;
    while index < values.len()
        invariant
            index <= values.len(),
            flags.len() == values.len(),
            result.len() == index,
            forall|k: int| 0 <= k < index ==>
                result[k] == if flags[k] { values[k] } else { 0 },
        decreases values.len() - index,
    {
        let value = if flags[index] { values[index] } else { 1 };
        result.push(value);
        index += 1;
    }
    result
}
}
