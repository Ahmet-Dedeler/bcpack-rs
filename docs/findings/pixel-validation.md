# Pixel-preview precision and independent validation

## What is exact

BCPack reconstructs native BCn block bytes. DDS stores those bytes and the DXGI
format without interpreting them as display pixels. Chunk/DDS hash agreement
therefore does not imply identical PNG previews from every decoder.

The RGBA8 API has fixed display conventions:

- BC1/BC3 RGB565 endpoints expand by bit replication. Four-colour thirds round
  to nearest; the three-colour midpoint truncates. BC3 colour is always opaque.
- BC4 UNORM and BC3 alpha interpolate in integer endpoint units and truncate.
- BC4/BC5 SNORM clamp -128 to -127 before endpoint comparison, retain fractional
  interpolants, then map [-1,1] to [0,255] once, nearest/half-up. BC4 is grayscale;
  BC5 stores red/green with blue zero. These are previews of signed data, not
  raw signed channel bytes or reconstructed normal-map Z.
- BC7 uses its specified integer endpoint expansion and index weights.
- BC6H exposes exact RGB half-float bit patterns separately from its lossy,
  tone-mapped RGBA8 preview. DDS retains signed/unsigned HDR blocks.

Float-based endpoint expansion or different interpolation/quantization can
change a display byte by one without changing a native BCn block. No claim of
universal bit-exact GPU sampling is made. Do not change endpoint expansion just
to reproduce another decoder's rounding, or call one legal rounding convention
"stricter" without a relevant precision requirement.

The [RGTC specification](https://registry.khronos.org/OpenGL/extensions/ARB/ARB_texture_compression_rgtc.txt)
permits implementation-dependent endpoint comparison for raw (-127,-128).
This decoder, like gta6x, compares after clamping and selects the equal-endpoint
branch. Microsoft DirectXTex compares the original signed bytes instead; that
specific pair can consequently differ by the full display range at code 7.
This is documented separately from ordinary one-byte rounding differences.

## Local independent check, 2026-12-02

Microsoft's MIT-licensed [DirectXTex](https://github.com/microsoft/DirectXTex)
was built from commit `368b2d89c2278fd59bec49b04abb1159183ce1ab` on macOS ARM64,
using AppleClang and its normal CPU decoder functions. DirectXMath,
DirectX-Headers and the open-source SAL compatibility header recommended by
DirectXMath were installed in a caller-local temporary prefix. No GPL source,
BCPack reference tables, game bytes, GPU execution or proprietary binary was
used for these pixel tests. This is a software-reference comparison, not a
Windows texconv or hardware test.

A small path-dependent Rust caller used this crate's public pixel APIs. A C++
caller invoked DirectXTex's D3DXDecodeBC* functions and serialized float32 RGBA.
Both consumed the same synthetic blocks. Float previews were quantized once
with nearest/half-up; BC4 was expanded to the same grayscale convention and
signed red/green were mapped from [-1,1] before comparison. BC6H reference float
components were converted back to representable half bits and compared exactly.
The PR's BCn pixel implementation was left unchanged.

The deterministic generator used Python Random seed `0xbcc0de`, 8,192 random
blocks per format/signedness, in the order shown. BC6H added 64 examples for
each five-bit prefix (including reserved prefixes); BC7 added 128 examples for
each of its eight modes. Maximum differences are per RGBA8 channel:

| Format | Blocks | Comparison with DirectXTex |
| --- | ---: | --- |
| BC1 | 8,192 | Maximum difference 1; 47,477 / 131,072 pixels differ. |
| BC3 | 8,192 | Maximum difference 1; 73,509 / 131,072 pixels differ, including alpha. |
| BC4 UNORM | 8,192 | Maximum difference 1; 34,030 / 131,072 pixels differ. |
| BC4 SNORM | 8,192 | Maximum difference 1; 65 / 131,072 pixels differ. |
| BC5 UNORM | 8,192 | Maximum difference 1; 59,202 / 131,072 pixels differ. |
| BC5 SNORM | 8,192 | Maximum difference 1; 127 / 131,072 pixels differ. |
| BC6H UF16 | 10,240 | All 491,520 RGB half values match exactly. |
| BC6H SF16 | 10,240 | All 491,520 RGB half values match exactly. |
| BC7 | 9,216 | All 147,456 RGBA pixels match exactly. |

An additional exhaustive BC4 check exercised all 65,536 raw endpoint pairs and
all eight codes, twice per block, for each signedness. Every result matched both
an exact Fraction-based normalized-value reference and gta6x's palette arithmetic.
This gives 524,288 distinct endpoint-pair/code combinations per signedness;
the gta6x comparison is shared-implementation consistency, not independence.
BC5 uses the same channel routine, with additional signed two-channel/cropping
regressions. The exact rational reference does not truncate signed interpolants
before display conversion.

Against DirectXTex, the exhaustive UNORM check has 273,372 one-byte differences
among 1,048,576 repeated channel samples. SNORM has 490 one-byte differences
outside the implementation-dependent pair. For that pair, code 7 differs by
255 in its two repetitions; the other 14 samples agree. These are not blanket
claims that every input differs by at most one. Reserved BC7 and BC6H modes are
included in the random/prefix checks and retain their specified black outputs.

The reports posted in PR 15 are useful additional observations:
[BC6H](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#issuecomment-7338014952),
[BC1/3/4/5/7](https://github.com/Ahmet-Dedeler/bcpack-rs/pull/15#issuecomment-7338231408).
Their exact datasets, Windows environment, reported percentages and hardware
measurements were not reproduced here. The latter report explicitly excludes
BC4/BC5 SNORM; that is a coverage limit, not a finding that signed decoding is
missing or wrong. This local audit adds independent signed/unsigned BC6H checks
and rational-reference coverage of every BC4 endpoint/code combination.

The synthetic checks do not verify BCPack entropy, endpoint histories or table
provenance. Existing game/hash replays are reported separately. No fitted
constants, frozen split roles or native block-reconstruction behavior changed.
Three committed pixel regressions pin RGB565 expansion/interpolation, fractional
signed interpolation through BC4/BC5, and the minimum-endpoint comparison policy.
