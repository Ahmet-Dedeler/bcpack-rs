// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
#![cfg(feature = "ttpf")]
//! Synthetic stores only: seek I/O, shared tails, full-chain DDS and selection.
use bcpack::{
    bc1,
    format::Mode,
    ttpf::{self, Store, Texture},
    TextureDecoder,
};
use std::{
    borrow::Cow,
    fs::{self, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Temp(PathBuf);
impl Temp {
    fn new(data: &[u8]) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bcpack-chain-{}-{}.ttpf",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, data).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn put(d: &mut [u8], at: usize, v: u32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn get(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(d[at..at + 4].try_into().unwrap())
}

fn image(chunks: &[(u8, usize, Vec<u8>)], w: u32, h: u32, mips: u32, dxgi: u32) -> Vec<u8> {
    let mut d = vec![0; (0x18 + (chunks.len() + 1) * 8).div_ceil(256) * 256];
    d[..4].copy_from_slice(b"RDS5");
    put(&mut d, 4, chunks.len() as u32 + 2);
    let mut virtual_at = 0;
    for (i, (codec, size, bytes)) in chunks.iter().enumerate() {
        let start = d.len();
        let end = start + bytes.len().div_ceil(256) * 256;
        d.resize(end, 0);
        d[start..start + bytes.len()].copy_from_slice(bytes);
        put(
            &mut d,
            0x18 + i * 8,
            (start / 256) as u32 | ((*codec as u32) << 24) | (((virtual_at / 4096) & 3) << 30),
        );
        put(
            &mut d,
            0x1c + i * 8,
            (virtual_at / 16384) | (((end - start - bytes.len()) as u32) << 20),
        );
        virtual_at += *size as u32;
    }
    let at = d.len();
    put(
        &mut d,
        0x18 + chunks.len() * 8,
        (at / 256) as u32 | (((virtual_at / 4096) & 3) << 30),
    );
    put(&mut d, 0x1c + chunks.len() * 8, virtual_at / 16384);
    put(&mut d, 8, virtual_at);
    put(&mut d, 16, (at / 256) as u32);
    d.resize(at + 40, 0);
    d[at..at + 4].copy_from_slice(b"ETPF");
    put(&mut d, at + 8, 1);
    put(&mut d, at + 16, (w - 1) | ((h - 1) << 14) | (mips << 28));
    put(&mut d, at + 20, (dxgi << 3) | (1 << 21) | (1 << 24));
    d
}
fn compressed(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

#[test]
fn seek_and_memory_readers_agree_and_detect_later_truncation() {
    let d = image(
        &[
            (0, 4096, vec![42; 4096]),
            (0x20, 4096, compressed(&vec![17; 4096])),
        ],
        32,
        32,
        1,
        71,
    );
    let temp = Temp::new(&d);
    let mem = Store::from_bytes(d).unwrap();
    let disk = Store::open(&temp.0).unwrap();
    assert!(!mem.is_file_backed());
    assert!(disk.is_file_backed());
    assert_eq!(
        mem.textures().unwrap()[0].width,
        disk.textures().unwrap()[0].width
    );
    assert!(matches!(
        mem.chunk_bytes(0, true).unwrap(),
        Cow::Borrowed(_)
    ));
    assert!(matches!(disk.chunk_bytes(0, true).unwrap(), Cow::Owned(_)));
    std::thread::scope(|scope| {
        for i in 0..2 {
            let (mem, disk) = (&mem, &disk);
            scope.spawn(move || {
                for _ in 0..20 {
                    assert_eq!(mem.plain_chunk(i).unwrap(), disk.plain_chunk(i).unwrap());
                }
            });
        }
    });
    OpenOptions::new()
        .write(true)
        .open(&temp.0)
        .unwrap()
        .set_len(disk.chunks[1].file_off + 1)
        .unwrap();
    assert!(disk.plain_chunk(1).is_err());
    assert!(disk.textures().is_err());
}

#[test]
fn sparse_file_etpf_is_read_without_loading_the_gap() {
    let d = image(&[(0, 4096, vec![0; 4096])], 32, 32, 1, 71);
    let temp = Temp::new(&d);
    let old = get(&d, 16) as usize * 256;
    let at = 64 * 1024 * 1024u64;
    let mut file = OpenOptions::new().write(true).open(&temp.0).unwrap();
    file.seek(SeekFrom::Start(at)).unwrap();
    file.write_all(&d[old..]).unwrap();
    file.seek(SeekFrom::Start(16)).unwrap();
    file.write_all(&((at / 256) as u32).to_le_bytes()).unwrap();
    drop(file);
    let store = Store::open(&temp.0).unwrap();
    assert!(store.is_file_backed());
    assert_eq!(store.textures().unwrap().len(), 1);
    assert_eq!(store.plain_chunk(0).unwrap().len(), 4096);
}

#[test]
fn disk_reader_keeps_padding_zlib_and_metadata_checks() {
    let payload = compressed(&vec![0; 4096]);
    for damage in 0..4 {
        let mut d = image(&[(0x20, 4096, payload.clone())], 32, 32, 1, 71);
        let first = (get(&d, 0x18) & 0x3ff_ffff) as usize * 256;
        let etpf = get(&d, 16) as usize * 256;
        match damage {
            0 => d[first + payload.len()] = 1,
            1 => d[first + payload.len() - 1] ^= 1,
            2 => put(&mut d, etpf + 8, u32::MAX),
            _ => put(&mut d, 4, u32::MAX),
        }
        let temp = Temp::new(&d);
        match Store::open(&temp.0) {
            Err(_) => assert_eq!(damage, 3),
            Ok(store) => {
                if damage == 2 {
                    assert!(store.textures().is_err());
                } else {
                    assert!(store.plain_chunk(0).is_err());
                }
            }
        }
    }
}

fn chain_image(dxgi: u32, tile_mode: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
    let (mode, _) = bcpack::pixels::mode_from_dxgi(dxgi).unwrap();
    let stride = mode.block_bytes();
    let (places, total) = ttpf::mip_chain(mode, tile_mode, 256, 256, 9).unwrap();
    let pattern = match (stride, tile_mode) {
        (8, 0) => "xyxxyyxyxyxyx",
        (8, _) => "xyyxxyxyx",
        (16, 0) => "xyxyyxyxyxyx",
        _ => "yyxxyxyx",
    };
    let mut data = vec![0u8; total as usize];
    let mut expected = vec![];
    for (mip, p) in places.iter().enumerate() {
        let bw = p.w.div_ceil(4) as usize;
        let bh = p.h.div_ceil(4) as usize;
        let pw = p.pw as usize / 4;
        let ph = p.ph as usize / 4;
        let ox = p.ox as usize / 4;
        let oy = p.oy as usize / 4;
        let mut want = vec![0u8; bw * bh * stride];
        for y in 0..bh {
            for x in 0..bw {
                want[(y * bw + x) * stride..(y * bw + x + 1) * stride]
                    .fill((mip * 19 + x + y * 7) as u8);
            }
        }
        for (stored, linear) in ttpf::untile_order(p.len as usize / stride, pw, ph, pattern)
            .into_iter()
            .enumerate()
        {
            let linear = linear.unwrap();
            let (x, y) = (linear % pw, linear / pw);
            if x >= ox && x < ox + bw && y >= oy && y < oy + bh {
                let at = p.off as usize + stored * stride;
                let src = ((y - oy) * bw + x - ox) * stride;
                data[at..at + stride].copy_from_slice(&want[src..src + stride]);
            }
        }
        expected.push(want);
    }
    let chunks: Vec<_> = data
        .chunks(4096)
        .enumerate()
        .map(|(i, b)| {
            if i % 2 == 0 {
                (0, 4096, b.to_vec())
            } else {
                (0x20, 4096, compressed(b))
            }
        })
        .collect();
    let mut image = image(&chunks, 256, 256, 9, dxgi);
    let etpf = get(&image, 16) as usize * 256;
    let flags = get(&image, etpf + 20);
    put(
        &mut image,
        etpf + 20,
        (flags & !(15 << 24)) | (tile_mode << 24),
    );
    (image, expected)
}

#[test]
fn mip_chain_preserves_order_tail_crops_and_cache_budget() {
    let (d, want) = chain_image(72, 1);
    let store = Store::from_bytes(d).unwrap();
    let tex = store.textures().unwrap().remove(0);
    let w = bc1::Window::default_table();
    let q = bc1::QuadTable::default_table();
    let mut decoder = TextureDecoder::new(&store, &w, &q);
    decoder.set_cache_capacity(8192);
    let levels = decoder.mips(&tex).unwrap();
    assert_eq!(
        levels.iter().map(|m| &m.blocks).collect::<Vec<_>>(),
        want.iter().collect::<Vec<_>>()
    );
    assert!(decoder.cache_hits >= 6);
    assert!(decoder.cached_bytes() <= 8192);
    decoder.set_cache_capacity(0);
    assert_eq!(decoder.cached_bytes(), 0);
    assert_eq!(decoder.mip(&tex, 8).unwrap().blocks, want[8]);
    assert!(decoder.mip(&tex, 9).is_err());
    let slices: Vec<_> = levels.iter().map(|m| m.blocks.as_slice()).collect();
    let dds = ttpf::dds_mips(&slices, 256, 256, 72).unwrap();
    assert_eq!(get(&dds, 28), 9);
    assert_eq!(get(&dds, 20), 32768);
    assert_eq!(get(&dds, 128), 72);
    assert_ne!(get(&dds, 8) & 0x20000, 0);
    assert_eq!(get(&dds, 108) & 0x400008, 0x400008);
    assert_eq!(&dds[148..], want.concat());
    let mut invalid = tex.clone();
    invalid.mips = 10;
    assert!(decoder.mips(&invalid).is_err());
    invalid = tex.clone();
    invalid.vstart = u64::MAX;
    assert!(decoder.mip(&invalid, 0).is_err());
}

#[test]
fn full_chains_detile_for_all_six_formats_and_both_tile_sizes() {
    let w = bc1::Window::default_table();
    let q = bc1::QuadTable::default_table();
    for dxgi in [71, 77, 80, 83, 95, 98] {
        for tile_mode in [0, 1, 2, 3] {
            let (data, want) = chain_image(dxgi, tile_mode);
            let store = Store::from_bytes(data).unwrap();
            let tex = store.textures().unwrap().remove(0);
            let mut decoder = TextureDecoder::new(&store, &w, &q);
            let got = decoder.mips(&tex).unwrap();
            for (mip, (got, want)) in got.iter().zip(want).enumerate() {
                assert_eq!(got.blocks, want, "DXGI {dxgi}, tile {tile_mode}, mip {mip}");
            }
        }
    }
}

#[test]
fn bcpack_shared_tail_is_decoded_once_and_oversized_chunks_are_not_cached() {
    let (chunk, _) = bcpack::encode::synthetic(Mode::Bc1, 17, 512, 128);
    let store =
        Store::from_bytes(image(&[(Mode::Bc1.codec(), 4096, chunk)], 32, 32, 6, 71)).unwrap();
    let tex = store.textures().unwrap().remove(0);
    let w = bc1::Window::default_table();
    let q = bc1::QuadTable::default_table();
    let mut decoder = TextureDecoder::new(&store, &w, &q);
    assert_eq!(decoder.mips(&tex).unwrap().len(), 6);
    assert_eq!(decoder.bcpack_chunks, 1);
    assert_eq!(decoder.cache_hits, 5);
    let mut other: Texture = tex.clone();
    other.dxgi = 83;
    assert!(decoder.mip(&other, 0).is_err());
    decoder.set_cache_capacity(4095);
    assert_eq!(decoder.cached_bytes(), 0);
    decoder.mip(&tex, 0).unwrap();
    assert_eq!(decoder.cached_bytes(), 0);
    assert_eq!(decoder.bcpack_chunks, 2);
}

#[test]
fn dds_chain_validates_each_level_and_preserves_all_format_flags() {
    for (dxgi, stride) in [
        (70, 8),
        (71, 8),
        (72, 8),
        (77, 16),
        (78, 16),
        (80, 8),
        (81, 8),
        (83, 16),
        (84, 16),
        (94, 16),
        (95, 16),
        (96, 16),
        (98, 16),
        (99, 16),
    ] {
        let top = vec![1; 4 * stride];
        let mid = vec![2; stride];
        let tiny = vec![3; stride];
        let d = ttpf::dds_mips(&[&top, &mid, &tiny], 7, 5, dxgi).unwrap();
        let off = if dxgi == 71 { 128 } else { 148 };
        assert_eq!(&d[off..], [top.clone(), mid.clone(), tiny.clone()].concat());
        if off == 148 {
            assert_eq!(get(&d, 128), dxgi);
        }
        assert!(ttpf::dds_mips(&[&top, &mid, &tiny, &tiny], 7, 5, dxgi).is_err());
        assert!(ttpf::dds_mips(&[&top, &[]], 7, 5, dxgi).is_err());
    }
    assert!(ttpf::dds_mips(&[], 4, 4, 71).is_err());
    assert!(ttpf::dds_mips(&[&[0; 8]], 0, 4, 71).is_err());
}

#[cfg(feature = "cli")]
#[test]
fn cli_exports_full_chain_and_selected_mip_and_preserves_output_on_error() {
    let (d, want) = chain_image(72, 1);
    let temp = Temp::new(&d);
    let output = Temp::new(b"existing");
    let dest = output.0.with_extension("dds");
    let png = output.0.with_extension("png");
    let run = |extra: &[&str], dest: &std::path::Path| {
        std::process::Command::new(env!("CARGO_BIN_EXE_bcpack"))
            .arg("ttpf-export")
            .arg(&temp.0)
            .arg("0")
            .arg(dest)
            .args(extra)
            .env_remove("BCPACK_BC6H_TABLES")
            .output()
            .unwrap()
    };
    assert!(run(&[], &dest).status.success());
    let d = fs::read(&dest).unwrap();
    assert_eq!(get(&d, 28), 9);
    assert_eq!(&d[148..], want.concat());
    assert!(run(&["--mip", "3"], &dest).status.success());
    let d = fs::read(&dest).unwrap();
    assert_eq!(get(&d, 28), 1);
    assert_eq!(&d[148..], want[3]);
    assert!(run(&["--mip", "3"], &png).status.success());
    let d = fs::read(&png).unwrap();
    assert_eq!(u32::from_be_bytes(d[16..20].try_into().unwrap()), 32);
    fs::write(&dest, b"existing").unwrap();
    assert!(!run(&["--mip", "9"], &dest).status.success());
    assert_eq!(fs::read(&dest).unwrap(), b"existing");
    fs::remove_file(dest).unwrap();
    fs::remove_file(png).unwrap();
}
