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
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Temp(PathBuf, Arc<TempDir>);
impl Temp {
    fn new(data: &[u8]) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let root = loop {
            let candidate = std::env::temp_dir().join(format!(
                "bcpack-chain-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => break candidate,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("temporary directory: {e}"),
            }
        };
        let owner = Arc::new(TempDir(root));
        let path = owner.0.join("input.ttpf");
        fs::write(&path, data).unwrap();
        Self(path, owner)
    }

    fn derived(&self, extension: &str) -> Self {
        Self(self.0.with_extension(extension), Arc::clone(&self.1))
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

// Each physical allocation is appended explicitly, independently of the decoder's
// selected-surface offset formula. Expected blocks identify mip, surface and cell.
fn surface_image(dxgi: u32, tm: u32, count: u32) -> (Vec<u8>, Vec<Vec<Vec<u8>>>) {
    let (mode, _) = bcpack::pixels::mode_from_dxgi(dxgi).unwrap();
    let cube = tm >= 9;
    let tile = if cube { 1 } else { tm };
    let size = if tm == 12 { 512 } else { 256 };
    let mips = if tm == 12 { 10 } else { 9 };
    let bpe = mode.block_bytes();
    let (places, stride) = ttpf::mip_chain(mode, tile, size, size, mips).unwrap();
    let pattern = match (bpe, tile) {
        (8, 0) => "xyxxyyxyxyxyx",
        (8, _) => "xyyxxyxyx",
        (16, 0) => "xyxyyxyxyxyx",
        _ => "yyxxyxyx",
    };
    let mut chains = Vec::new();
    let mut expected = Vec::new();
    for slice in 0..count {
        let mut chain = vec![0; stride as usize];
        let mut levels = Vec::new();
        for (mip, p) in places.iter().enumerate() {
            let (bw, bh) = (p.w.div_ceil(4) as usize, p.h.div_ceil(4) as usize);
            let (pw, ph) = (p.pw as usize / 4, p.ph as usize / 4);
            let (ox, oy) = (p.ox as usize / 4, p.oy as usize / 4);
            let mut want = vec![0; bw * bh * bpe];
            for (i, value) in want.iter_mut().enumerate() {
                *value = (slice as usize * 43 + mip * 19 + i * 7 + i / bpe * 11) as u8;
            }
            for (stored, linear) in ttpf::untile_order(p.len as usize / bpe, pw, ph, pattern)
                .into_iter()
                .enumerate()
            {
                let linear = linear.unwrap();
                let (x, y) = (linear % pw, linear / pw);
                if x >= ox && x < ox + bw && y >= oy && y < oy + bh {
                    let at = p.off as usize + stored * bpe;
                    let src = ((y - oy) * bw + x - ox) * bpe;
                    chain[at..at + bpe].copy_from_slice(&want[src..src + bpe]);
                }
            }
            levels.push(want);
        }
        chains.push(chain);
        expected.push(levels);
    }
    let mut physical = Vec::new();
    if cube {
        // Earlier partial snapshots deliberately differ from the final snapshot.
        physical.resize((tm - 9) as usize * 4096, 0xee);
        for chain in &chains {
            physical.extend_from_slice(chain);
        }
    } else {
        let mut allocations: Vec<_> = places.iter().map(|p| (p.off, p.len)).collect();
        allocations.sort_unstable();
        allocations.dedup();
        for (off, len) in allocations {
            for chain in &chains {
                physical.extend_from_slice(&chain[off as usize..(off + len) as usize]);
            }
        }
    }
    let chunks: Vec<_> = physical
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
    let mut d = image(&chunks, size, size, mips, dxgi);
    let etpf = get(&d, 16) as usize * 256;
    put(
        &mut d,
        etpf + 20,
        (dxgi << 3) | ((count - 1) << 10) | ((if cube { 2 } else { 1 }) << 21) | (tm << 24),
    );
    (d, expected)
}

#[test]
fn array_surfaces_reorder_mip_major_storage_for_all_six_formats() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    for dxgi in [71, 77, 80, 83, 95, 98] {
        for tm in 0..=3 {
            let (image, want) = surface_image(dxgi, tm, 3);
            let store = Store::from_bytes(image).unwrap();
            let tex = &store.textures().unwrap()[0];
            let mut decoder = TextureDecoder::new(&store, &window, &quads);
            let surfaces = decoder.subresources(tex).unwrap();
            for (slice, levels) in surfaces.iter().enumerate() {
                for (mip, level) in levels.iter().enumerate() {
                    assert_eq!(
                        level.blocks, want[slice][mip],
                        "dxgi {dxgi}, tile {tm}, slice {slice}, mip {mip}"
                    );
                }
            }
            let chains: Vec<Vec<&[u8]>> = surfaces
                .iter()
                .map(|s| s.iter().map(|m| m.blocks.as_slice()).collect())
                .collect();
            let refs: Vec<_> = chains.iter().map(Vec::as_slice).collect();
            let dds = ttpf::dds_subresources(&refs, 256, 256, dxgi, false).unwrap();
            assert_eq!(
                (get(&dds, 128), get(&dds, 136), get(&dds, 140)),
                (dxgi, 0, 3)
            );
            assert_eq!(
                dds[148..],
                want.iter().flatten().flatten().copied().collect::<Vec<_>>()
            );
            assert_ne!(surfaces[0][0].blocks, surfaces[1][0].blocks);
            assert!(decoder.mip(tex, 0).is_err());
            assert!(decoder.subresource(tex, 0, 3).is_err());
        }
    }
}

#[test]
fn cube_snapshots_faces_and_cube_arrays_preserve_dds_order() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    for (dxgi, tm, count) in [
        (71, 9, 6),
        (77, 10, 6),
        (80, 11, 6),
        (83, 12, 6),
        (95, 11, 6),
        (98, 12, 12),
    ] {
        let (image, want) = surface_image(dxgi, tm, count);
        let store = Store::from_bytes(image).unwrap();
        let tex = &store.textures().unwrap()[0];
        let mut decoder = TextureDecoder::new(&store, &window, &quads);
        let surfaces = decoder.subresources(tex).unwrap();
        for (slice, levels) in surfaces.iter().enumerate() {
            for (mip, level) in levels.iter().enumerate() {
                assert_eq!(
                    level.blocks, want[slice][mip],
                    "dxgi {dxgi}, tile {tm}, face {slice}, mip {mip}"
                );
            }
        }
        let chains: Vec<Vec<&[u8]>> = surfaces
            .iter()
            .map(|s| s.iter().map(|m| m.blocks.as_slice()).collect())
            .collect();
        let refs: Vec<_> = chains.iter().map(Vec::as_slice).collect();
        let dds = ttpf::dds_subresources(&refs, tex.width, tex.height, dxgi, true).unwrap();
        assert_eq!(
            (get(&dds, 136), get(&dds, 140), get(&dds, 112)),
            (4, count / 6, 0xfe00)
        );
        assert_eq!(
            dds[148..],
            want.iter().flatten().flatten().copied().collect::<Vec<_>>()
        );
        assert_ne!(want[0][0], want[1][0]);
    }
}

#[test]
fn surface_bounds_metadata_and_dds_shapes_refuse() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    let (image, _) = surface_image(71, 10, 6);
    let store = Store::from_bytes(image).unwrap();
    let tex = store.textures().unwrap().remove(0);
    let mut decoder = TextureDecoder::new(&store, &window, &quads);
    for damage in 0..9 {
        let mut t = tex.clone();
        match damage {
            0 => t.array_size = 5,
            1 => t.array_size = 0,
            2 => t.array_size = 2052,
            3 => t.height /= 2,
            4 => t.vstart += 4096,
            5 => t.vstart = store.vsize - 4096,
            6 => t.dimension = 3,
            7 => t.tile_mode = 8,
            _ => {
                t.mips = 1;
                t.width = 4;
                t.height = 4;
            }
        }
        assert!(decoder.subresource(&t, 0, 0).is_err(), "damage {damage}");
    }
    assert!(decoder.subresource(&tex, tex.mips, 0).is_err());
    assert!(decoder.subresource(&tex, 0, 6).is_err());
    let b = [0u8; 8];
    let one: &[&[u8]] = &[&b];
    let empty: &[&[u8]] = &[];
    for surfaces in [
        vec![],
        vec![empty],
        vec![one, empty],
        vec![one; 5],
        vec![one; 7],
    ] {
        assert!(ttpf::dds_subresources(&surfaces, 4, 4, 71, true).is_err());
    }
    assert!(ttpf::dds_subresources(&[one; 6], 4, 8, 71, true).is_err());
    assert!(ttpf::dds_subresources(&[one, empty], 4, 4, 71, false).is_err());
    // A mip selection cannot mask a truncated final surface allocation.
    let (image, _) = surface_image(71, 0, 3);
    let mut store = Store::from_bytes(image).unwrap();
    store.vsize -= 4096;
    store.chunks.pop();
    let t = &store.textures().unwrap()[0];
    assert!(TextureDecoder::new(&store, &window, &quads)
        .subresource(t, 8, 0)
        .is_err());
}

#[cfg(feature = "cli")]
#[test]
fn cli_surface_face_and_cube_selection_and_output_preservation() {
    use std::process::Command;
    for (tm, count) in [(0, 3), (10, 12)] {
        let (image, want) = surface_image(71, tm, count);
        let temp = Temp::new(&image);
        let out = temp.derived("dds");
        let run = |options: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_bcpack"))
                .arg("ttpf-export")
                .args(options)
                .arg(&temp.0)
                .arg("0")
                .arg(&out.0)
                .output()
                .unwrap()
        };
        assert!(run(&[]).status.success());
        let raw = fs::read(&out.0).unwrap();
        assert_eq!(
            raw[148..],
            want.iter().flatten().flatten().copied().collect::<Vec<_>>()
        );
        assert!(run(&["--mip", "2"]).status.success());
        let selected = fs::read(&out.0).unwrap();
        assert_eq!(get(&selected, 28), 1);
        assert_eq!(
            selected[148..],
            want.iter()
                .flat_map(|s| s[2].iter().copied())
                .collect::<Vec<_>>()
        );
        let preview = temp.derived("png");
        for (options, surface, mip) in if tm == 10 {
            vec![
                (vec![], 0, 0),
                (vec!["--cube", "1"], 6, 0),
                (vec!["--cube", "1", "--face", "nz", "--mip", "2"], 11, 2),
            ]
        } else {
            vec![(vec![], 0, 0), (vec!["--slice", "2", "--mip", "2"], 2, 2)]
        } {
            let result = Command::new(env!("CARGO_BIN_EXE_bcpack"))
                .arg("ttpf-export")
                .args(options)
                .arg(&temp.0)
                .arg("0")
                .arg(&preview.0)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let raw = fs::read(&preview.0).unwrap();
            let mut reader = png::Decoder::new(std::io::Cursor::new(raw))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let frame = reader.next_frame(&mut pixels).unwrap();
            let size = 256 >> mip;
            assert_eq!((frame.width, frame.height), (size, size));
            let expected = bcpack::pixels::blocks_to_rgba(
                Mode::Bc1,
                false,
                &want[surface][mip as usize],
                (size / 4) as usize,
                (size / 4) as usize,
                size as usize,
                size as usize,
            )
            .unwrap();
            assert_eq!(pixels, expected);
        }
        assert!(run(&["--slice", "1", "--mip", "2"]).status.success());
        let raw = fs::read(&out.0).unwrap();
        assert_eq!(raw[128..], want[1][2]);
        if tm == 10 {
            assert!(run(&["--cube", "1"]).status.success());
            let raw = fs::read(&out.0).unwrap();
            assert_eq!((get(&raw, 136), get(&raw, 140)), (4, 1));
            assert_eq!(
                raw[148..],
                want[6..]
                    .iter()
                    .flatten()
                    .flatten()
                    .copied()
                    .collect::<Vec<_>>()
            );
            for (face, name) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
                assert!(run(&["--cube", "1", "--face", name, "--mip", "1"])
                    .status
                    .success());
                assert_eq!(fs::read(&out.0).unwrap()[128..], want[6 + face][1]);
            }
        }
        let saved = fs::read(&out.0).unwrap();
        for args in [
            vec!["--slice", "999"],
            vec!["--slice", "-1"],
            vec!["--face", "bad"],
            vec!["--cube", "2"],
            vec!["--slice", "0", "--face", "px"],
            vec!["--mip", "31"],
        ] {
            assert!(!run(&args).status.success());
            assert_eq!(fs::read(&out.0).unwrap(), saved);
        }
    }
}

#[test]
fn bcpack_array_and_cube_tails_share_one_decoded_chunk_for_every_format() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    for dxgi in [71, 77, 80, 83, 95, 98] {
        let (mode, _) = bcpack::pixels::mode_from_dxgi(dxgi).unwrap();
        let bpe = mode.block_bytes();
        let size = 6 * 4096;
        let (chunk, _) = bcpack::encode::synthetic(mode, 17, size / bpe, 128);
        let expected = bcpack::decode_chunk(mode, &chunk, size / bpe, &window, &quads)
            .unwrap()
            .blocks;
        for (tm, dimension) in [(1, 1), (9, 2)] {
            let mut raw = image(&[(mode.codec(), size, chunk.clone())], 16, 16, 5, dxgi);
            let at = get(&raw, 16) as usize * 256;
            put(
                &mut raw,
                at + 20,
                (dxgi << 3) | (5 << 10) | (dimension << 21) | (tm << 24),
            );
            let store = Store::from_bytes(raw).unwrap();
            let tex = &store.textures().unwrap()[0];
            let mut decoder = TextureDecoder::new(&store, &window, &quads);
            let surfaces = decoder.subresources(tex).unwrap();
            let (places, _) = ttpf::mip_chain(mode, 1, 16, 16, 5).unwrap();
            let pat = if bpe == 8 { "xyyxxyxyx" } else { "yyxxyxyx" };
            for (slice, levels) in surfaces.iter().enumerate() {
                for (mip, level) in levels.iter().enumerate() {
                    let p = &places[mip];
                    let pw = p.pw as usize / 4;
                    let ph = p.ph as usize / 4;
                    let mut want = vec![0; level.blocks.len()];
                    for (stored, linear) in ttpf::untile_order(4096 / bpe, pw, ph, pat)
                        .into_iter()
                        .enumerate()
                    {
                        let linear = linear.unwrap();
                        let (x, y) = (linear % pw, linear / pw);
                        let (ox, oy) = (p.ox as usize / 4, p.oy as usize / 4);
                        if x >= ox && x < ox + level.bw && y >= oy && y < oy + level.bh {
                            let dst = ((y - oy) * level.bw + x - ox) * bpe;
                            let src = slice * 4096 + stored * bpe;
                            want[dst..dst + bpe].copy_from_slice(&expected[src..src + bpe]);
                        }
                    }
                    assert_eq!(level.blocks, want);
                }
            }
            assert_eq!(decoder.bcpack_chunks, 1);
            assert_eq!(decoder.cache_hits, 29);
        }
    }
}

#[test]
fn changing_bc6h_tables_invalidates_only_bc6h_cached_chunks() {
    use bcpack::{
        bc6h,
        encode::{self, Fragment},
        format,
    };
    let mut rows = vec![vec![0; 512]; 16];
    rows[15][0] = 10;
    let (d, x) = format::reference_codes(1, 0);
    for (l, value) in [(0, d), (1, x)] {
        let (e, o) = format::deinterleave(value);
        rows[l][0] = e;
        rows[l][1] = o;
    }
    let lanes: Vec<_> = rows
        .into_iter()
        .map(|symbols| {
            vec![Fragment {
                symbols,
                q: 0,
                z: 0,
            }]
        })
        .collect();
    let chunk = encode::encode_lanes(Mode::Bc6h.alphabet_bits(), &lanes).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(bc6h::DEFAULT_BC6H_JSON).unwrap();
    doc["endpoints"][1] = serde_json::json!(([[0x8000; 4]; 3]));
    let a = bc6h::Tables::from_json(&doc.to_string()).unwrap();
    let b = bc6h::Tables::empty();
    let (bc1chunk, _) = encode::synthetic(Mode::Bc1, 17, 512, 128);
    let raw = image(
        &[
            (Mode::Bc6h.codec(), 4096, chunk),
            (0, 4096, vec![0; 4096]),
            (Mode::Bc1.codec(), 4096, bc1chunk),
        ],
        16,
        16,
        1,
        95,
    );
    let store = Store::from_bytes(raw).unwrap();
    let tex = store.textures().unwrap().remove(0);
    let mut plain = tex.clone();
    plain.vstart = 4096;
    let mut other = tex.clone();
    other.vstart = 8192;
    other.dxgi = 71;
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    let mut decoder = TextureDecoder::new(&store, &window, &quads).with_bc6h_tables(Some(&a));
    let first = decoder.mip(&tex, 0).unwrap().blocks;
    decoder.mip(&plain, 0).unwrap();
    decoder.mip(&other, 0).unwrap();
    assert_eq!(decoder.cached_bytes(), 12288);
    decoder = decoder.with_bc6h_tables(Some(&a));
    assert_eq!(decoder.cached_bytes(), 12288);
    // A fresh decoder refuses B. Reusing a decoder must make the same decision.
    assert!(TextureDecoder::new(&store, &window, &quads)
        .with_bc6h_tables(Some(&b))
        .mip(&tex, 0)
        .is_err());
    decoder = decoder.with_bc6h_tables(Some(&b));
    assert!(decoder.mip(&tex, 0).is_err());
    assert_eq!(decoder.cached_bytes(), 8192);
    let hits = decoder.cache_hits;
    decoder.mip(&plain, 0).unwrap();
    decoder.mip(&other, 0).unwrap();
    assert_eq!(decoder.cache_hits, hits + 2);
    assert_eq!(decoder.bcpack_chunks, 2);
    // Exercise the LRU after selective eviction, then decode with A again.
    decoder.set_cache_capacity(4096);
    assert_eq!(decoder.cached_bytes(), 4096);
    decoder = decoder.with_bc6h_tables(Some(&a));
    assert_eq!(decoder.mip(&tex, 0).unwrap().blocks, first);
    assert_eq!(decoder.cached_bytes(), 4096);
    assert_eq!(decoder.bcpack_chunks, 3);
}

#[test]
fn fixture_directories_are_exclusive_and_cleanup_outputs_after_unwind() {
    let first = Temp::new(b"first");
    let other = Temp::new(b"other");
    assert_ne!(first.0.parent(), other.0.parent());
    let root = first.0.parent().unwrap().to_path_buf();
    let derived = first.derived("dds");
    fs::write(&derived.0, b"output").unwrap();
    drop(first);
    assert!(root.exists());
    assert_eq!(fs::read(&derived.0).unwrap(), b"output");
    drop(derived);
    assert!(!root.exists());
    let mut root = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let file = Temp::new(b"input");
        root = Some(file.0.parent().unwrap().to_path_buf());
        fs::write(file.0.with_extension("png"), b"derived output").unwrap();
        panic!("authored failure");
    }));
    assert!(result.is_err());
    assert!(!root.unwrap().exists());
    assert_eq!(fs::read(other.0.clone()).unwrap(), b"other");
}

#[test]
fn prepared_selections_keep_complete_extent_and_match_chain_decoding() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    let (image, want) = surface_image(71, 1, 3);
    let store = Store::from_bytes(image).unwrap();
    let tex = &store.textures().unwrap()[0];
    let mut decoder = TextureDecoder::new(&store, &window, &quads);
    let mut view = decoder.prepare(tex).unwrap();
    assert_eq!(view.subresource(2, 2).unwrap().blocks, want[2][2]);
    for (got, want) in view.slice_mips(1).unwrap().iter().zip(&want[1]) {
        assert_eq!(&got.blocks, want);
    }
    assert!(view.subresource(tex.mips, 0).is_err());
    assert!(view.slice_mips(tex.array_size).is_err());
    let all = view.subresources().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0][8].blocks, want[0][8]);
    // Preparing even an early selection must notice missing later allocation bytes.
    let (image, _) = surface_image(71, 1, 3);
    let mut short = Store::from_bytes(image).unwrap();
    short.chunks.pop();
    assert!(TextureDecoder::new(&short, &window, &quads)
        .prepare(tex)
        .is_err());
}

#[test]
fn table_termination_profiles_keep_every_chunk_for_both_sources() {
    for extra_zero in [false, true] {
        let mut bytes = image(
            &[(0, 4096, vec![19; 4096]), (0, 4096, vec![73; 4096])],
            4,
            4,
            1,
            71,
        );
        put(&mut bytes, 4, if extra_zero { 4 } else { 3 });
        let temp = Temp::new(&bytes);
        for store in [
            Store::from_bytes(bytes).unwrap(),
            Store::open(&temp.0).unwrap(),
        ] {
            assert_eq!(store.chunks.len(), 2);
            assert_eq!(store.plain_chunk(0).unwrap(), vec![19; 4096]);
            assert_eq!(store.plain_chunk(1).unwrap(), vec![73; 4096]);
            assert_eq!(store.chunks[1].vstart + store.chunks[1].vlen, store.vsize);
        }
    }
}
