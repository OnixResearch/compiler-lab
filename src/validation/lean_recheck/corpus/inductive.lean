inductive SmallNat where
  | zero : SmallNat
  | succ : SmallNat → SmallNat

theorem inductivePositive : SmallNat.succ SmallNat.zero = SmallNat.succ SmallNat.zero := rfl
