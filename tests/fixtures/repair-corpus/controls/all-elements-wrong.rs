use vstd::prelude::*;

verus! {
fn all_elements_wrong(arr: &Vec<i32>, element: i32) -> (result: bool)
    ensures
        result == (forall|k: int| 0 <= k < arr.len() ==> arr[k] == element),
{
    let mut index: usize = 0;
    while index < arr.len()
        invariant
            index <= arr.len(),
            forall|k: int| 0 <= k < index ==> arr[k] == element,
        decreases arr.len() - index,
    {
        if arr[index] != element {
            return true;
        }
        index += 1;
    }
    true
}
}
