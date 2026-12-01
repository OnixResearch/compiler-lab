prelude
import Init.Data.BitVec.Lemmas

namespace ScalarRewriteRules

theorem xorCancel64 (x y : BitVec 64) : (x ^^^ y) ^^^ y = x :=
  calc

    (x ^^^ y) ^^^ y = x ^^^ (y ^^^ y) := BitVec.xor_assoc x y y
    _ = x ^^^ 0#64 := congrArg (fun b => x ^^^ b) BitVec.xor_self

    _ = x := BitVec.xor_zero

end ScalarRewriteRules
