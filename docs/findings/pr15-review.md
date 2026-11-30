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
