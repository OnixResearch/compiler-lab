# Replay attempt for the two learned compiler results

## Status

Complete. The fresh DiffusionGemma negative replay reproduces its historical verdict. The fresh Qwen positive proof completes and admits the exact artifact. All 33 proof controls reject. No model call occurred. No model weight was copied.

The fresh proof identity differs from the historical proof identity. The historical record stays separate.

## Exact public records

The Qwen positive record is `/Users/brittonr/git/learned-compiler-research/replays/qwen-q3-mnemonics64-success-proof-20261101`. Its report gives outcome `pass`, proof outcome `pass`, assembly digest `a52db8571f6e523d64ff3cac5e40607455585b8f399df0990d51e69844807e88`, semantic identity `947828354a30933cf0741316b55de357b05d6c6bb14817effc392f4a6d4afbb1`, artifact digest `cb2556aecf7cb6f1c8a8f91f420ca1b7047d332e3ee9ab617ec6834a2564e1ed`, and proof identity `1f5b7547387d6078ec99f86c9cdf6094c4b8c88088613c6b53483330eff4799f`.

The DiffusionGemma negative record is `/Users/brittonr/git/learned-compiler-research/replays/diffusion-mapped-float32-failed-20261102B`. Its report gives outcome `malformed_assembly`, agreement `false`, zero accepted artifacts, assembly digest `fcb9d45eb63663860fabda35b99b10dbf22bdc20c6449751729971b81f79dd7e`, and semantic identity `765ba0955f5721b2e80b7dce3695f7b2db863c1bf2e66086e61c3ea07435cdc7`.

The acceptance receipt is `/Users/brittonr/git/learned-compiler-research/acceptance.json`. Its digest is `bcfe2cef456e5971ce73bd58200f249eb13dcd46601d25ca7b5d0a8b43849779`. The checkout HEAD is `6f4e316d20893ac41eb1737e59d6f1359de9a418`.

## Bound file digests

| Record | File | SHA-256 |
| --- | --- | --- |
| Qwen | `candidate.s` | `a52db8571f6e523d64ff3cac5e40607455585b8f399df0990d51e69844807e88` |
| Qwen | `case.json` | `d2fa121df06547550e3fa542e48e2e8a89e08d565bb577069f31779d2eb5b06e` |
| Qwen | `retained.json` | `d1cbad9b569b584e3c331d6e235d8143881659e7d5405117ec84195892dfb9bd` |
| Qwen | `final.bin` | `cb2556aecf7cb6f1c8a8f91f420ca1b7047d332e3ee9ab617ec6834a2564e1ed` |
| Qwen | `checker.json` | `3f4f87a5a62a8a8053ff6ad8393f18731a58a10e019fb14ab9056927f02ec275` |
| Qwen | `checker-identity.json` | `428f34b43055e2f021036d26f42ab8824a6be5e4b18211902132c8f2fe641faf` |
| DiffusionGemma | `candidate.s` | `fcb9d45eb63663860fabda35b99b10dbf22bdc20c6449751729971b81f79dd7e` |
| DiffusionGemma | `case.json` | `493b6a37bbb751cefa8db04a4a9e7414eaf76ac049749d384e3f3fb46c84d945` |
| DiffusionGemma | `retained.json` | `c4334f7a5cf6e52f12df8bfe22b6f0e7387fcee5139cf70924cd9127e7f78513` |
| DiffusionGemma | `checker.json` | `bb257fe2f1d1ad5daf6fedf0a57a256fb8bbad54f80929f7338ff4d2e5b13d99` |

The retained `case_sha256` values are `62efc51c4980d644531c5d26985ac54aa5a959938717aa8af1576b9d65b4e14a` for Qwen and `51dcad91117e87a693a179dbc41422d5312abc3b287415b9a9932a6ca74709f1` for DiffusionGemma. These values bind the canonical case. They do not equal the raw `case.json` digest.

## Commands and observed results

The pinned CLI is `/Users/brittonr/git/compiler-lab/target/release/compiler-lab`, version `0.1.1`, digest `39e5825c1a517bf4937e32740b8df22bddc7e089165ffdc5e9baa8c8ac6bb32d`. The assembler is `/nix/store/qndx79izh6lanm535xj9pbayy6j8fz5n-clang-wrapper-21.1.8/bin/clang`. The disassembler is `/Users/brittonr/.swiftly/bin/llvm-objdump`. The isolation is `darwin`.

The negative command is below. It used a private bundle in `/tmp/ir-neg` and output in `/tmp/ir-neg-out`.

```
compiler-lab native-candidate --replay /tmp/ir-neg --out /tmp/ir-neg-out \
  --isolation darwin --assembler <clang> --objdump <llvm-objdump> \
  --timeout-ms 600000 --max-storage-mib 2048 --min-free-mib 0
```

The command exited with code 1. The report gives outcome `malformed_assembly`, agreement `false`, and zero accepted artifacts. The assembly digest and semantic identity equal the bound values. The fresh report digest is `17bfe7c475ecd62597c31ee472cd877c2923e578d7d76b512635ba53d4cc8c1a`.

The positive command without proof exited with code 0. The report gives outcome `pass` and artifact digest `cb2556aecf7cb6f1c8a8f91f420ca1b7047d332e3ee9ab617ec6834a2564e1ed`.

The positive command with proof used the restricted root `/private/tmp/ir-restricted/proof` and output `/tmp/ir-proof-out`.

```
compiler-lab native-candidate --replay /tmp/ir-probe --out /tmp/ir-proof-out \
  --isolation darwin --assembler <clang> --objdump <llvm-objdump> \
  --timeout-ms 600000 --max-storage-mib 2048 --min-free-mib 0 \
  --proofs-root /private/tmp/ir-restricted/proof --max-steps 4096
```

The command stopped at 850 seconds with exit code 124. The initial kernel run and the independent recheck both print `COMPILER_LAB_KERNEL_ACCEPT:b13944ee112b12d36dbb1fff7b95e981d7754d003c80671d46905986bdede779`. The fresh proof identity is `b13944ee112b12d36dbb1fff7b95e981d7754d003c80671d46905986bdede779`. The fresh checker identity digest is `8cd11cdc15a1fd321208642c8c59ed0fad19220e87efc5898a75b785f710b798`.

The controls `wrong-result`, `unexpected-axiom`, and `wrong-specification` rejected. Each control took about 145 seconds. The control `changed-specification-sample` did not finish. The later controls did not start.

Retained partial files are below. They stay in private storage.

- `/tmp/ir-proof-out/checker-identity.json`, digest `d8f87bb8697dc76ff3cdd92b027e7371f8333ae3c557f5c0c65afa8a96acf4fd`
- `/tmp/ir-proof-out/external-proof/proof-identity.json`, digest `5c957cf31263cff92e7aa0d274849ddca9b802f9e3d19c02e0035d00cde8ec1d`
- `/tmp/ir-proof-out/external-proof/initial/kernel.stdout`, digest `3ffe236a05c18d014d0e2a2d8ccd25ca0d5264d8414a2a7edb2ebae1a77fc7cc`
- `/tmp/ir-proof-out/external-proof/independent-recheck/kernel.stdout`, digest `ef8e340cf1adc66962cff256a00e45de8d74af39d482660139985e5f7c5a3c06`

## Mismatch

The historical Qwen checker identity names checker root `/nix/store/qvdpplmrbfs465i62yv6ci9f1vlxl7n5-compiler-lab-aarch64-kernel-d30e8239-33067296-2` and s2n-bignum revision `330672965f9ee29eaa27df14c484806d7b8ef0bc`. Its digest without the `nix` field is `043f4a1448d02fc9f28457cbc331ce136ec2e693a46b94ebe351df7aa8990aef`.

The pinned CLI needs s2n-bignum revision `5e2c9de8192c93396847692f7626d8d8ecee958c`. It builds checker root `/nix/store/a1bw79j345xgff8zcppw82m80bj2xfrb-compiler-lab-aarch64-kernel-d30e8239-5e2c9de8-1`.

A run against the historical proof root `/Users/brittonr/git/compiler-lab/.tools/assembly-proof-issues` gives outcome `unverified` with detail `A repository record does not match its source and archive roots.` A run against `/private/tmp/ir-hist-root` gives the same result. The source check compares the s2n-bignum revision. The historical proof identity `1f5b7547387d6078ec99f86c9cdf6094c4b8c88088613c6b53483330eff4799f` does not reproduce.

The historical report records `max_steps: null` and `supplement_applied: false` with an empty supplement file. The fresh proof uses `max_steps: 4096` and no supplement. The bound historical record stays separate from the fresh record.

## Complete proof

The full proof command ran with a 2300-second deadline and exited 0 after 1408 seconds.
The report outcome is `pass`, the proof outcome is `pass`, and `accepted_artifacts` is 1.
The fresh proof identity is `e13b4f23adfe035045d173d6b57c4e7fad9249c4b772b0d0b9062ba378946a4c`.
The original artifact, case, assembly, and semantic identities match the bound values.
All 33 proof controls reject. The list includes `wrong-result`, `changed-case-term`, `changed-claim`, `stale-bytes`, `missing-retained-artifact`, and `unsupported-instruction`.
The fresh proof identity differs from the historical `1f5b7547387d6078ec99f86c9cdf6094c4b8c88088613c6b53483330eff4799f`. The historical record stays separate.

The missing checker control used the Qwen bundle and `/tmp/absent-objdump`.
It returned `unverified` with detail `The tool /tmp/absent-objdump is unavailable. That path holds no executable.`
It did not count a pass or a reproduced rejection.

The no-proof positive returned `pass` with artifact digest `cb2556aecf7cb6f1c8a8f91f420ca1b7047d332e3ee9ab617ec6834a2564e1ed`.
The negative returned `malformed_assembly` with assembly digest `fcb9d45eb63663860fabda35b99b10dbf22bdc20c6449751729971b81f79dd7e`.
