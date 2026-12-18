# Tasks

## Phase 1: Implementation

- [x] [serial] Define the packet manifest and language and predicate support matrix. Reuse the C-family export and Rust validation paths. r[upstream_packet.standalone]
- [x] [serial] Bind fresh runs to manifest digests and preserve mismatches, unavailable tools and controls without defect credit. r[upstream_packet.rerun]
- [x] [serial] Gate ready-to-file text on review and offer local link generation only for approved inputs. r[upstream_packet.review]

## Phase 2: Verification

- [x] [serial] Test one admitted predicate per format and refuse a predicate that lacks a standalone driver. r[upstream_packet.standalone]
- [x] [serial] Test matching runs, an unrelated diagnostic, a fixed candidate, a missing compiler and a deliberate control. r[upstream_packet.rerun]
- [x] [serial] Check a reviewed draft, a changed redacted source, an unreviewed draft and link opt-in with the network disabled. r[upstream_packet.review]

Local evidence:
- Six example tests and six Python contract tests passed.
- The C-family deliberate control returned `reproduced_control` with no shareable files.
- CLIF returned `unsupported`. A missing compiler returned `unavailable`.
- A compile-only Rust ICE control returned `reproduced_control`.
- A non-script Rust ICE candidate returned `reproduced`. `inspect`, `approve`, `share` and `compiler-explorer` bound the exact bytes and stayed offline.
