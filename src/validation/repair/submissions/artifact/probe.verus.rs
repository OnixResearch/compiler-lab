use vstd::prelude::*;
verus! {
pub open spec fn lab_spec(x: u64, y: u64) -> u64 {
    let v0 = x;
    let v1 = v0 ^ (y ^ 0u64);
    v1 ^ ((y << 17u32) | (y >> 47u32))
}
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn compiler_lab_probe(x: u64, y: u64) -> (result: u64)
    ensures result == lab_spec(x, y),
        (result & 1u64) == (((x ^ y) ^ ((y << 17u32) | (y >> 47u32))) & 1u64),
{
    let v0 = x;
    let v1 = v0 ^ (y ^ 0u64);
    let result = v1 ^ ((y << 17u32) | (y >> 47u32));
    proof {
        assert(((((x ^ (y ^ 0u64)) ^ ((y << 17u32) | (y >> 47u32)))) & 1u64) == (((x ^ y) ^ ((y << 17u32) | (y >> 47u32))) & 1u64)) by (bit_vector);
    }
    result
}
proof fn lab_samples() {
    assert(lab_spec(0u64, 0u64) == 0u64) by (compute);
    assert(lab_spec(1u64, 1u64) == 131072u64) by (compute);
    assert(lab_spec(18446744073709551615u64, 0u64) == 18446744073709551615u64) by (compute);
    assert(lab_spec(0u64, 18446744073709551615u64) == 0u64) by (compute);
    assert(lab_spec(9223372036854775808u64, 9223372036854775807u64) == 65536u64) by (compute);
    assert(lab_spec(123456789u64, 987654321u64) == 129454288905636u64) by (compute);
}
}
