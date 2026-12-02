// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
//! Authored audit regressions; no game bytes or external decoder tables.

use bcpack::{bc1, bc7, bcn, encode, format::Mode, rans};

fn stream(mode: Mode, rows: Vec<Vec<u16>>) -> Vec<u8> {
    let lanes = rows
        .into_iter()
        .map(|symbols| {
            vec![encode::Fragment {
                symbols,
                q: 0,
                z: 0,
            }]
        })
        .collect::<Vec<_>>();
    encode::encode_lanes(mode.alphabet_bits(), &lanes).unwrap()
}
fn rows(mode: Mode, blocks: usize) -> Vec<Vec<u16>> {
    vec![vec![0; blocks * mode.symbols_per_block()]; mode.alphabet_bits().len()]
}
fn window() -> bc1::Window {
    bc1::Window {
        slots: [[0; 6]; 256],
        fitted: [true; 256],
    }
}
fn quads() -> bc1::QuadTable {
    bc1::QuadTable::from_codes([[0; 4]; 256])
}
fn bcn_tables(mode: Mode) -> bcn::Tables {
    let mut t = bcn::Tables::empty(bcn::Layout::of(mode).unwrap());
    t.pairs = bcn::PairTable::from_pairs([[0; 2]; 64]);
    t.quads = bcn::QuadTable::from_quads([[0; 4]; 256]);
    t
}
fn bc7_tables() -> bc7::Tables {
    let mut t = bc7::Tables::empty();
    t.control[0] = Some(bc7::Control {
        mode: 6,
        ..Default::default()
    });
    t
}

#[test]
fn exact_block_sizes_are_required() {
    for mode in [Mode::Bc3, Mode::Bc4, Mode::Bc5] {
        let t = bcn_tables(mode);
        let raw = stream(mode, rows(mode, 1));
        for len in [0, 1, mode.block_bytes() - 1, mode.block_bytes() + 1, 24] {
            if len.is_multiple_of(mode.block_bytes()) && len != 0 {
                continue;
            }
            assert!(
                bcn::decode_symbols(mode, &raw, len).is_err(),
                "{} size {len}",
                mode.name()
            );
            assert!(bcn::decode(&raw, len, &t).is_err());
        }
    }
    let raw = stream(Mode::Bc7, rows(Mode::Bc7, 1));
    for len in [0, 1, 8, 15, 17, 24] {
        assert!(bc7::decode_symbols(&raw, len).is_err(), "BC7 size {len}");
        assert!(bc7::decode(&raw, len, &bc7_tables()).is_err());
    }
    assert!(bcn::decode_symbols(Mode::Bc1, &stream(Mode::Bc1, rows(Mode::Bc1, 1)), 8).is_err());
}

#[test]
fn high_level_decoders_refuse_unknown_tables_and_controls() {
    let mut s = rows(Mode::Bc1, 1);
    s[0][0] = 1;
    let mut w = window();
    w.fitted = [false; 256];
    assert!(bc1::decode(&stream(Mode::Bc1, s.clone()), 1, &w, &quads()).is_err());
    assert!(bcpack::decode_chunk(Mode::Bc1, &stream(Mode::Bc1, s), 1, &w, &quads()).is_err());
    let mut s = rows(Mode::Bc1, 1);
    s[1][0] = 1;
    assert!(bc1::decode_with_history(
        &stream(Mode::Bc1, s),
        1,
        &window(),
        &quads(),
        &bc1::IndexHistory::empty()
    )
    .is_err());
    for mode in [Mode::Bc3, Mode::Bc4, Mode::Bc5] {
        let raw = stream(mode, rows(mode, 1));
        assert!(bcn::decode(
            &raw,
            mode.block_bytes(),
            &bcn::Tables::empty(bcn::Layout::of(mode).unwrap())
        )
        .is_err());
    }
    let raw = stream(Mode::Bc7, rows(Mode::Bc7, 1));
    assert!(bc7::decode(&raw, 16, &bc7::Tables::empty()).is_err());
}

#[test]
fn reserved_bc7_control_bit_is_not_ignored() {
    let mut s = rows(Mode::Bc7, 1);
    s[15][1] = 16;
    assert!(bc7::decode(&stream(Mode::Bc7, s), 16, &bc7_tables()).is_err());
}

#[test]
fn bc1_unknown_endpoint_and_index_chains_are_independent() {
    let mut s = rows(Mode::Bc1, 4);
    // Only block 0's endpoint is unknown. Block 1's endpoint is independent,
    // block 2 reads only block 0's known index state; block 3 reads block 1's endpoint.
    s[0][0] = 1;
    let (d, x) = bcpack::format::reference_codes(0, 2);
    s[0][2] = d as u16;
    s[1][2] = x as u16;
    let (d, x) = bcpack::format::reference_codes(2, 0);
    s[0][3] = d as u16;
    s[1][3] = x as u16;
    let l = bc1::decode_symbols(&stream(Mode::Bc1, s), 4).unwrap();
    let mut w = window();
    w.fitted[1] = false;
    assert_eq!(bc1::assemble(&l, &w, &quads()).unfitted_blocks, 1);
}

#[test]
fn bc7_json_requires_exact_types_and_known_values() {
    let doc = serde_json::json!({"control":[[0,0,6,0,0,0]],"dictionary":vec![serde_json::Value::Null;255]});
    assert!(bc7::Tables::from_json(&doc.to_string()).is_ok());
    let mut bad = doc.clone();
    bad["control"][0] = serde_json::json!([0, 0, 6, 0, 0, 0, null]);
    assert!(bc7::Tables::from_json(&bad.to_string()).is_err());
    for subsets in [
        serde_json::json!("1"),
        serde_json::json!(-1),
        serde_json::json!(true),
    ] {
        let mut bad = doc.clone();
        bad["dictionary"][0] = serde_json::json!({"subsets":subsets,"ep":vec![0;24],"ep_bits":vec![0;24],"ix":vec![0;32],"ix_bits":vec![0;32]});
        assert!(bc7::Tables::from_json(&bad.to_string()).is_err());
    }
    for ep in [true, false] {
        let mut bad = doc.clone();
        let mut e = serde_json::json!({"subsets":1,"ep":vec![0;24],"ep_bits":vec![8;24],"ix":vec![0;32],"ix_bits":vec![4;32]});
        if ep {
            e["ep"][0] = serde_json::Value::Null;
        } else {
            e["ix"][0] = serde_json::Value::Null;
        }
        bad["dictionary"][0] = e;
        assert!(bc7::Tables::from_json(&bad.to_string()).is_err());
    }
}

#[test]
fn flushed_entropy_fragments_must_converge() {
    let mut raw = vec![0x10, 3, 0, 0, 0, 0]; // A non-converging empty fragment, then a valid one.
    raw.extend(
        encode::encode_fragment(
            7,
            &encode::Fragment {
                symbols: vec![0],
                q: 0,
                z: 0,
            },
        )
        .unwrap(),
    );
    assert!(rans::decode_lanes_fast(&raw, &[7], 1).is_err());
    let mut src = rans::SliceSource { data: &raw, pos: 0 };
    assert!(rans::decode_lanes(&mut src, &[7], 1, raw.len()).is_err());
}

#[cfg(feature = "ttpf")]
mod store {
    use bcpack::ttpf::{self, Store};
    use std::io::Write;
    fn put(d: &mut [u8], at: usize, v: u32) {
        d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn image(codec: u8, payload: &[u8], pad: u32) -> Vec<u8> {
        let mut d = vec![0; 0x200 + payload.len()];
        d[..4].copy_from_slice(b"RDS5");
        put(&mut d, 4, 3);
        put(&mut d, 8, 4096);
        put(&mut d, 0x18, 2 | ((codec as u32) << 24));
        put(&mut d, 0x1c, pad << 20);
        let end = d.len().div_ceil(256) * 256;
        d.resize(end, 0);
        put(&mut d, 0x20, (end / 256) as u32 | (1 << 30));
        put(&mut d, 0x24, 0);
        d[0x200..0x200 + payload.len()].copy_from_slice(payload);
        d
    }
    #[test]
    fn sentinel_only_table_preserves_its_final_chunk() {
        let mut d = image(0, &vec![42; 4096], 0);
        put(&mut d, 4, 2); // One start and its end sentinel; no extra row.
        let st = Store::from_bytes(d).unwrap();
        assert_eq!(st.chunks.len(), 1);
        assert_eq!(st.plain_chunk(0).unwrap(), vec![42; 4096]);
    }
    #[test]
    fn nonzero_final_row_is_not_discarded() {
        for (a, b) in [(u32::MAX, 0), (0, 1), (1, 1)] {
            let mut d = image(0, &vec![42; 4096], 0);
            put(&mut d, 0x28, a);
            put(&mut d, 0x2c, b);
            assert!(Store::from_bytes(d).is_err());
        }
    }
    #[test]
    fn exactly_zero_final_row_is_optional() {
        let d = image(0, &vec![0; 4096], 0);
        let st = Store::from_bytes(d).unwrap();
        assert_eq!(st.chunks.len(), 1);
        assert_eq!(st.plain_chunk(0).unwrap().len(), 4096);
    }
    #[test]
    fn missing_or_repeated_end_markers_refuse() {
        for count in [0, 1, 4] {
            let mut d = image(0, &vec![0; 4096], 0);
            put(&mut d, 4, count);
            assert!(Store::from_bytes(d).is_err(), "count {count}");
        }
        let mut d = image(0, &vec![0; 4096], 0);
        put(&mut d, 4, 2);
        put(&mut d, 0x20, 0);
        put(&mut d, 0x24, 0);
        assert!(Store::from_bytes(d).is_err());
    }
    #[test]
    fn etpf_boundary_excludes_the_index_from_table_rows() {
        // 29 table rows end exactly at 0x100: 28 starts and one sentinel.
        // Header count 30 includes one non-table slot at the ETPF boundary.
        let mut d = vec![42; 0x200 + 28 * 4096];
        d[..0x200].fill(0);
        d[..4].copy_from_slice(b"RDS5");
        put(&mut d, 4, 30);
        put(&mut d, 8, 28 * 4096);
        put(&mut d, 16, 1);
        for i in 0..=28u32 {
            put(
                &mut d,
                0x18 + i as usize * 8,
                ((0x200 + i * 4096) / 256) | ((i & 3) << 30),
            );
            put(&mut d, 0x1c + i as usize * 8, i >> 2);
        }
        d[0x100..0x104].copy_from_slice(b"ETPF");
        let st = Store::from_bytes(d.clone()).unwrap();
        assert_eq!(st.chunks.len(), 28);
        assert_eq!(st.plain_chunk(27).unwrap(), vec![42; 4096]);
        assert!(st.textures().unwrap().is_empty());
        put(&mut d, 4, 31); // More than one declared row overlaps the index.
        assert!(Store::from_bytes(d).is_err());
    }
    #[test]
    fn invalid_chunk_extents_and_padding_refuse() {
        let valid = image(0, &vec![0; 4096], 0);
        assert!(Store::from_bytes(valid.clone()).is_ok());
        for which in 0..5 {
            let mut d = valid.clone();
            match which {
                0 => put(&mut d, 4, 0),
                1 => put(&mut d, 0x20, 1),
                2 => put(&mut d, 0x18, 2 | (1 << 31)),
                3 => put(&mut d, 0x20, 0x3ff_ffff),
                _ => {
                    put(&mut d, 0x18, 0);
                    put(&mut d, 0x1c, 4095 << 20);
                    put(&mut d, 0x20, 1);
                }
            }
            assert!(Store::from_bytes(d).is_err(), "case {which}");
        }
        let mut d = valid;
        d[0x1c..0x20].copy_from_slice(&(1u32 << 20).to_le_bytes());
        *d.last_mut().unwrap() = 1;
        let result = Store::from_bytes(d).and_then(|s| s.chunk_bytes(0, true).map(|_| ()));
        assert!(result.is_err());
    }
    #[test]
    fn zlib_requires_checksum_and_exact_output() {
        for bytes in [4095, 4096, 4097] {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(&vec![42; bytes]).unwrap();
            let packed = z.finish().unwrap();
            let pad = (256 - packed.len() % 256) % 256;
            let d = image(0x20, &packed, pad as u32);
            let st = Store::from_bytes(d).unwrap();
            assert_eq!(st.plain_chunk(0).is_ok(), bytes == 4096);
            if bytes == 4096 {
                for kind in 0..2 {
                    let mut p = packed.clone();
                    if kind == 0 {
                        p.truncate(p.len() - 1);
                    } else {
                        *p.last_mut().unwrap() ^= 1;
                    }
                    let pad = (256 - p.len() % 256) % 256;
                    let st = Store::from_bytes(image(0x20, &p, pad as u32)).unwrap();
                    assert!(st.plain_chunk(0).is_err(), "corruption {kind}");
                }
            }
        }
    }
    #[test]
    fn descriptor_counts_and_dimension_are_preserved() {
        let mut d = image(0, &vec![0; 4096], 0);
        let at = d.len();
        d.resize(at + 40, 0);
        put(&mut d, 16, (at / 256) as u32);
        d[at..at + 4].copy_from_slice(b"ETPF");
        put(&mut d, at + 8, 1);
        put(&mut d, at + 16, 3 | (3 << 14) | (5 << 28));
        put(
            &mut d,
            at + 20,
            2 | (71 << 3) | (1024 << 10) | (3 << 21) | (1 << 24),
        );
        let st = Store::from_bytes(d).unwrap();
        let textures = st.textures().unwrap();
        let t = &textures[0];
        assert_eq!(
            (t.mips, t.non_tail, t.array_size, t.dimension),
            (7, 2, 1025, 3)
        );
        let window = bcpack::bc1::Window {
            slots: [[0; 6]; 256],
            fitted: [true; 256],
        };
        let quads = bcpack::bc1::QuadTable::from_codes([[0; 4]; 256]);
        assert!(bcpack::texture_mip0(&st, t, &window, &quads).is_err());
    }
    #[test]
    fn detiling_rejects_missing_bytes_and_out_of_bounds_crops() {
        let place = ttpf::Place {
            w: 4,
            h: 4,
            off: 0,
            len: 4096,
            pw: 128,
            ph: 64,
            ox: 0,
            oy: 0,
        };
        assert!(ttpf::detile_bc1_checked(&vec![0; 4096], &place, 1).is_ok());
        assert!(ttpf::detile_bc1_checked(&vec![0; 4088], &place, 1).is_err());
        let mut crop = place.clone();
        crop.ox = 128;
        assert!(ttpf::detile_bc1_checked(&vec![0; 4096], &crop, 1).is_err());
        crop = place.clone();
        crop.oy = 1;
        assert!(ttpf::detile_bc1_checked(&vec![0; 4096], &crop, 1).is_err());
        assert!(ttpf::mip_chain_bc1(4, 64, 64, 1).is_none());
        assert!(ttpf::mip_chain_bc1(1, u32::MAX, 4, 1).is_none());
        let gap = ttpf::Place {
            w: 12,
            h: 8,
            off: 0,
            len: 48,
            pw: 12,
            ph: 8,
            ox: 0,
            oy: 0,
        };
        assert!(ttpf::detile_bc1_checked(&[0; 48], &gap, 1).is_err());
    }
    #[test]
    fn dds_preserves_srgb_and_checks_payload_size() {
        let b = [0; 8];
        let d = ttpf::dds(&b, 4, 4, 72).unwrap();
        assert_eq!(&d[84..88], b"DX10");
        assert_eq!(u32::from_le_bytes(d[128..132].try_into().unwrap()), 72);
        for (len, w, h) in [
            (0, 4, 4),
            (7, 4, 4),
            (9, 4, 4),
            (8, 0, 4),
            (8, u32::MAX, u32::MAX),
        ] {
            assert!(ttpf::dds(&vec![0; len], w, h, 71).is_err());
        }
    }
}

#[test]
fn missing_bc1_quadrants_refuse_and_propagate_only_indices() {
    let mut q = bc1::QuadTable::default_table();
    for rank in [229, 235, 247, 248] {
        q.known[rank] = false;
        let mut s = rows(Mode::Bc1, 3);
        s[8][0] = rank as u16;
        // Block 1 refers only to block 0's index, block 2 only to its endpoint.
        let (d, x) = bcpack::format::reference_codes(0, 1);
        s[0][1] = d as u16;
        s[1][1] = x as u16;
        let (d, x) = bcpack::format::reference_codes(2, 0);
        s[0][2] = d as u16;
        s[1][2] = x as u16;
        let raw = stream(Mode::Bc1, s);
        let lanes = bc1::decode_symbols(&raw, 3).unwrap();
        assert_eq!(bc1::assemble(&lanes, &window(), &q).unfitted_blocks, 2);
        assert!(bc1::decode(&raw, 3, &window(), &q).is_err());
        // A caller-authored known table remains usable; no global rank blacklist.
        assert!(bc1::decode(&raw, 3, &window(), &quads()).is_ok());
    }
}

#[test]
fn bc1_quad_json_preserves_unknown_and_rejects_duplicates() {
    let mut entries = (0..256)
        .map(|s| serde_json::json!({"sym":s,"codes":[0,0,0,0]}))
        .collect::<Vec<_>>();
    entries[1]["codes"] = serde_json::Value::Null;
    let q = bc1::QuadTable::from_json(&serde_json::json!({"entries":entries}).to_string()).unwrap();
    assert!(!q.known[1]);
    assert!(q.known[0]);
    entries[1]["sym"] = serde_json::json!(0);
    assert!(
        bc1::QuadTable::from_json(&serde_json::json!({"entries":entries}).to_string()).is_err()
    );
}

#[cfg(feature = "cli")]
mod cli {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
        process::{Command, Output},
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "bcpack-audit-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn run(dir: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_bcpack"))
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    }
    fn put(d: &mut [u8], at: usize, v: u32) {
        d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn store(raw: &[u8]) -> Vec<u8> {
        let end = (0x200 + raw.len()).div_ceil(256) * 256;
        let pad = end - 0x200 - raw.len();
        let mut d = vec![0; end];
        d[..4].copy_from_slice(b"RDS5");
        put(&mut d, 4, 3);
        put(&mut d, 8, 4096);
        put(&mut d, 0x18, 2 | (4 << 24));
        put(&mut d, 0x1c, (pad as u32) << 20);
        put(&mut d, 0x20, (end / 256) as u32 | (1 << 30));
        d[0x200..0x200 + raw.len()].copy_from_slice(raw);
        d
    }
    #[test]
    fn scan_reports_read_decode_and_emit_failures() {
        let t = Temp::new();
        assert!(!run(&t.0, &["scan", "missing.ttpf"]).status.success());
        fs::write(t.path("broken.ttpf"), store(&[255; 32])).unwrap();
        assert!(!run(&t.0, &["scan", "broken.ttpf"]).status.success());
        let raw = stream(Mode::Bc1, rows(Mode::Bc1, 512));
        fs::write(t.path("valid.ttpf"), store(&raw)).unwrap();
        assert!(run(&t.0, &["scan", "valid.ttpf"]).status.success());
        fs::create_dir_all(t.path("emit/valid_0.bc1")).unwrap();
        assert!(!run(&t.0, &["scan", "--emit", "emit", "valid.ttpf"])
            .status
            .success());
    }
    #[test]
    fn invalid_cli_arguments_and_failed_decode_preserve_output() {
        let t = Temp::new();
        fs::write(t.path("bad.bin"), [255; 32]).unwrap();
        fs::write(t.path("out.bc1"), b"keep").unwrap();
        for args in [
            vec!["scan", "--every", "0", "missing"],
            vec!["scan", "--typo", "missing"],
            vec!["decode-bc1", "bad.bin", "1", "out.bc1"],
        ] {
            assert!(!run(&t.0, &args).status.success());
        }
        assert_eq!(fs::read(t.path("out.bc1")).unwrap(), b"keep");
    }
    #[test]
    fn bc6h_symbols_and_neutral_block_rebuild_are_supported() {
        let t = Temp::new();
        fs::write(t.path("lane.bin"), stream(Mode::Bc6h, rows(Mode::Bc6h, 1))).unwrap();
        let r = run(&t.0, &["symbols", "--format", "bc6h", "lane.bin", "1"]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        assert!(run(&t.0, &["decode-bc6h", "lane.bin", "1", "out.bc6h"])
            .status
            .success());
    }
}
