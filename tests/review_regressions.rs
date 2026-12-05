// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
#![cfg(feature = "ttpf")]
//! Independently reproduced PR-review cases, using authored data only.
use bcpack::{bc1, ttpf::Store, TextureDecoder};

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn image(
    payload: &[u8],
    unpacked: usize,
    codec: u8,
    dxgi: u32,
    tile_mode: u32,
    mips: u32,
    non_tail: u32,
) -> Vec<u8> {
    let end = 256 + payload.len().div_ceil(256) * 256;
    let mut data = vec![0u8; end + 40];
    data[..4].copy_from_slice(b"RDS5");
    put(&mut data, 4, 3);
    put(&mut data, 8, unpacked as u32);
    put(&mut data, 16, (end / 256) as u32);
    put(&mut data, 0x18, 1 | ((codec as u32) << 24));
    put(&mut data, 0x1c, ((end - 256 - payload.len()) as u32) << 20);
    put(
        &mut data,
        0x20,
        (end / 256) as u32 | (((unpacked / 4096) & 3) as u32) << 30,
    );
    put(&mut data, 0x24, (unpacked / 16384) as u32);
    data[256..256 + payload.len()].copy_from_slice(payload);
    data[end..end + 4].copy_from_slice(b"ETPF");
    put(&mut data, end + 8, 1);
    put(
        &mut data,
        end + 16,
        15 | (15 << 14) | ((mips - non_tail) << 28),
    );
    put(
        &mut data,
        end + 20,
        non_tail | (dxgi << 3) | (1 << 21) | (tile_mode << 24),
    );
    data
}

#[test]
fn descriptor_non_tail_mip_reads_origin_and_tail_mip_reads_tail() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    for (dxgi, block_bytes) in [(71, 8), (77, 16), (80, 8), (83, 16), (95, 16), (98, 16)] {
        for tile_mode in 0..=3 {
            let tile = if tile_mode == 0 { 65536 } else { 4096 };
            let mut bytes = vec![0x11; tile];
            bytes[tile / 2..].fill(0x22);
            for non_tail in [0, 1] {
                let store = Store::from_bytes(image(&bytes, tile, 0, dxgi, tile_mode, 1, non_tail))
                    .unwrap();
                let tex = store.textures().unwrap().remove(0);
                let mip = TextureDecoder::new(&store, &window, &quads)
                    .mip(&tex, 0)
                    .unwrap();
                let value = if non_tail == 0 { 0x22 } else { 0x11 };
                assert_eq!(
                    mip.blocks,
                    vec![value; 16 * block_bytes],
                    "DXGI {dxgi}, tile {tile_mode}, non_tail {non_tail}"
                );
            }
        }
    }
}

#[test]
fn explicit_non_tail_prefix_precedes_a_shared_tail_and_invalid_count_refuses() {
    let mut bytes = vec![0x22; 8192];
    bytes[4096..].fill(0x11);
    let store = Store::from_bytes(image(&bytes, 8192, 0, 71, 1, 2, 1)).unwrap();
    let mut tex = store.textures().unwrap().remove(0);
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    let mut decoder = TextureDecoder::new(&store, &window, &quads);
    let levels = decoder.mips(&tex).unwrap();
    assert_eq!(levels[0].blocks, vec![0x11; 128]);
    assert_eq!(levels[1].blocks, vec![0x22; 32]);
    tex.non_tail = 3;
    assert!(decoder.mips(&tex).is_err());
}

#[cfg(feature = "cli")]
mod cli {
    use super::*;
    use bcpack::format::Mode;
    use std::{fs, process::Command};
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn bc6h_overrides_do_not_block_unrelated_commands() {
        let tmp =
            Temp(std::env::temp_dir().join(format!("bcpack-review-env-{}", std::process::id())));
        fs::create_dir(&tmp.0).unwrap();
        fs::write(tmp.0.join("invalid.json"), "not JSON").unwrap();
        let run = |args: &[&str], path: &str| {
            Command::new(env!("CARGO_BIN_EXE_bcpack"))
                .args(args)
                .current_dir(&tmp.0)
                .env("BCPACK_BC6H_TABLES", path)
                .output()
                .unwrap()
        };
        for mode in Mode::ALL {
            let raw = bcpack::encode::synthetic(mode, 7, 1, 64).0;
            fs::write(tmp.0.join("source.chunk"), &raw).unwrap();
            for path in ["missing.json", "invalid.json"] {
                let symbols = run(
                    &["symbols", "--format", mode.name(), "source.chunk", "1"],
                    path,
                );
                assert!(
                    symbols.status.success(),
                    "symbols {}: {}",
                    mode.name(),
                    String::from_utf8_lossy(&symbols.stderr)
                );
                let decoded = run(
                    &[
                        &format!("decode-{}", mode.name()),
                        "source.chunk",
                        "1",
                        "output.blocks",
                    ],
                    path,
                );
                assert_eq!(
                    decoded.status.success(),
                    mode != Mode::Bc6h,
                    "decode {}: {}",
                    mode.name(),
                    String::from_utf8_lossy(&decoded.stderr)
                );
            }
        }
        let raw = bcpack::encode::synthetic(Mode::Bc1, 7, 512, 64).0;
        fs::write(tmp.0.join("source.chunk"), &raw).unwrap();
        fs::write(
            tmp.0.join("plain.ttpf"),
            image(&vec![0; 4096], 4096, 0, 71, 1, 1, 0),
        )
        .unwrap();
        fs::write(
            tmp.0.join("bc1.ttpf"),
            image(&raw, 4096, Mode::Bc1.codec(), 71, 1, 1, 0),
        )
        .unwrap();
        for path in ["missing.json", "invalid.json"] {
            for args in [
                vec!["scan", "--jobs", "1", "bc1.ttpf"],
                vec!["ttpf-export", "plain.ttpf", "0", "output.dds"],
                vec!["bench", "--format", "bc1", "source.chunk", "512", "0.001"],
            ] {
                let result = run(&args, path);
                assert!(
                    result.status.success(),
                    "{args:?}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
    }
}
