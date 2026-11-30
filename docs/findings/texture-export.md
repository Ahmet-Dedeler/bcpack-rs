# BC1 completion and mip-chain export

## Capabilities

BC1 now bundles all 256 quadrant ranks, the 255 reachable endpoint presets and
255 index presets plus the neutral no-reference state. Ranks 229, 235, 247 and
248 use corrected values. Pre-chunk index references read row-major endpoint-line
positions from `data/bc1_index_history.json`, addressed by `(block - distance) & 255`.
Index arithmetic is modulo four in line order (BC1 codes 0, 2, 3, 1). Missing
entries in explicit partial tables still propagate a dependency and strict decode
refuses the chunk. Rust and the Python reference share these data files.

`ttpf-export` writes all declared mips to DDS, largest first. PNG defaults to
mip zero. `--mip N` writes one selected level to either format, using that level's
dimensions. Native BC blocks and DXGI semantics are preserved; no lower mips are
generated. Missing or invalid levels cause an error before writing the output.
The exporter supports 2D BC1/3/4/5/6H/7 textures and arrays with tile modes 0–3,
and dimension-2 cubemaps with snapshot modes 9–12. Volumes remain unsupported.
DDS defaults to all surfaces. PNG defaults to the first surface. `--slice N`
selects a flat stored surface; `--face px|nx|py|ny|pz|nz` selects a cube face,
optionally combined with `--cube N`. Slice selection conflicts with face/cube
selection. A selected face becomes a 2D DDS; a complete selected cube stays a
cube. `--mip` can be combined with any surface selector.

```sh
bcpack ttpf-export pool.ttpf 318 texture.dds
bcpack ttpf-export --mip 2 pool.ttpf 318 mip2.dds
bcpack ttpf-export --mip 2 pool.ttpf 318 mip2.png
```

DDS headers declare the actual mip count and set the mipmap/complex caps when
needed. The linear-size field describes only the largest supplied level. Every
level's BC block length is checked, including small and non-square levels.

The descriptor's `non_tail` count excludes those initial levels from the tail.
Geometry may delay the tail further; zero still permits a single mip to live
in the tail. `ttpf::mip_chain_with_non_tail` accepts this bound explicitly;
`mip_chain` retains its geometry-only behavior for callers without a descriptor.
Compatibility: `mip_chain_bc1` now follows that geometry-only path too. A small
single mip may use a nonzero tail origin, so callers can read different blocks
than with the former always-origin single-mip placement. Callers with a non-tail
descriptor must use `mip_chain_with_non_tail`; pass `non_tail = 1` to keep a
single level at the ordinary origin.
See [PR review verification](pr15-review.md) for the regression evidence.

## Library API and memory

`Store::open` reads the RDS5 chunk table and seeks for requested chunks or ETPF
metadata. It retains an open file handle and synchronizes seek/read operations;
parallel chunk decoding remains possible. `Store::from_bytes` keeps an owned
memory image for embedded callers and synthetic tests. Both paths apply the same
extent, zero-padding, exact zlib output and checksum checks.

`Store` storage is private now: construct it through these methods rather than
struct literals or direct access to the old `data` field. `chunk_bytes` returns
`Cow<[u8]>`: borrowed for memory stores, owned for file stores. Pass `&raw` or
`raw.as_ref()` to consumers expecting a byte slice.

`TextureDecoder` can decode a selected mip or a complete chain and reuse chunks
across textures. `prepare(tex)` returns a decoder-bound `PreparedTexture` view
for repeated selections after one layout/extent validation. Complete chain and
array helpers, and CLI exports, use this path automatically. Standalone selection
still validates the complete allocation, including later slices. Switching BC6H
table references invalidates only cached BC6H chunks; unrelated cached data remains. It uses a 64 MiB LRU cache by default. `set_cache_capacity(0)`
disables retention; oversized chunks are decoded without caching. The limit
covers retained unpacked chunks, not the current decode, returned mip allocations,
DDS serialization or detiling scratch buffers. Tail mips may share one allocation
and are cropped separately. `bcpack_chunks` counts actual decodes, excluding cache
hits; `cache_hits` and `cached_bytes()` expose cache behavior.

```rust,no_run
# fn example() -> Result<(), Box<dyn std::error::Error>> {
use bcpack::{bc1, ttpf, TextureDecoder};
let store = ttpf::Store::open(std::path::Path::new("pool.ttpf"))?;
let textures = store.textures()?;
let window = bc1::Window::default_table();
let quads = bc1::QuadTable::default_table();
let mut decoder = TextureDecoder::new(&store, &window, &quads);
decoder.set_cache_capacity(16 * 1024 * 1024);
let levels = decoder.mips(&textures[318])?;
let blocks: Vec<&[u8]> = levels.iter().map(|m| m.blocks.as_slice()).collect();
let dds = ttpf::dds_mips(&blocks, levels[0].width, levels[0].height, textures[318].dxgi)?;
std::fs::write("texture.dds", dds)?;
# Ok(()) }
```

`texture_mip0` and `texture_mip0_with_bc6h_tables` retain their single-mip behavior.
`texture_mips` provides the default full-chain convenience wrapper. Use
`TextureDecoder::with_bc6h_tables` for an explicit BC6H override. `ttpf::dds` remains
a checked single-level writer; `ttpf::dds_mips` accepts a complete chain or a
validated prefix.

## Arrays and cube snapshots

Ordinary arrays are stored allocation-major, smallest first: all slice tail tiles,
then all slices of each non-tail mip allocation. A surface's source address is
`vstart + place.off * surface_count + place.len * surface`. DDS serialization
reorders this to complete largest-first mip chains per surface.

Cubes store the final complete snapshot as one chain per face. Tile modes 9–12
identify one through four snapshots. The chunk at `first + tile_mode - 9` supplies
the final snapshot's base; `first` must start at the descriptor virtual address.
Each face starts at `base + face * chain_bytes`. All final faces use S4K tiling.
The number of snapshots cannot exceed the mip allocation count. A final snapshot
must fit entirely in the store; selected exports still check the full allocation.
These source-layout rules follow gta6x's existing MIT implementation and were
checked against local game observations; they are not a Microsoft format spec.

DDS arrays and cubes always use DX10 headers, including BC1_UNORM. arraySize counts
surfaces for arrays and six-face groups for cubes. Cube caps include all six faces;
face order is +X,-X,+Y,-Y,+Z,-Z. The top-level linear-size field describes one face
of one element. Public references:
[DX10 header](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-header-dxt10),
[cube file layout](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-file-layout-for-cubic-environment-maps).

Library callers use `TextureDecoder::subresource(tex, mip, surface)` for one mip,
`slice_mips(tex, surface)` for one chain or `subresources(tex)` for all chains.
`mip`/`mips` keep refusing arrays/cubes so existing callers cannot silently discard
surfaces. `ttpf::dds_subresources(&[&[&[u8]]], w, h, dxgi, cube)` accepts complete
surface-major chains with equal mip counts and checked block lengths. A cube must
be square and have a positive multiple of six faces. Existing single-surface DDS
helpers keep their behavior. Collecting all surfaces retains all returned mip and
tiled allocations in memory, in addition to the bounded chunk cache.

## Validation

Reproduced on 2026-11-30:

- Rust default and release suites: 98 passing tests each; decoder-only: 60;
  `ttpf` without CLI: 89. Clippy with warnings denied and formatting checks pass.
- Python reference audit: eight tests; texture replay validation: three tests;
  BC6H replay validation: one test; reference selftest: two frozen synthetic vectors.
- All 256 BC1 quadrant ranks in each of four lanes (1,024 authored blocks) match
  SDK-profile reconstruction. A second 1,300-block authored probe checks preset
  endpoints/indices, residuals, the neutral reference and ring transitions.
- Normalized BC1 index presets agree with the locally extracted SDK profile
  modulo four; quadrant lookup cells agree exactly. Existing endpoint presets
  already matched. Historical diagnostic golden hashes are unchanged: those tests
  now request an explicitly empty history rather than treating placeholder output
  as a successful decode.
- 392 frozen game-chunk identities match their recorded reference hashes with
  bundled defaults: BC1 3, BC3 3, BC4 77, BC5 13, BC6H 268 and BC7 28.
- Another 52 BC1 chunks, one per available pool in the bounded sample, match fresh
  SDK-profile-backed gta6x output. These are evaluation observations, not a new
  fitted or independently frozen holdout. The combined set contains 444 distinct
  chunk identities.
- 22 BCPack-backed 2D textures match gta6x byte for byte across all 188 exported
  mip levels: four textures each of BC1/3/5/6H/7, two BC4. Every case also passes
  selected-lower-mip export. The sample used a 2 MiB allocation ceiling and at
  least three declared mips; it is not exhaustive corpus coverage.
- One seven-mip BC3 export from a 1,765,679,616-byte pool used 8,388,608 bytes peak
  resident memory as reported by macOS `time -l`. This is a single measurement,
  not a general memory ceiling.
- Synthetic tests cover all six formats and tile modes 0–3, multiple chunks,
  shared tails, cache eviction/disable/oversized entries, concurrent disk reads,
  sparse files, later truncation, malformed metadata, padding/checksum failures,
  per-level DDS sizes and wrong-order payload rejection. CLI tests verify selected
  mip dimensions and preservation of an existing output on decode failure.
- Seven existing split-file hashes remain unchanged. No game bytes or decoded
  textures are added. Format constants were normalized using the existing table
  workflow; no GPL implementation source was read or ported.

The export comparison validates agreement with gta6x's layout and SDK-derived
reconstruction profile. It is not an independent hardware decoder test, and it
does not establish correctness of every texture layout or table dependency.

### Array/cubemap validation

The same-date follow-up selected one bounded case per observed BC layout,
DXGI format and surface-count group, with a 32 MiB allocation ceiling:

- The descriptor census found 118 BC arrays and 566 BC cubemaps in 57 pools.
  Real arrays use mode 0 and BC1/BC5/BC7; cubes use modes 9–12 and BC1/BC6H/BC7.
- All 24 selected exports (13 arrays, 11 cubes) match SDK-profile-backed gta6x
  byte for byte: 390 surfaces, 3,314 mip subresources. Seven selected arrays
  actually decode BCPack chunks; the other source allocations use stored/zlib
  chunks. Cube BC6H cases include both unsigned and signed HDR.
- A selected lower mip of the last array surface matches in every case; all six
  selected cube faces match too. A mip-major DDS negative control differs in
  every case. Headers preserve DXGI, dimensions, cube flags and element counts.
- The updated hash-replay tool passes all 24 cases and the existing 22
  single-surface cases / 188 mips. These observations validate agreement with
  gta6x, not an independent hardware decoder. They are evaluation-only samples;
  there was no table fitting, pool promotion or holdout replacement.
- Synthetic tests cover all six BC formats, array modes 0–3, cube modes 9–12,
  cube arrays, source snapshots with deliberately different bytes, complete DDS
  chains, selected DDS/PNG output, wrong ordering, malformed counts/dimensions,
  missing snapshots, truncated last surfaces and output preservation on errors.
  Native BCPack tests also check that six surfaces with shared tails reuse one
  decoded chunk in every format. No cube array was observed in the game pools;
  cube-array coverage is synthetic only.
- All seven frozen split-file hashes remain unchanged. No game bytes are added.

Private manifests now accept `"slices": [[mip hashes], ...]` instead of `"mips"`,
with `"cube": true` for cube groups. Old single-surface manifests remain valid.

## Replaying private observations

`tools/retail/texture_check.py` reads a caller-owned manifest of per-mip hashes,
exports each texture with bundled defaults and checks DDS format, dimensions,
subresource lengths and every level hash. It rejects reordered or extra payload.
No table fitting is performed. See the tool's docstring for the manifest shape.

```sh
python3 -I tools/retail/texture_check.py --bcpack target/release/bcpack \
  --game-root /path/to/game --manifest /path/to/private-texture-cases.json
```

`BCPACK_GAME_ROOT` can provide the game root. Keep manifests and source/output
files outside the repository. `tools/import_tables.py --indices FILE` accepts
normalized index-history JSON with 256 slots, each null or 16 integer line
positions in 0–3; it does not extract data from binaries.
