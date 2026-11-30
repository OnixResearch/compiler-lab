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

---

## 4. `GPU-HW-45C/D` Hardening Update (`708957c7..8d468a8d`, Closed All Round-1 & Round-2 Audit Findings)

Following two independent security/soundness audits (`claude-fable-5-2` + `gpt-6.2-astra`), `GPU-HW-45C/D` hardened every boundary to hostile-loader standards:

- **Data-Only Carrier (`noble-pcc-btv/v2`):** Deleted `lean_proof_tactic` completely (zero producer-supplied Lean syntax; any v1 note or smuggled tactic/extra key fails closed with `E_PCC_UNTRUSTED_TACTIC_FORBIDDEN`). Consumer reconstructs the fixed proof script from typed bytes + parsed SSA constructors only, runs sandboxed Lean 4.35 (`env_clear()`, hard `30 s` timeout, `64 KiB` note / `4 KiB` `.text` / `32 KiB` SSA caps), and verifies `ConstantInfo.type` + `Lean.collectAxioms` programmatically with a fail-closed positive sentinel `NOBLE_PCC_AUDIT_OK:[...]` (`E_PCC_MISSING_AUDIT_SENTINEL`).
- **Complete Loader-View ELF64 Binding:** Requires `PT_DYNAMIC` + `DT_SYMTAB`/`DT_STRTAB` matching `SHT_DYNSYM`/`.dynstr` and exact executable `PT_LOAD` backing bytes (`E_PCC_LOADER_VIEW_MISMATCH`); rejects `W+X` `PT_LOAD` (`E_PCC_WX_SEGMENT`), overlapping `PT_LOAD` (`E_PCC_OVERLAPPING_PT_LOAD`), multiple `PF_X` segments (`E_PCC_MULTIPLE_EXEC_SEGMENTS`), `DT_NEEDED` (`E_PCC_DT_NEEDED_FORBIDDEN`), `DT_INIT`/`.init_array` (`E_PCC_UNVERIFIED_INIT_ARRAY`), `DT_FINI`/`.fini_array` (`E_PCC_UNVERIFIED_FINI_ARRAY`), `DT_TEXTREL` (`E_PCC_TEXTREL_FORBIDDEN`), `DT_RELR` (`E_PCC_RELR_FORBIDDEN`), relocations targeting certified bytes (`E_PCC_RELOC_IN_FUNC`), `STT_GNU_IFUNC` (`E_PCC_IFUNC_FORBIDDEN`), `STB_WEAK`, duplicate symbols, executable `PT_GNU_STACK` (`E_PCC_EXEC_STACK_FORBIDDEN`), and `PT_TLS` (`E_PCC_TLS_FORBIDDEN`).
- **Quantified System V ABI + Intel SDM Poison Flags + Live Silicon Fuzzing (`hw45c-silicon-fuzz-receipt.json`):** Universally quantifies over all 17 `BitVec 64` entry inputs + `Option Bool` poison flags (`abiRefines` proves `post.rax = spec`, callee-saved `RBX/RBP/R12–R15` preserved, balanced `RSP' = RSP + 8`, intact return slot, fail-closed on poison flag reads). Live AMD x86_64 silicon fuzzer verified **`16,020` CPU-vs-Lean `#eval` checks across 353 snippets (`45/45` real Clang `-O3` functions) + `59,437` defined flag-bit checks + `1,229` `llvm-objdump` decode lengths: `0 mismatches`**.
- **Zero-`dlopen` W^X Execution & 29/29 Hostile Red-Team Suite (`hw45-pcc-btv-receipt.json`):** `26/26` `-nostdlib` `.pcc.so` ELFs proved (`848 ms` mean) & verified (`851 ms` mean, `0 sorryAx`), **`312/312`** native test vectors executed directly on `verify-elf-pcc`'s returned `verified_text_bytes_hex` via strict W^X `mmap(RW) -> memcpy -> mprotect(RX)` (`dlopen_used: false`, zero TOCTOU), and **`29/29` hostile red-team attacks REJECTED fail-closed**.
- **Explicit TCB & Scope:** 4-argument, memory-free, loop-free, call-free x86_64 leaf functions; TCB consists of Lean 4.35 kernel, `ofReduceBool` native LRAT checker, `X86_64Sem` decoder/semantics (silicon-fuzzed), SSA-to-term printer, and safe-Rust loader checker.
