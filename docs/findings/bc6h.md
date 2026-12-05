# Native BC6H reconstruction

BC6H is reconstructed natively in Rust, including all 14 modes, both region
counts, 32 two-region partitions, signed endpoint deltas, separate endpoint
and index references, pre-chunk presets and a bounded 256-block history ring.
The output is exact BC6H block bytes in stored Gfx10 order. Invalid controls,
malformed entropy, wrong sizes, nonzero trailing padding and unavailable
predictors are errors. There is no replacement-colour or guessed-preset path.

## APIs and exports

- `bc6h::decode(chunk, unpacked_len, &tables)` reconstructs a BC6H chunk.
- `bc6h::assemble(&lanes, &tables)` accepts checked, equal-length entropy lanes.
- `decode_chunk_with_bc6h_tables(..., Some(&tables))` and
  `texture_mip0_with_bc6h_tables(..., Some(&tables))` retain the generic APIs.
  Existing entry points use the bundled histories automatically. Explicit
  caller tables replace those defaults, including any unavailable entries.
- `pixels::bc6h_block_half` returns RGB half-float bit patterns.
  `pixels::bc6h_to_rgba` / `blocks_to_rgba` produce approximate previews.
- `decode-bc6h`, `symbols`, `scan`, `bench` and `ttpf-export` support BC6H.
  `--bc6h-tables FILE` overrides `BCPACK_BC6H_TABLES`. Overrides are loaded only
  when reconstructing BC6H; `symbols` and non-BC6H operations do not load them.

DDS preserves DXGI 94/95/96 and native HDR blocks. PNG uses a Reinhard tone map
and a 1/2.2 display transfer, clips negative light to zero, and tags the display
preview as sRGB. The byte-exact half-float API and DDS are the fidelity paths;
PNG is intentionally an 8-bit preview. Reserved *ordinary BC6H block modes*
produce opaque black as the public BC6H format requires. Undefined *BCPack
control codes* are rejected during reconstruction.

Texture export supports full mip-chain DDS for 2D textures, arrays and cubemaps,
with selected mip, slice and face DDS/PNG output; see
[texture export](texture-export.md). Volumes remain unsupported. The BC6H implementation's export
checks exposed and fixed a single-mip layout bug: small
allocations can live entirely in the mip tail even if only one mip is exposed.
Boundary tests cover the tail-fit threshold for 8- and 16-byte BC formats.

## Bundled tables

`data/bc6h.json` contains 255 endpoint presets, 255 index presets and the neutral
slot zero. `Tables::default_table()` parses the embedded file once;
`Tables::default()` returns an owned copy. Normal library and CLI decoding use
these defaults automatically, using the packaged JSON data.
`Tables::empty()` deliberately retains only the neutral slot for callers/tests
that need a partial table. References to absent entries are still errors.

The JSON uses the same `"source": "reference decoder tables"` label as the
other reference tables.

For reference, the compact BC6H section starts at byte 33612 and contains
255 records of 58 bytes:

| Offset | Stored field |
|---|---|
| 0 | Endpoint mode byte |
| 1 | Twelve little-endian u16 endpoint fields, endpoint-major |
| 25 | Index precision mode, 1..14 |
| 26 | Sixteen little-endian signed i16 index samples |

The endpoint fields are already aligned to 16 bits. The JSON arranges these
endpoint-major records into three RGB rows of four fields. Index modes 1..10
store three-bit predictors and are shifted left once; modes 11..14 store
four-bit predictors. Normalized index values must fit -8..7. The format-defined
neutral slot is prepended to both arrays.

`--bc6h-tables FILE` or `BCPACK_BC6H_TABLES` selects an explicit override. A
partial override never silently mixes with the bundled histories.

The JSON schema is `bcpack-bc6h-tables-v1`: `endpoints` and `indices` are each
arrays of 256 entries. A non-null endpoint entry is three RGB rows of four
unsigned 16-bit prediction-domain fields. A non-null index entry is 16 signed
four-bit-aligned values in -8..7. Slot zero must contain the neutral all-zero
state. The `source` metadata is `"reference decoder tables"`.
The Rust loader validates the shape and values of explicit JSON overrides.

## Reconstruction details

The algorithm is adapted from gta6x's MIT implementation. Public BC6H field
layouts and HDR arithmetic are adapted through gta6x from bcdec (MIT/Unlicense).
The accompanying source-code license notices are retained. The presets are
BCPack format data read from the compact container as documented above.
No pre-existing bundled dictionaries are changed.

The public block layout is described by
[Microsoft's BC6H format documentation](https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc6h-format).
BCPack prediction is separate: predictors stay in the emitted-field domain,
including the high base-field segments, until the BC6H block is written.
Endpoint histories from one-region modes retain the derived extra fields needed
by later two-region blocks. Index histories retain signed precision and omitted
anchor bits across region/precision transitions. The ordinary BC6H pixel decoder
performs inverse endpoint transforms and reverse-bit reads where required.

## Reproduced validation

All observations below were generated locally. No game chunks, decoded game
blocks, textures, DLL binaries or private paths are included. The new bundled
data consists only of the normalized BC6H presets described above.

- 268/268 BC6H chunks across six available pools, decoded using bundled defaults
  with no override file or environment variable, matched gta6x's authenticated
  SDK-profile reconstruction, covering 82,935,808 output bytes. This includes
  the three previously recorded identities, which also match their saved SDK
  hashes. The broader replay is evaluation, not a fitted-table holdout claim.
- 70/70 authored black-box reference probes matched Rust and gta6x across all
  modes, multiple partitions and presets.
- 8,052 authored reconstruction cases matched gta6x: 324 mode/partition cases,
  3,570 endpoint-only presets, 3,570 index-only presets and 588 transitions.
- 2,800 ordinary blocks matched exact half-float output for each signedness;
  the same 2,800 blocks matched preview pixels for each signedness. This caught
  and fixed tiny negative HDR values rounding to negative rather than positive
  zero in the first Rust draft.
- Three real texture exports (512x512, 256x256, 16x16) matched DDS block payloads
  and PNG pixels after the single-mip tail correction.
- Five mip comparisons against plain lower mips matched the SDK-profile scores;
  wrong-order negative controls were worse in every case. This checks order
  consistency, not an exact high-resolution image oracle.
- Bundled endpoint/index arrays match the independent reference profile.
- Existing split/capture lock hashes are unchanged. No table fitting or pool
  promotions were performed. Synthetic fixtures are authored independently of
  game data and proprietary preset values.

The synthetic benchmark covers all six formats, including BC6H preset and
in-chunk predictions, using generated streams. These are synthetic performance
measurements rather than retail throughput claims.

```sh
cargo test --locked --all-targets
cargo test --locked --release
cargo test --locked --no-default-features
cargo test --locked --no-default-features --features ttpf
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt -- --check
python3 -I tests/bc6h_replay.py
cargo run --locked --release --example synth_bench
```

For private replay, `tools/retail/bc6h_check.py` reads a
`bcpack-bc6h-cases-v1` manifest with a `cases` array. Each case provides `chunk`
(relative to the manifest or absolute), `out_size` (positive multiple of 16)
and an expected lowercase `sha256`. The tool uses bundled defaults unless `--tables FILE` is supplied, and clears
the table environment variable so replay is explicit. It compares outputs without
fitting or modifying tables; nonmatches and refusals return a failure status.

```sh
python3 tools/retail/bc6h_check.py --bcpack target/release/bcpack \
  --manifest /path/to/private-cases.json
```

## Independent pixel check, 2026-12-02

Both unsigned and signed RGB half-float output matched Microsoft's DirectXTex
CPU decoder on 10,240 synthetic blocks each, including every five-bit prefix.
This checks public BC6H block-to-pixel arithmetic independently of the
BCPack tables and entropy layer. See [pixel precision and validation](pixel-validation.md)
for the pinned reference, generation method, display conventions and limits.
