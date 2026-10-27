// This suffix extends an exact copy of Terrane constant_folding.rs.
// The original source and its MPL-2.0 license remain in the evidence bundle.
// This contract covers only the six shared word operations.

verus! {

pub fn compiler_lab_arithmetic_bridge(opcode: u8, a: u64, b: u64) -> (result: ConstLat)
    requires
        opcode == OPCODE_ADD || opcode == OPCODE_SUB || opcode == OPCODE_MUL
            || opcode == OPCODE_AND || opcode == OPCODE_OR || opcode == OPCODE_XOR,
    ensures
        result == ConstLat::Const(
            if opcode == OPCODE_ADD { a.wrapping_add(b) }
            else if opcode == OPCODE_SUB { a.wrapping_sub(b) }
            else if opcode == OPCODE_MUL { a.wrapping_mul(b) }
            else if opcode == OPCODE_AND { a & b }
            else if opcode == OPCODE_OR { a | b }
            else { a ^ b }
        ),
{
    let result = fold_expr(opcode, a, b);
    proof {
        if opcode == OPCODE_ADD {
            assert(u64_wrapping_add_spec(a, b) == a.wrapping_add(b)) by(bit_vector);
        } else if opcode == OPCODE_SUB {
            wrapping_sub_matches_spec(a, b);
        } else if opcode == OPCODE_MUL {
            wrapping_mul_matches_spec(a, b);
        }
    }
    result
}

}
