import Mathlib.Data.Int.Basic

namespace CompilerLab.ArgFree

-- These authored statements need an independent review.
-- They describe choose_odd and its caller-owned final assertion.
-- They do not prove that source execution supplies each loop context.

def unsigned64 (value : Int) : Prop :=

  0 ≤ value ∧ value < 18446744073709551616

def firstIteration (value index : Int) : Prop :=

  unsigned64 value ∧ unsigned64 index ∧ index ≤ 10 ∧ value = 5 + index ∧ index < 10

def firstExit (value index : Int) : Prop :=

  unsigned64 value ∧ unsigned64 index ∧ index ≤ 10 ∧ value = 5 + index ∧ ¬index < 10

def secondIteration (first firstIndex value index : Int) : Prop :=

  firstExit first firstIndex ∧ unsigned64 first ∧ unsigned64 firstIndex ∧

    unsigned64 value ∧ unsigned64 index ∧ index ≤ 10 ∧ value = 15 + index ∧ index < 10

def secondExit (value index : Int) : Prop :=

  unsigned64 value ∧ unsigned64 index ∧ index ≤ 10 ∧ value = 15 + index ∧ ¬index < 10

def firstBoundEntry : Prop := ∀ (_unused : Int), (0 : Int) ≤ 10

def firstStateEntry : Prop := ∀ (_unused : Int), (5 : Int) = 5 + 0

def firstValueRange : Prop :=

  ∀ (_unused value index : Int), firstIteration value index → unsigned64 (value + 1)

def firstIndexRange : Prop :=

  ∀ (_unused value index : Int), firstIteration value index →

    unsigned64 (value + 1) → unsigned64 (index + 1)

def firstBoundPreservation : Prop :=

  ∀ (_unused value index : Int), firstIteration value index →

    unsigned64 (value + 1) → unsigned64 (index + 1) →

      (index + 1) % 18446744073709551616 ≤ 10

def firstStatePreservation : Prop :=

  ∀ (_unused value index : Int), firstIteration value index →

    unsigned64 (value + 1) → unsigned64 (index + 1) →

      (value + 1) % 18446744073709551616 = 5 + (index + 1) % 18446744073709551616

def decrease (index : Int) : Prop :=

  let next := (index + 1) % 18446744073709551616

  (0 ≤ 10 - next ∧ 10 - next < 10 - index) ∨ ((10 - next = 10 - index) ∧ False)

def firstTermination : Prop :=

  ∀ (_unused value index : Int), firstIteration value index →

    unsigned64 (value + 1) → unsigned64 (index + 1) → decrease index

def secondBoundEntry : Prop :=

  ∀ (_unused value index : Int), firstExit value index → (0 : Int) ≤ 10

def secondStateEntry : Prop :=

  ∀ (_unused value index : Int), firstExit value index → value = 15 + 0

def secondValueRange : Prop :=

  ∀ (_unused first firstIndex value index : Int), secondIteration first firstIndex value index →

    unsigned64 (value + 1)

def secondIndexRange : Prop :=

  ∀ (_unused first firstIndex value index : Int), secondIteration first firstIndex value index →

    unsigned64 (value + 1) → unsigned64 (index + 1)

def secondBoundPreservation : Prop :=

  ∀ (_unused first firstIndex value index : Int), secondIteration first firstIndex value index →

    unsigned64 (value + 1) → unsigned64 (index + 1) →

      (index + 1) % 18446744073709551616 ≤ 10

def secondStatePreservation : Prop :=

  ∀ (_unused first firstIndex value index : Int), secondIteration first firstIndex value index →

    unsigned64 (value + 1) → unsigned64 (index + 1) →

      (value + 1) % 18446744073709551616 = 15 + (index + 1) % 18446744073709551616

def secondTermination : Prop :=

  ∀ (_unused first firstIndex value index : Int), secondIteration first firstIndex value index →

    unsigned64 (value + 1) → unsigned64 (index + 1) → decrease index

def finalAssertion : Prop :=

  ∀ (_unused first firstIndex value index : Int), firstExit first firstIndex →

    secondExit value index → value = 25

end CompilerLab.ArgFree
