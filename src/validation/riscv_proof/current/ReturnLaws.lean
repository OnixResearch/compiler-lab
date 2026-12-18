import EarlyReturn
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem

theorem return_unchanged (ra : BitVec 64) (hRa : ra &&& 3#64 = 0#64) :
    BitVec.update ra 0 0#1 = ra := by
  have h1 : ra &&& 1#64 = 0#64 := by
    calc
      ra &&& 1#64 = ra &&& (3#64 &&& 1#64) := by rfl
      _ = (ra &&& 3#64) &&& 1#64 := (BitVec.and_assoc ra 3#64 1#64).symm
      _ = 0#64 := by
        rw [hRa]
        rfl
  have hsplit : ra &&& ~~~(1#64) = ra := by
    simpa only [BitVec.or_not_self, BitVec.and_allOnes, h1, BitVec.zero_or] using
      (BitVec.and_or_distrib_left (x := ra) (y := 1#64) (z := ~~~(1#64))).symm
  change ~~~(1#64) &&& ra ||| 0#64 = ra
  rw [BitVec.or_zero, BitVec.and_comm]
  exact hsplit

theorem return_alignment (ra : BitVec 64) (hRa : ra &&& 3#64 = 0#64) :
    (BitVec.update ra 0 0#1).toNat % 4 = 0 := by
  rw [return_unchanged ra hRa]
  have h : ra.toNat &&& 3 = 0 := by
    simpa only [BitVec.toNat_and, BitVec.toNat_ofNat] using congrArg BitVec.toNat hRa
  change ra.toNat % (2 ^ 2) = 0
  rw [← Nat.and_two_pow_sub_one_eq_mod]
  exact h


@[simp] theorem cleared_return_bit (target : BitVec 64) :
    Sail.BitVec.access (Sail.BitVec.update target 0 0#1) 0 = 0#1 := by
  simp [Sail.BitVec.access, Sail.BitVec.update, Sail.BitVec.updateSubrange']

theorem aligned_bit0 (ra : BitVec 64) (hRa : ra &&& 3#64 = 0#64) :
    Sail.BitVec.access ra 0 = 0#1 := by
  have h := congrArg (fun v : BitVec 64 => Sail.BitVec.access v 0) hRa
  simpa [Sail.BitVec.access] using h
theorem aligned_bit1 (ra : BitVec 64) (hRa : ra &&& 3#64 = 0#64) :
    Sail.BitVec.access ra 1 = 0#1 := by
  have h := congrArg (fun v : BitVec 64 => Sail.BitVec.access v 1) hRa
  simpa [Sail.BitVec.access] using h

theorem jump_to_aligned (ra : BitVec 64)
    (h0 : Sail.BitVec.access ra 0 = 0#1)
    (h1 : Sail.BitVec.access ra 1 = 0#1) :
    jump_to ra = (do set_next_pc ra; pure (.Retire_Success ())) := by
  simp [jump_to, ext_control_check_pc, h0, h1, bit_to_bool,
    bind, pure, andM, bool_bit_backwards, RETIRE_SUCCESS,
    liftM, MonadLiftT.monadLift, MonadLift.monadLift,
    sail_assert, Sail.ArchSem.PreSail.sail_assert,
    SailME.run, Sail.ArchSem.PreSail.PreSailME.run,
    Sail.ArchSem.FreeM.bind, Sail.ArchSem.FreeM.liftM,
    Sail.ArchSem.PreSail.instMonadLiftPreSailMPreSailME]
@[simp] theorem return_zero_extension :
    _root_.BitVec.signExtend 64 (0#12) = 0#64 := by rfl
end CompilerLabCurrent
