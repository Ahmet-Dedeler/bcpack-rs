// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
//! Decode speed on synthetic chunks (no game data): `cargo run --release --example synth_bench`.
//! Prints, per format and chunk size, the lanes alone and the whole chunk decode, best of several.
use bcpack::format::{self, Mode};
use bcpack::{bc1, decode_chunk, encode};
use std::time::Instant;

fn best(mut f: impl FnMut(), secs: f64) -> f64 {
    let (start, mut best) = (Instant::now(), f64::MAX);
    while start.elapsed().as_secs_f64() < secs {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed().as_secs_f64());
    }
    best
}

// Random BC1 symbols can request unavailable pre-chunk index histories or
// withdrawn ranks. Constrain only this benchmark's input; keep strict decoding
// and the bundled tables unchanged. Other formats retain the original stream.
fn benchmark_stream(
    mode: Mode,
    blocks: usize,
    window: &bc1::Window,
    quads: &bc1::QuadTable,
) -> Vec<u8> {
    let (stream, mut symbols) = encode::synthetic(mode, 7, blocks, 4096);
    if mode == Mode::Bc1 {
        let (delta_lanes, index_lanes) = symbols.split_at_mut(1);
        for (i, (delta, index)) in delta_lanes[0]
            .iter_mut()
            .zip(&mut index_lanes[0])
            .take(255)
            .enumerate()
        {
            let (mut ep, mut ix) = format::references(*delta as u8, *index as u8);
            if ep > i && !window.fitted[(256 + i - ep) & 255] {
                ep = 0;
            }
            if ix > i {
                ix = 0;
            }
            let (d, x) = format::reference_codes(ep, ix);
            *delta = u16::from(d);
            *index = u16::from(x);
        }
        let fallback = quads
            .known
            .iter()
            .position(|&known| known)
            .expect("a known BC1 rank");
        for lane in &mut symbols[8..12] {
            for rank in lane {
                if !quads.known[*rank as usize] {
                    *rank = fallback as u16;
                }
            }
        }
    } else {
        return stream;
    }
    let lanes: Vec<_> = symbols
        .into_iter()
        .map(|lane| {
            lane.chunks(4096)
                .map(|part| encode::Fragment {
                    symbols: part.to_vec(),
                    q: 7,
                    z: 0,
                })
                .collect()
        })
        .collect();
    encode::encode_lanes(mode.alphabet_bits(), &lanes).unwrap()
}

fn main() {
    let (window, quads) = (
        bc1::Window::default_table(),
        bc1::QuadTable::default_table(),
    );
    for mode in [
        Mode::Bc1,
        Mode::Bc3,
        Mode::Bc4,
        Mode::Bc5,
        Mode::Bc6h,
        Mode::Bc7,
    ] {
        for blocks in [4_096usize, 16_384, 65_536, 524_288] {
            let stream = benchmark_stream(mode, blocks, &window, &quads);
            let out = (blocks * mode.block_bytes()) as f64 / 1e6;
            let lanes = best(
                || {
                    drop(std::hint::black_box(
                        mode.decode_symbols(&stream, blocks).unwrap(),
                    ))
                },
                1.5,
            );
            let whole = best(
                || {
                    drop(std::hint::black_box(
                        decode_chunk(mode, &stream, blocks, &window, &quads).unwrap(),
                    ))
                },
                1.5,
            );
            println!(
                "{:>4} {:>7} blocks ({:5.1} MB out, {:5.1} MB in): lanes {:6.1} MB/s, whole {:6.1} MB/s of output",
                mode.name(),
                blocks,
                out,
                stream.len() as f64 / 1e6,
                out / lanes,
                out / whole
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_inputs_satisfy_strict_decoding() {
        let window = bc1::Window::default_table();
        let quads = bc1::QuadTable::default_table();
        for mode in [
            Mode::Bc1,
            Mode::Bc3,
            Mode::Bc4,
            Mode::Bc5,
            Mode::Bc6h,
            Mode::Bc7,
        ] {
            for blocks in [1, 512, 4096] {
                let stream = benchmark_stream(mode, blocks, &window, &quads);
                let out = decode_chunk(mode, &stream, blocks, &window, &quads).unwrap();
                assert_eq!(out.unfitted_blocks, 0);
                assert_eq!(out.consumed, stream.len());
                assert_eq!(out.blocks.len(), blocks * mode.block_bytes());
            }
        }
    }
}
