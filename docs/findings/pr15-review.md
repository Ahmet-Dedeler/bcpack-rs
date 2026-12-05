# PR 15 review verification

Reviewed the CodeRabbit findings on pushed commit `aea9825` against the current
working tree. Review suggestions were checked against implementation behavior;
no external decoder source was consulted.

## BC6H override loading: reproduced and fixed

[Review comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4741958699).
A missing or malformed `BCPACK_BC6H_TABLES` file previously stopped `symbols`
and BC1 decoding during argument parsing, before either command used any tables.
The authored regression failed on that behavior before the fix.

Override resolution is now lazy and restricted to actual BC6H reconstruction.
The file is parsed once per invocation; explicit `--bc6h-tables` still takes
precedence over the environment. BC6H operations still reject missing, invalid,
oversized or incomplete overrides. Tests cover entropy inspection for all six
formats, non-BC6H decoding, BC1 scanning/benchmarking and non-BC6H texture export
with broken BC6H environment paths. Existing flag-precedence tests still pass.

## Descriptor non-tail count: reproduced on authored inputs and fixed

[Review comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4741958718).
The reader accepts a 16-by-16 single-mip descriptor with `non_tail = 1` and no
tail component. A synthetic tile with different bytes at the ordinary origin
and geometric tail origin proved that the exporter read the tail bytes instead
of the declared non-tail mip. A two-mip fixture also exposed incorrect placement
of a declared non-tail prefix before a tail. Both tests failed before the fix.

`mip_chain_with_non_tail` now takes the descriptor's lower bound, and texture
decoding passes it through. Geometry can move the tail later, never earlier.
Counts above the mip count refuse; the geometry-only `mip_chain` API is preserved.
The regressions check both non-tail and tail-only single mips across all six
formats and tile modes 0–3, plus a mixed chain and invalid count.

Two older all-tail fixture builders had hard-coded `non_tail = 1`; their
metadata now declares zero non-tail levels. Their authored bytes and expected
pixel/block results are unchanged. The new fixtures independently test actual
non-tail storage rather than weakening expectations to fit the implementation.

A metadata scan of all 57 local pools examined 353,517 supported single-slice
2D BC descriptors. None placed the geometric tail before `non_tail`; 130,583
matched it and 222,934 started later. Thus the accepted-input defect is proven,
but this scan found no affected game descriptors and establishes no claim of
improved game-texture pixels. These are evaluation observations, not fitting.

## Stale supported-format documentation: already corrected locally

[Review](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#pullrequestreview-6115868619).
The pushed spec still said BC6H was not started. The earlier local documentation
audit already corrected that, and also corrected the obsolete BC3/4/5 and BC7
status. Preserving their old status as the generated suggestion proposed would
have retained false claims; the native implementations and tests exist.

## Validation

- The three new regression tests failed before the code changes and pass after.
- Rust all-targets and release suites: 90 tests each. Decoder-only: 60; `ttpf`
  without CLI: 82. Clippy with warnings denied and formatting checks pass.
- Replayed the existing private per-mip hash manifest: all 22 BCPack-backed
  textures / 188 mips across all six codecs still match. No hashes were updated.
- Seven existing split-file hashes remain unchanged. No game data is added and
  no fitting or pool promotion is performed.


## Follow-up review of dc166c8

The latest eight findings were checked independently against this commit. Seven
were valid; the proposed frozen-match count reduction was based on the earlier
withdrawn BC1 ranks and does not apply to the current tables. The two older code
findings above remain fixed, and the spec no longer says BC6H is unimplemented.

### Python explicit-window dependencies: reproduced and fixed

[Comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743538958).
A synthetic stream references an unavailable endpoint slot loaded from JSON and
passed explicitly into `decode_bc1`. Before the fix, it returned bytes. The new
regression failed because no exception was raised. `load_window` now retains
`None` for unavailable slots, alongside its existing known-entry mask. Diagnostic
assembly propagates the unknown dependency; strict decoding refuses it. An unused
unavailable slot still permits decoding, and a known all-zero preset remains valid.
The existing default-window refusal and index-history checks still pass.

### BC6H cache selection: reproduced and fixed

[Comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743539007).
An authored BC6H stream needs endpoint preset 1. Tables A provide it; tables B do
not. A fresh B decoder refuses, but the old reusable decoder retained the cached
A chunk when switched to B. The regression failed before the fix and now checks
refusal, byte accounting, unchanged-table reuse, retention of plain/BC1 cache
entries, LRU eviction and successful reconstruction after switching back to A.
Changing the table selection evicts only decoded BC6H chunks.

### Repeated extent walks: measured and fixed

[Comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743539022).
The repeated work is real: every selected mip formerly rebuilt its layout and
walked the whole declared allocation. `prepare(tex)` now validates once and returns
a decoder-bound `PreparedTexture` view. Chain/array helpers and the CLI reuse it;
standalone requests still prepare and validate the full extent. A missing final
slice still refuses before an early selection can be decoded.

A caller-local release benchmark used a 256-by-256 BC1 array with 1,024 surfaces,
nine mips, 11,264 stored 4-KiB chunks and 44,752,896 output BC bytes. Three runs
before the change took 2.527, 2.639 and 2.634 seconds; after, 0.076, 0.072 and
0.063 seconds. Median time fell from 2.634 to 0.072 seconds (about 36.5 times
faster). This measures that synthetic stored-array workload, not BCPack entropy
throughput or general game-export performance. Existing authored and game payload
checks preserve the output bytes.

### Fixture ownership: verified and fixed

[Comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743539036).
The old helper called `fs::write` on a predictable path without exclusive creation.
It could overwrite an existing file. Fixtures now exclusively create a directory,
retry existing names, and keep inputs and derived outputs inside it. Shared RAII
ownership removes the directory after its last fixture handle drops. A regression
checks separate ownership, derived-output lifetime and cleanup during unwinding.

### DDS replay FourCC flags: reproduced and fixed

[Comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743539044).
The replay checker accepted both legacy and DX10 fixtures with `DDPF_FOURCC`
cleared. The new rejection assertions failed before the fix. Valid fixtures now
set the flag, and the checker requires it before interpreting either FourCC.

### Documentation: two valid findings corrected

- [BC6H scope](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743538923):
  the old findings page still refused arrays/cubes. It now matches the implemented
  export paths; volume export remains unsupported.
- [Single-mip compatibility](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743538943):
  the geometry-only BC1 helper may now select a nonzero tail origin. The API and
  export documentation explain this behavior and direct non-tail callers to the
  explicit `mip_chain_with_non_tail` API.

### Match-count reduction: disproven on the current commit

[Comment](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#discussion_r4743538970).
The old audit needed a private override for one BC1 identity while four quadrant
ranks were unavailable. Those ranks were corrected before dc166c8. Replaying all
392 existing frozen identities with current bundled tables matches every recorded
reference hash, including all three BC1 identities: BC1 3, BC3 3, BC4 77, BC5 13,
BC6H 268 and BC7 28. No override was passed. The additional 52 BC1 identities also
match freshly reconstructed SDK-profile-backed gta6x blocks with bundled Rust
tables, preserving all 52 recorded output hashes. Thus 444 distinct matching
inputs remains accurate. README wording now separates the frozen hashes from the
52 additional reference comparisons; the count is not reduced to 391.

### Follow-up validation

- Rust default/release suites: 98 tests each; decoder-only: 60; `ttpf` without
  CLI: 89. Clippy with warnings denied and formatting checks pass.
- Python audit: eight tests; DDS replay checker: three; BC6H replay: one;
  reference selftest: two frozen synthetic vectors.
- Existing private texture manifests replay unchanged: 22 single-surface textures
  / 188 mips plus 24 arrays/cubes / 3,314 mip subresources. Reference agreement is
  with the recorded SDK-profile-backed gta6x observations, not hardware coverage.
- All seven frozen split-file hashes are unchanged. No table values, fitted
  observations or game bytes are added, and no GPL implementation was consulted.


## Human feedback, 2026-12-02

### RDS5 final interval: reproduced and corrected

[Review](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#pullrequestreview-6142647041).
The unconditional `header_count - 1` dropped the final interval in a true
sentinel-only table. A two-row authored store returned zero chunks instead of
one. A second negative control showed that a nonzero final row was silently
ignored. Both new assertions failed before the correction.

The reader now retains the final sentinel and excludes at most one exactly-zero
trailing row. It also preserves the existing ETPF boundary profile: when the
index occupies the final counted slot, that slot is not a table row. A naive
zero-row-only change rejected an existing store during compatibility checking;
that intermediate behavior was not retained. The same framing was independently
established from a pre-existing discovery pool's header and index magic, then
covered by an authored alignment-boundary fixture. Earlier or larger overlap is
rejected. In-table nonzero rows are never discarded simply because they are last.

Tests cover one/multiple chunks, both table terminations, memory and seek
readers, missing/repeated markers, partial-zero rows and index overlap. The old
fixture allowing arbitrary data after a supposed sentinel is replaced by
explicit framing tests. Checked physical/virtual extents and padding remain in
force for every retained interval.

The final census opens all 57 caller-local stores, retaining 1,026,833 chunks
and matching the existing reader's chunk counts and virtual end positions.
54 stores have an extra zero row; three end at the declared ETPF boundary.
True sentinel-only count semantics have authored coverage, rather than a claim
of a third real-data profile in this package. This is a compatibility census,
not new independent holdout accuracy or additional table-fitting evidence.
Frozen roles remain unchanged; only discovery headers were used to investigate
the boundary rule.

### BC6H pixel comparison: independently expanded

[Report](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#issuecomment-7338014952).
Built Microsoft's MIT DirectXTex and compared native BC6H to its CPU decoder:
10,240 unsigned and 10,240 signed synthetic blocks, with random data and all
five-bit prefixes, match every RGB half bit exactly. This independently covers
signed BC6H as well; it does not verify BCPack entropy, tables or their provenance.
No BC6H arithmetic or preset change was necessary.

### Preview rounding and SNORM: clarified, not replaced

[Report](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#issuecomment-7338231408).
The reported BC1/BC3 one-byte software differences are reproducible, and the
existing bit-replicated RGB565 preview convention is retained. BC4/BC5 UNORM
also differ from float-based DirectXTex previews by at most one in the tested
random sample; BC7 matches exactly. The README now distinguishes native-block
hashes from pixel output, and the module/spec state the actual rounding rules
without claiming identical behavior from every reference decoder or GPU.

The report excludes SNORM; it does not establish a signed-decoding defect.
BC4/BC5 SNORM was already implemented. An exhaustive check of all 65,536 BC4
endpoint pairs / eight codes agrees with an independent exact rational reference
for both signednesses and with gta6x's palette logic. The latter is consistency,
not an independent implementation. Fractional interpolation and the permitted
(-127,-128) comparison policy are pinned by authored BC4/BC5 regressions.
The DirectXTex comparison documents its ordinary one-byte rounding differences
and the exceptional endpoint pair separately. No pixel arithmetic changed.

Full methods, counts and limits are in [pixel validation](pixel-validation.md).
The external reports' exact corpora, Windows texconv build and hardware results
were not reproduced, so their measurements are not added to the README as our
own checks.

### Final validation

- Default and release Rust suites: 106 tests each. Decoder-only: 63; TTPF without
  CLI: 97. Strict all-target/all-feature Clippy and formatting checks pass.
- Python audit: eight tests; DDS checker: three; BC6H checker: one; reference
  selftest: both historical synthetic vectors pass.
- All 392 frozen chunk hashes still match with bundled tables: BC1 3, BC3 3,
  BC4 77, BC5 13, BC6H 268, BC7 28.
- Existing full-chain exports match recorded hashes for 22 single-surface
  textures / 188 mips and 24 arrays/cubes / 3,314 mip subresources.
- All seven frozen split-file hashes are unchanged. No table edits, game data,
  GPL source or decoder-precision substitutions were introduced. No commit,
  push or PR comment was made during this audit.
