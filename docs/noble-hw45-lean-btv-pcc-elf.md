# End-to-End Lean 4.35 Binary Translation Validation & Proof-Carrying ELF (`GPU-HW-45`)

- **Date:** 2026-11-30
- **Source Repository & Commits:** `OnixResearch/noble-lang` (`6c73662f` `GPU-HW-45A`, `08c7481a` `GPU-HW-45B`)
- **Key Artifacts:**
  - `verification/gpu-lower/proofs/NobleSsaSem.lean` (total, UB-free `BitVec 64` semantics for all 12 `noble-ssa/0` ops; 10 proved lemmas; 0 `sorryAx`)
  - `verification/gpu-lower/proofs/X86_64Sem.lean` (raw x86_64 machine-byte decoder & System V AMD64 `BitVec 64` register/flag execution semantics; 5 proved ISA theorems; 0 `sorryAx`)
  - `tools/noble-gpu-lower/src/pcc_elf.rs` (`#![forbid(unsafe_code)]`, `prove-elf-btv` + `verify-elf-pcc` + pure-Rust ELF64 `.note.noble.proof` `SHT_NOTE` embedder)
  - `verification/gpu-lower/milestone-45-pcc-btv.mjs` + `verification/gpu-lower/receipts/hw45-pcc-btv-receipt.json`

---

## 1. Architecture: Removing LLVM (`opt`, `llc`, `clang`) and Alive2 from the TCB

Traditional IR-level verification (`Alive2`) checks `ref.o3.ll ⊑ cand.o3.ll`, leaving the frontend lowerer, `llc` instruction selection/register allocation, linker, and SMT solver inside the Trusted Computing Base.

`GPU-HW-45` closes Links 1–4 simultaneously for supported x86_64 integer kernels via **consumer-reconstructed Binary Translation Validation**:

1. **Untrusted Producer (`prove-elf-btv`):** Compiles `noble-ssa/0` through `noble-gpu-lower` → LLVM 21 `opt -passes=default<O3>` → `llc -O2 -relocation-model=pic -filetype=obj` → `clang -shared` `.so`. Extracts raw `.text` machine bytes for `<fn_name>`, proves equivalence against `NobleSsaSem.evalProgram` in pinned Lean 4.35.0 (`btv_reduce; all_goals bv_decide`), and embeds a `.note.noble.proof` (`schema: "noble-pcc-btv/v1"`) transport note.
2. **Zero-Trust Consumer (`verify-elf-pcc`):** Trusts *nothing* in the compiler, LLVM, Alive2, or `.note.noble.proof`:
   - Reads the actual raw `.text` machine bytes directly from the ELF symbol table + `.text` section (failing closed with `E_PCC_TEXT_MISMATCH` if `.note.noble.proof` disagrees).
   - Independently parses `--expected-ssa` (failing closed with `E_PCC_SPEC_MISMATCH` on mismatch).
   - Mechanically constructs the exact Lean 4.35 target proposition:
     ```lean
     theorem noble_btv_sound (a b c d : BitVec 64) :
       X86_64Sem.execX86Bytes [...] a b c d =
         some (NobleSsaSem.evalProgram ... [a, b, c, d])
     ```
   - Screens hostile tactic syntax (`E_PCC_HOSTILE_TACTIC`), executes pinned Lean 4.35.0, and enforces a strict `#print axioms` allowlist (`propext`, `Classical.choice`, `Quot.sound`, `noble_btv_sound._native.bv_decide.*`; `0 sorryAx`).

---

## 2. Live Verification Results (`hw45-pcc-btv-receipt.json`)

- **Decode coverage across full corpora:** `150/150` real LLVM 21 `opt -O3` + `llc -O2` compiled tasks across T1–T5 (`crossover-corpus-100.json` + `hw44-heldout-paraphrased-50.json`) decode cleanly in `X86_64Sem.lean`.
- **End-to-End ELF Proof & Zero-Trust Verification:**
  - **`26/26` real compiled `.so` ELFs PROVED** (`prove-elf-btv`, mean `633 ms` Lean) and **`26/26` ZERO-TRUST VERIFIED** (`verify-elf-pcc`, mean `637 ms` Lean, `0 sorryAx`), spanning T1–T3 including `10` conditional (`if`/`cmov`/`setcc`) kernels and real LLVM-emitted mnemonics (`leaq/leal`, `imulq`, `shlq/shrq/shll/shrl`, `andl`, `xorl/xorq`, `notq`, `negq`, `movzbl`, `movsbq`, `cmoveq/cmovgeq/cmovgq/cmovleq/cmovlq/cmovsq`, `sete/sets/setg`, `subb`).
- **6/6 Hostile Red-Team Attacks Rejected Fail-Closed:**
  1. 1-byte `.text` bitflip → `E_PCC_TEXT_MISMATCH` (`0 ms`)
  2. Semantic opcode mutation (`add`→`sub` compiled into `.text` + forged `.note.noble.proof` matching the new bytes) → `E_PCC_LEAN_FAILED` (`546 ms`, Lean `bv_decide` refuted with concrete counterexample)
  3. Wrong-proposition `exact True.intro` tactic → `E_PCC_LEAN_FAILED` (`501 ms`)
  4. `sorry` tactic injection → `E_PCC_FORBIDDEN_AXIOM` (`503 ms`, `sorryAx` caught via `#print axioms`)
  5. Custom `axiom evil` injection → `E_PCC_HOSTILE_TACTIC` (`0 ms`)
  6. Spec swap (`T1_02` SSA vs. proved `T1_01` ELF) → `E_PCC_SPEC_MISMATCH` (`0 ms`)

---

## 3. Assurance Tier Policy & "Demote LLVM, Don't Drop It"

Every compiled artifact carries an explicit assurance tier:
- **Tier A — Formally Verified to `.text` Bytes:** x86_64 integer kernels proved by `verify-elf-pcc` (remaining hardening items: fuzz `X86_64Sem` directly against real x86_64 silicon, differentially test `NobleSsaSem` against the Rust/Alive2 models, and bind ABI/caller-memory preservation + `(source_blake3, text_blake3, semantics_ver, checker_ver)` cache keys).
- **Tier B — Bounded IR Verified:** Alive2 IR equivalence plus SSA-level bounds, affine disjointness, and async GPU race-freedom theorems.
- **Tier C — Empirically Validated on Pinned Device/Driver:** PTX / Metal GPU kernels (PTX passes through closed-source `libnvidia-ptxjitcompiler.so` + driver before SASS execution; never labeled "formally verified").

**Backend policy (from `claude-fable-5-2` + `gpt-6.2-astra` review):**
- Keep LLVM as an **untrusted performance plugin** gated by Tier A Binary Translation Validation on production CPU builds; scale past `bv_decide`'s 64-bit `mul` / deep-expression limit by promoting verified algebraic rewrites into **Lean-proved `egglog` e-graph rules** (linear-size equational proofs).
- Build a direct non-optimizing mini-backend only when LLVM `-O3` output causes `>20%` Tier A BTV timeouts/failures (as an always-provable fallback), never a 5–10 person-year CompCert-style verified register allocator.
