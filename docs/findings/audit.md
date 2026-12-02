# Decoder audit

This records the original audit. BC6H reconstruction was subsequently added; see
[BC6H implementation and validation](bc6h.md) for current support.

The original RDS5 count-minus-one rule below was subsequently replaced with
bounded handling of sentinel-only tables, optional zero rows and the ETPF index
boundary. See [the follow-up review](pr15-review.md#human-feedback-2026-12-02).
The original measurements remain historical.

This audit changes decoding and validation, without importing external decoder code, game assets or SDK table constants. Existing research splits and historical synthetic vectors are unchanged.

## Corrected behavior

- High-level Rust and Python decode entry points reject unknown endpoint, index, rank and BC7 control dependencies. Diagnostic `assemble` APIs still return placeholder bytes and counts for research; those bytes are not valid decoded output when the counts are nonzero.
- BC1 endpoint and index histories track uncertainty independently. Four bundled quadrant ranks (229, 235, 247, 248) are withdrawn rather than guessed. Quad JSON and the importer preserve null entries; a caller can provide a validated replacement table.
- Flushed intermediate entropy fragments must converge before their state is reset. Non-flushed continuation fragments remain supported. Codec wrappers validate exact positive block sizes, lane alphabets and the reserved BC7 control bit.
- BC7 JSON rejects malformed control fields and null dictionary values carrying purported known bits. Python table import no longer coerces strings, booleans or fractional values into endpoint observations.
- RDS5 header count includes one count outside the chunk table: count minus one table entries describe count minus two chunks and a sentinel. The reader no longer interprets metadata after the sentinel as another entry. Chunk bounds, virtual ranges and zero padding are checked. Zlib chunks require the end marker, valid checksum and exact unpacked length.
- ETPF parsing preserves the non-tail count, full 11-bit array count and resource dimension. Total mips are the stored tail component plus the non-tail count, with a minimum of one. Export rejects unsupported dimensions and tile modes and validates detiling bounds.
- DDS output validates its payload and retains BC1 sRGB/typeless semantics via a DX10 header. Only BC1_UNORM uses legacy DXT1.
- CLI scan returns failure for unreadable stores, refused chunks and emission failures. Unknown options and zero sampling intervals are rejected. BC6H entropy inspection is available through `symbols`; block reconstruction is still unsupported.

## Independent checks

The audit replayed 127 previously recorded chunk identities and their existing discovery/frozen role labels. No tables were fitted and no pools or observations were promoted. The comparison used expected SHA-256 hashes from the independently extracted supported SDK profile; the implementation under audit and its bundled dictionaries were treated as black boxes.

| Mode | Chunks | Result |
|---|---:|---|
| BC1 | 3 | Two matched with bundled tables; one correctly refused a withdrawn rank and matched with a private SDK-only codebook override |
| BC3 | 3 | All matched |
| BC4 | 77 | All matched |
| BC5 | 13 | All matched |
| BC7 | 28 | All matched |
| BC6H | 3 | Explicitly unsupported; no reconstructed output claimed |

Thus 123 bundled-table decodes and one caller-table decode matched, covering 6,504,448 output bytes. This is sample agreement, not exhaustive proof of every table or transition. A separate synthetic probe exercised 256 BC1 ranks in each of four quadrant lanes (1,024 observations); the same four ranks disagreed in every lane, so their bundled values were removed without embedding the SDK alternatives. Private game bytes, table overrides and detailed local reports remain outside this repository.

Whole-texture CLI checks additionally opened two original pools (BC1 and BC5), matched mip-0 DDS payloads against the independent virtual reader/detiler, and produced PNG files with the expected dimensions. The BC1 export required the private codebook override. These are bounded examples, not corpus-wide texture-export validation.

Synthetic regressions cover unknown dependency propagation, malformed fragments and table JSON, exact output sizes, corrupted/truncated zlib checksums, chunk and detiling bounds, metadata fields, sRGB DDS, CLI failures and BC6H symbol inspection. Historical vector hashes are retained through explicitly diagnostic assembly; strict refusal is tested separately rather than regenerating those fixtures.

## Reproduced checks

- `cargo test --offline`: 62 passing tests (including the documentation test).
- `cargo test --offline --release`: 62 passing tests.
- `cargo test --offline --no-default-features`: 46 passing tests.
- `cargo test --offline --no-default-features --features ttpf`: 57 passing tests.
- `python3 -I tests/python_audit.py`: six passing regressions.
- `python3 -I python/bcpack.py selftest`: passed, including both historical synthetic vectors.
- `cargo clippy --offline --all-targets --all-features -- -D warnings` and `cargo fmt -- --check`: passed.
- All four existing private split/capture lock hashes remained unchanged.

## Upstream integration

The audit fixes are rebased on upstream `c23cf5c`, retaining its burst decoder
for DRAIN lanes and PROCESSING lanes holding their last byte. The conflict at
the DRAIN transition keeps both upstream's drain-mask update and the audit's
fallible fragment-convergence check. Reference/fast decoder parity tests cover
fragment boundaries, continuation fragments, malformed input and clock counts.

Upstream's new synthetic benchmark originally requested unsupported BC1
pre-chunk index histories and withdrawn quadrant ranks, causing strict decode
to refuse it. The example now constrains only its generated BC1 workload to
available history and rank entries, then re-encodes it. No decoder check is
relaxed, no missing table value is invented, and the other formats keep their
original generated streams. These BC1 synthetic rates are not directly
comparable with the earlier unconstrained synthetic workload or retail rates.
An example regression checks all five modes at three input sizes.

The integration re-ran the default/release/feature-matrix Rust suites, Python
regressions, formatting and Clippy. The 127 existing chunk observations retained
the same results (123 bundled-table matches, one private codebook override,
three unsupported BC6H cases); two DDS/PNG exports were checked again. Existing
frozen split/capture lock hashes remain unchanged.

## Table provenance

Commit `c55c5fad539644b8cf5a705051df214291763fc0` records importing BC3/4/5/7 dictionaries, BC3 colour ranks and BC7 controls from VIctory. Subsequent history describes correcting the BC1 endpoint window against a reference. Those pre-existing tables were unchanged by the initial audit. BC6H presets from `bcpack-tables.bin` are bundled in `data/bc6h.json`; see [BC6H support](bc6h.md).

The BC1 quadrant table originated in this project's fitting work; its four disagreeing observations were withdrawn. Generated entropy tables remain unchanged and retain their Microsoft silicon-rans notices. At the time of the initial audit, BC6H reconstruction, unresolved BC1 pre-chunk index histories and four unavailable bundled quadrant ranks remained explicit limitations. BC6H reconstruction has since been implemented as documented above.
