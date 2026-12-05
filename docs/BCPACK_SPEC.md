# BCPack: stream format and block reconstruction

This describes the implemented BCPack stream format and native BC1, BC3, BC4,
BC5, BC6H and BC7 reconstruction. Sections 2–5 give the shared entropy rules and
BC1 details; sections 8–9 cover the other codecs and link their reconstruction
notes. The implementation is in `src/` (Rust); `python/bcpack.py` mirrors BC1. All six
formats use bundled reconstruction tables by default.
Microsoft's public RTL specifies the entropy decoder, not the complete BCPack
format. Reconstruction rules and tables are checked against local observations
and reference results within the validation coverage described below.

Status words used below:

- **exact**: taken from Microsoft's published reference RTL, or reproduced bit for bit on retail data with a check that a wrong rule fails;
- **verified**: confirmed on retail data by a statistical check with controls (mip consistency), not bit-exact by construction;
- **reference-matched**: agrees with the cited reconstruction profile or recorded reference outputs for the tested cases; this is not exhaustive hardware validation;
- **fitted**: historical constants estimated from retail data; not independent confirmation of the current bundled tables.

Earlier versions of this file described fitted exponential frequency tables (`lambda(q)`), a hand-derived lane read schedule and a guessed block assembly. All three were wrong and are gone. The exact tables come from the Verilog (section 3), and the read schedule falls out of the clocked lane model plus the feeder rule (section 4).

The [initial audit](findings/audit.md) records earlier decoder corrections.
Current BC1 completion, export behavior and reproduced checks are in
[texture-export validation](findings/texture-export.md); BC6H checks are in
[BC6H reconstruction](findings/bc6h.md). Historical fitting measurements below
are labeled separately from current reference comparisons.

## 1. Container

A texture pool is an `RDS5` store. A chunk is a range of the store's virtual (unpacked) address space; one texture's mip chain can span several chunks, and one chunk can hold parts of several textures.

| Field | Meaning |
|---|---|
| `0x00` | `RDS5` |
| `0x04` u32 | n, counted table slots; see the termination rules below |
| `0x08` u32, `0x0C` bits 0-23 | virtual size |
| `0x10` u32 | ETPF texture index offset / 256 |
| `0x18` | up to n entries of (u32 a, u32 b), bounded by the ETPF index |

Read the declared slots without crossing the ETPF offset. If the index begins
exactly at the final counted slot, that slot is outside the table; a larger
index overlap is rejected. Otherwise all n slots belong to the table. Exclude
at most one complete trailing `(0, 0)` row, and only when at least three rows
are present. The remaining rows contain chunk starts followed by an end
sentinel; pair each start with its successor. Thus sentinel-only tables retain
n - 1 chunks, while tables with the extra zero row retain n - 2. Nonzero final
rows are never discarded merely because they are last. Physical/virtual ranges
and padding are checked for every retained interval. These supported framing
profiles supersede the earlier unconditional count-minus-one interpretation.

Entry i describes chunk i, which runs to entry i + 1 in both address spaces:

- file offset `(a & 0x3FFFFFF) << 8`
- codec `(a >> 24) & 0x3C`: `0x00` stored, `0x20` zlib, `0x04` BC1 BCPack (`0x0C` BC3, `0x10` BC4, `0x14` BC5, `0x18` BC6H, `0x1C` BC7)
- virtual offset `((a >> 30) | (b & 0xFFFFF) << 2) << 12`
- `b >> 20`: zero bytes of padding at the end of the stored chunk

A BCPack chunk holds `virtual_length / block_bytes` native BC blocks (8 bytes for BC1/BC4, 16 for BC3/BC5/BC6H/BC7). Partial blocks are errors. The ETPF index (`ETPF`, count at +8, then 16-byte descriptors and 8-byte hashes) gives width, height, mip count, DXGI format, array size, tile mode and virtual start of each texture.

Sources: SixNG format notes (`formats/05-ttpf.md`), paryzius' ttpf-viewer, Leonida `docs/textures.md`. Status: **exact** (the decoder's consumed byte count equals `stored length - pad` on every converged chunk of the scan in the README).

## 2. Stream structure

A chunk is one byte stream shared by 12 or 16 independent rANS lanes.
Each lane emits one symbol per eight unpacked bytes: one symbol per BC1/BC4
block, two per BC3/BC5/BC6H/BC7 block. The paired symbols are called E and O,
in that order. These are symbol widths, not Verilog `alphabet_bits` (width minus one):

| Codec | RDS5 field | Block bytes | Lanes | Symbols/lane/block | Symbol widths in lane order |
|---|---|---|---|---|---|
| BC1 | `0x04` | 8 | 12 | 1 | `8,8,5,6,5,5,6,5,8,8,8,8` |
| BC3 | `0x0C` | 16 | 12 | 2 | `4,4,8,6,6,6,6,5,6,5,8,8` |
| BC4 | `0x10` | 8 | 12 | 1 | `8,8,8,8,6,6,6,6,6,6,6,6` |
| BC5 | `0x14` | 16 | 12 | 2 | `4,4,8,8,6,6,6,6,6,6,6,6` |
| BC6H | `0x18` | 16 | 16 | 2 | `4,4,8,8,8,5,5,5,6,6,6,8,8,8,8,5` |
| BC7 | `0x1C` | 16 | 16 | 2 | `4,4,8,8,8,8,8,7,7,5,6,8,8,8,8,5` |

The authoritative arrays for this implementation are in `src/format.rs`.
BC2 has no implemented BCPack mode.

For BC1, the 12 lanes contain:

| Lane | Symbol width | Verilog `alphabet_bits` | Content |
|---|---|---|---|
| 0 | 8 | 7 | endpoint delta, added to the index reference (section 5.1) |
| 1 | 8 | 7 | index reference `x` (blocks back, 0 = none); zero in the historical retail sample; nonzero values are supported (section 5.1) |
| 2-7 | 5, 6, 5, 5, 6, 5 | 4, 5, 4, 4, 5, 4 | residuals of R0 G0 B0 R1 G1 B1 (section 5.2) |
| 8-11 | 8 | 7 | index codebook symbols for the 2x2 quadrants TL, TR, BL, BR (section 5.4) |

Every lane's symbol count (`out_target` in the Verilog) is `blocks * symbols_per_block`. For BC1 this is the block count. There are no BC1 sub-streams: chunks of 1,536, 3,072 and 65,536 blocks are single streams whose lanes simply use more fragments. (Splitting a 65,536-block chunk into two 32,768-block streams, as reported for BC7, fails on 36/36 BC1 chunks.)

Status: **exact**. Every lane of 15,000 chunks sampled across all 57 stores (1,024 to 131,072 blocks) emits exactly `blocks` symbols, consumes exactly its byte budget and ends in a legal state; changing a lane width, the lane count or the symbol count breaks this.

## 3. One lane: the MDU rANS decoder

Each lane is the `decoder` module of Microsoft's `mdu_minirans.v` (github.com/microsoft/silicon-rans, MIT license), which is also printed as FIGS. 14-15 of patent US11234023B2. The decoder here is a clock-for-clock port.

**Fragments.** A lane's bytes are a sequence of fragments, each with an in-band header:

```
hdr0: bits 7:6 = z     alphabet narrowing: eab = alphabet_bits - z (require 0 <= eab <= 8)
      bit 5    = hdr3  1: 16-bit length follows, 0: 8-bit length
      bit 4    = flush reset the rANS state to 0 when this fragment ends
      bits 3:0 = q     static model 0..15
hdr1: hdr3 = 0: payload length = hdr1 + 1
      hdr3 = 1: payload length = (hdr2 << 8 | hdr1) + 257   (hdr2 is a third byte)
```

The payload length counts every byte the lane reads in that fragment, including the initial state bytes.

**State and renormalisation.** 32-bit state x, `L = 2^24`, 16-bit probabilities. A fragment starts from x = 0 (after a flush) and reads bytes `x = (x << 8 | byte) mod 2^32` while `x < L` and payload remains, so the first four bytes form the big-endian initial state. A symbol is produced when `x > L` and symbols remain. Decode step for model (eab, q):

```
cf  = x & 0xFFFF
s   = inverse(cf)                         # comparator chain + reciprocal multiply
f, c = forward(s)
x   = f * (x >> 16) + cf - c   (mod 2^32)
```

**Models.** For alphabet index `eab` (alphabet of eab + 1 bits) and model q, symbols are grouped in segments: segment 0 is symbol 0, segment k >= 1 is symbols [2^(k-1), 2^k). Each segment has a base (cumulative frequency) and a per-symbol frequency; slot 0 is reserved, so a symbol whose cumulative frequency would be 0 gets `(f - 1, 1)`. The inverse uses the Verilog's reciprocal path `steps = ((cf - base + rn) * rf >> 15) >> rs`. All five tables (`base`, `freq`, `rf`, `rs`, `rn`, 9 x 16 x 10 each) are generated from the Verilog source by `tools/gen_tables.py` into `src/tables.rs` and `python/bcpack_tables.py`, with a SHA-256 checked by both test suites. A unit test checks that the reciprocal inverse equals exact division for every cf of every model.

**End of a fragment.** When the payload is exhausted: if x = L, the next fragment header follows; otherwise the lane drains (keeps emitting without reading) until x <= L. **End of the lane**: after its last symbol a lane's state must be `L`, `L >> 8` or `L >> 16` (the encoder may drop up to two trailing zero bytes). Anything else is an error. The same convergence test applies before a flushed fragment resets the state; otherwise an invalid intermediate fragment could be hidden by a later valid one. Non-flushed fragments may carry partial state into their successor.

Status: **exact** (Microsoft RTL). The retail check: under these tables every lane of every sampled chunk converges; under the earlier fitted `lambda(q)` tables 0/120.

## 4. Lanes sharing one stream: feeder and lockstep

The published Verilog has one lane. The shared feeder supports both 12- and 16-lane layouts; its retail derivation was established on BC1:

1. **Clocking.** Each clock has two phases. Phase 0: a lane that holds a decoded symbol hands it to its output slot and applies the state update; lanes that want a byte request one. Phase 1: header state machine, renormalisation and symbol decode. (`src/rans.rs` has the exact per-phase rules, ported from the Verilog's `always` blocks, including stall conditions.)
2. **Feeder.** In phase 0, the lanes requesting a byte are served in lane order 0 through `lane_count - 1` from the single stream, **at most 8 bytes per clock** (`MDU_RANS_FEED_WINDOW = 8`). A lane that requests and is not served stalls for that clock.
3. **Lockstep output.** Each lane has one output slot and may only hand over a symbol while its slot is empty. All slots are released together once every lane that is still active holds a symbol. Each vector represents one eight-byte element: one BC1/BC4 block, or half a BC3/BC5/BC6H/BC7 block.

Nothing else is needed: the column-interleaved 48-byte header, the "round 6/7" behaviour and the demand-driven refills that earlier work described all follow from these rules.

Status: **exact**. 15,000/15,000 sampled chunks converge on all 12 lanes; 0/120 converge when any one rule changes (window 7, 9 or 16; serving lanes in reverse order; serving index lanes first; letting lanes run free instead of lockstep; block count +-1).

## 5. BC1 semantics

Blocks are produced in stream order, i = 0 .. blocks - 1.

### 5.1 Lane 0: back reference

```
d = (v >> 1)          if v is even        # 0, 1, 2, ... 127
    255 - (v >> 1)    if v is odd         # 255, 254, ... 128
```

i.e. `d = unzigzag(v) mod 256`. d = 0 means "no reference" (predict zero). Otherwise the prediction P is the six endpoint fields of block `i - d`.

That is the case lane 1 = 0. In general (the same rule as the BC3, BC4 and BC5 lanes, [`format::references`]): lane 1 is the **index reference** `x`, and the endpoint reference is `d = (x + unzigzag(lane 0)) mod 256`. Each pixel's index residual (section 5.4) is added along the endpoint line (codes 0, 2, 3, 1 = positions 0, 1, 2, 3), modulo 4, to the same pixel of block `i - x`. An index reference before block 0 reads `data/bc1_index_history.json`, indexed by `(i - x) mod 256`. Each slot contains 16 row-major endpoint-line positions (0,1,2,3), not BC1 codes. A zero reference always predicts zero; unavailable caller-supplied slots propagate an unknown dependency and strict decoding refuses the chunk. Lane 1 was 0 in the historical BC1 retail sample; it matters for streams that use it, such as other encoders' output. Reported in issue #10 with a two-block case, which is now `tests/roundtrip.rs::bc1_lane1_index_reference`.

### 5.2 Lanes 2-7: endpoint residuals

```
r = -(s + 1) / 2   if s is odd,  s / 2 if s is even        # zigzag 0, -1, +1, -2, +2, ...
field[k] = (P[k] + r) mod 2^width[k]                       # widths 5 6 5 5 6 5
c0 = R0 << 11 | G0 << 5 | B0      c1 = R1 << 11 | G1 << 5 | B1
```

Fields never mix (endpoint 1 is predicted from the reference's endpoint 1). There is no swap flag: c0 <= c1 (3-colour mode) occurs and is written as decoded.

Status: **reference-matched** in the current BC1 probes and game checks linked above. Historically, on textures without references before block 0, the decoded endpoints lie on the plain mip 1 colours at control level (median segment distance 0.4 vs 0.8 for true BC1 endpoints; 8/8 textures); every other predictor and residual map tested scores at chance.

### 5.3 References before block 0: the preset window

When d > i the reference points before the chunk. It reads slot `(i - d) mod 256` of a **fixed 256-entry table of endpoint fields**, the same for every chunk. The table is not in the stream. The decoder loads it from `data/bc1_window.json`, where each slot is `[R0, G0, B0, R1, G1, B1]` or `null` (unavailable; diagnostic assembly counts dependencies, and high-level decoding refuses them).

Current status: **complete and reference-matched**. All 255 reachable endpoint
presets match the normalized reference data. Slot zero is not read by a
pre-chunk reference; a zero distance predicts neutral fields directly. The
separate index history in section 5.1 has 255 presets plus a neutral slot.

Historical fitting results: the values were first fitted against mip consistency, which gave 254 slots. Compared with the format's constant BC1 dictionary as a reference decoder carries it (255 entries standing for blocks -1 to -255, so slot 0 does not exist), 180 fitted slots were equal, 74 were off by an L1 distance of 1 to 8, and slot 4 had never been referenced. Those 75 now hold the reference value; on the 600-texture mip check the median moved from 35.39 to 35.52 dB and the textures below 25 dB from 3 to 0. The remaining measurements in this paragraph describe the original fit. Slot 242's single value fits 100/100 textures that use it, and fits on two halves of the data agree. With the full table, 600/600 random pair textures decode at a 35.4 dB median against the plain mip 1. The entries look like a trained codebook of common endpoint pairs and follow no formula of the slot index.

### 5.4 Lanes 8-11: index quadrants

Lane 8 covers pixels (0..1, 0..1) of the block, lane 9 (2..3, 0..1), lane 10 (0..1, 2..3), lane 11 (2..3, 2..3). Each symbol indexes a **fixed 256-entry codebook** of 2x2 patterns of BC1 2-bit codes, given in the order TL, TR, BL, BR of the 2x2 group. The table is a bijection onto all 4^4 patterns, ordered roughly by frequency. The index word puts pixel (x, y) at bits `2 * (4y + x)`:

```
index = 0
for quadrant q in (TL, TR, BL, BR) with origin (ox, oy) in ((0,0), (2,0), (0,2), (2,2)):
    codes = CODEBOOK[lane[8 + q][i]]                 # [tl, tr, bl, br]
    for k, (dx, dy) in enumerate(((0,0), (1,0), (0,1), (1,1))):
        index |= codes[k] << 2 * (4 * (oy + dy) + ox + dx)
```

Symbols 0-3 are the uniform quadrants with code `sym ^ 2` (0 = all code 2, 1 = all code 3, 2 = all c0, 3 = all c1). The index reference from lane 1 predicts positions along the endpoint line as described in section 5.1.

The codebook is `data/bc1_quad_table.json`. Current status: **256 available ranks**. Ranks 229, 235, 247 and 248 were initially withdrawn; corrected values now agree between the normalized format tables and the SDK-derived profile. A 1,024-block authored probe checks all 256 ranks in each of four quadrant lanes against that profile. A separate 1,300-block probe checks pre-chunk endpoint/index histories, residual arithmetic and ring transitions. Neither probe fits values from game textures. The following describes the historical fit; symbols 0-3 measured exactly. Fits on disjoint halves of the stores agree on 248/256 entries (99.76% of quadrant occurrences); the 8 that differ are 4 rare mirror pairs (229/235, 230/231, 247/248, 254/255). Held-out decodes score 36.1-36.6 dB median against the plain mip 1, against a 37.9 dB ceiling for plain BC1.

### 5.5 Block order

Stream order is the texture's stored order, i.e. the AMD Gfx10 tiled order (64 KiB `SW_64KB_D` tiles for tile mode 0, 4 KiB `SW_4KB_S` otherwise; in-tile bit order for 8-byte elements `x0 y0 x1 x2 y1 y2 x3 y3 x4 y4 x5 y5 x6` and `x0 y0 y1 x1 x2 y2 x3 y3 x4`). The decoded chunk can replace the BCPack chunk's virtual bytes directly; detiling is the same as for zlib chunks (`src/ttpf.rs`, a port of ttpf-viewer).

Status: **verified** (Gfx10 order beats row-major in 3,243/3,244 textures on a quadrant-consistency statistic).

## 6. Remaining limits and validation

- Native reconstruction is implemented for all six codecs above, with bundled
  presets and codebooks. BC1's four withdrawn ranks have been corrected and its
  pre-chunk index histories are implemented; neither is an outstanding format gap.
- Reference agreement is scoped to the tested cases, not every possible stream,
  mode transition or texture layout. The latest checks cover 444 distinct game
  chunks and full-chain exports for 22 BCPack-backed textures / 188 mips across
  all six codecs. Details and evidence limits are in
  [texture-export validation](findings/texture-export.md).
- Unknown controls, missing entries in explicit partial table overrides, malformed
  entropy and nonzero trailing padding are errors. Diagnostic assembly APIs may
  expose bytes with unknown counts; those bytes are not successful strict decodes.
- Pool export supports 2D BC textures and arrays (native dimension 1, tile modes
  0–3) and cubemaps (dimension 2, tile modes 9–12). Ordinary arrays store each
  physical mip allocation across all slices before the next larger allocation;
  tail mips share one tile per slice. Cubes use complete slice-major chains in
  the final snapshot, beginning at chunk `first + tile_mode - 9`, where `first`
  starts exactly at the descriptor virtual address. Earlier snapshots are skipped.
  The complete declared extent must fit the store even for selected exports.
  Unsupported dimensions, incomplete cube face groups and missing snapshots refuse.
- DDS writes every mip of one surface before the next surface. Cube faces follow
  +X,-X,+Y,-Y,+Z,-Z order. Arrays/cubes use DX10 headers; cube arraySize counts
  cubes, not faces. Slice/face selection produces a 2D DDS. See
  [Microsoft's DX10 header](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-header-dxt10)
  and [cube layout](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-file-layout-for-cubic-environment-maps).
- Volumes remain unsupported. The Python reference implements BC1 only; the Rust
  library and CLI implement all six formats.

The historical observation that three-colour BC1 blocks (`c0 <= c1`) fit a
lower mip less well is not evidence for an additional BCPack table. That older
image-quality comparison has not been repeated here with the corrected tables;
current reconstruction writes the decoded endpoints and indices unchanged.

## 7. Encoding

`src/encode.rs` builds synthetic streams for tests and benchmarks across all six
formats; it is not a production texture compressor. It reverse-encodes flushed
fragments from state L, then interleaves the per-lane streams by running the
decoder with per-lane byte queues and recording which lane takes each byte.
That works because the feeder only looks at lane states.

## 8. BC3, BC4, BC5 and BC7 reconstruction

BC3/BC4/BC5 block assembly is implemented in `src/bcn.rs`, using bundled
`data/bc3.json`, `data/bc4.json` and `data/bc5.json`. Endpoint deltas are zigzag
values added at each field's precision. Index pair/quadrant rank tables supply
residuals in endpoint-line order. BC4 has one alpha-style channel, BC5 has two,
and BC3 combines one alpha-style channel with BC1-style colour fields. Alpha
endpoint prediction states are biased by 128 relative to stored endpoint bytes;
a neutral prediction therefore stores 128, not zero.

BC7 assembly is implemented in `src/bc7.rs`, with controls and histories from
`data/bc7.json`. Controls determine the mode, partition, rotation and index
selection. Prediction retains top-aligned endpoint and index states; packing
writes the standard BC7 mode layout and omits anchor bits. Unsupported controls,
reserved control bits and unavailable dependencies refuse strict decoding.

All modes use separate endpoint and index references. BC1/BC4 references are
one-byte lane symbols; the other modes interleave each reference lane's E/O
nibbles into a byte, E on even bits and O on odd bits. Endpoint distance is
`(index_distance + unzigzag(lane0_byte)) & 255`. Distance zero selects the
format's neutral state, a distance within the chunk selects a prior block,
and an earlier reference selects preset ordinal `distance - block - 1` in the
255-entry dictionary. This ordinal representation differs from BC1's serialized
ring-slot representation `(block - distance) & 255`.

Detailed lane ownership and state arithmetic are documented in the module
comments and [BC3/BC4/BC5/BC7 reconstruction notes](findings/bc345-bc7.md).

## 9. BC6H reconstruction

The native BC6H path and its independently reproduced observations are described
in [BC6H implementation](findings/bc6h.md). Its 16 lanes emit two elements per
16-byte block. Lane 15 gives a zero-based mode (0..13) in E and a partition in O;
only modes 0..9 accept nonzero partitions (0..31). Invalid controls refuse.

Endpoints are predicted in the emitted-field domain at each mode's precision.
They must not be inverse-transformed into decoded HDR endpoints before packing.
Indices use signed, aligned four-bit histories, retaining anchor bits omitted
from the final block. Histories from both one- and two-region blocks remain
available for later mode transitions. Preset slot zero is the neutral state;
slot `distance - block` is required for a pre-chunk reference. Missing entries
are errors. BC6H histories are supplied by the bundled `data/bc6h.json` reference
tables. Explicit caller tables override the defaults as a whole.

The standard BC6H block layout and signed/unsigned pixel arithmetic follow
[Microsoft's BC6H format description](https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc6h-format).
The BCPack prediction behavior is separately checked against caller-local SDK
observations; the public BC6H document does not specify BCPack.

## 10. Texture reading and export

`Store::open` uses seek-based reads for pool metadata and requested chunks;
`Store::from_bytes` retains the in-memory path. Both check chunk extents and
zero padding. Plain zlib chunks require a complete checksummed stream with the
exact declared output length. A bounded cache in `TextureDecoder` reuses unpacked
chunks, including allocations shared by several tail mips. The descriptor
`non_tail` count is a lower bound for tail placement: geometry may delay the
tail further, but no mip below that count may enter it. A zero count still
allows a small single-mip allocation to occupy the tail.

`ttpf-export` writes every declared mip to DDS in largest-to-smallest order,
preserving native BC blocks and DXGI semantics. PNG previews default to mip zero.
`--mip N` selects one mip for either output, using that mip's dimensions. DDS
headers and per-level byte lengths are validated; missing lower mips are errors
and are never synthesized. BC6H DDS retains HDR blocks; its PNG output is a
tone-mapped preview, not a lossless HDR representation.

See [texture export](findings/texture-export.md) for APIs, cache limits, replay
tooling and current layout restrictions.

### Pixel-preview precision

BCPack reconstruction returns native compressed blocks; its exact block hashes
are separate from pixel-preview rounding. BC1/BC3 expand RGB565 by bit replication
and round four-colour thirds to nearest; three-colour midpoints truncate.
BC4 UNORM and BC3 alpha truncate interpolants. BC4/BC5 SNORM normalize both
minimum encodings to -1, clamp before selecting the palette branch, retain
fractional interpolation, then map [-1,1] to RGBA8 nearest/half-up. The RGTC
(-127,-128) comparison is implementation-dependent; this preview deliberately
selects the clamped/equal branch. BC7 follows its integer interpolation rules;
BC6H also offers exact RGB half-float bits before display tone mapping.
These are deterministic preview conventions, not a promise of matching every
software decoder or GPU sampler. See [pixel validation](findings/pixel-validation.md).
