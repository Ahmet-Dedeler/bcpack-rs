// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
//! Authored BC6H fixtures; no game data or proprietary preset constants.
use bcpack::{
    bc1,
    bc6h::{self, State, Tables},
    encode::{self, Fragment},
    format::{self, Mode},
    pixels,
    rans::LaneOutput,
};

fn rows(blocks: usize) -> Vec<Vec<u16>> {
    vec![vec![0; blocks * 2]; 16]
}
fn lanes(s: Vec<Vec<u16>>) -> LaneOutput {
    LaneOutput {
        lanes: 16,
        target: s[0].len(),
        symbols: s.into_iter().flatten().collect(),
        consumed: 0,
        cycles: 0,
        stats: vec![],
    }
}
fn stream(s: Vec<Vec<u16>>) -> Vec<u8> {
    let ls: Vec<_> = s
        .into_iter()
        .map(|symbols| {
            vec![Fragment {
                symbols,
                q: 0,
                z: 0,
            }]
        })
        .collect();
    encode::encode_lanes(Mode::Bc6h.alphabet_bits(), &ls).unwrap()
}
fn refs(s: &mut [Vec<u16>], block: usize, ep: usize, ix: usize) {
    let (d, x) = format::reference_codes(ep, ix);
    for (l, value) in [(0, d), (1, x)] {
        let (e, o) = format::deinterleave(value);
        s[l][2 * block] = e;
        s[l][2 * block + 1] = o;
    }
}
fn table_doc() -> serde_json::Value {
    let mut ep = vec![serde_json::Value::Null; 256];
    let mut ix = ep.clone();
    ep[0] = serde_json::json!(([[0; 4]; 3]));
    ix[0] = serde_json::json!(([0; 16]));
    serde_json::json!({"format":"bcpack-bc6h-tables-v1","endpoints":ep,"indices":ix})
}
#[test]
fn all_modes_partitions_and_neutral_prediction_pack_to_128_bits() {
    for mode in 0..14 {
        for partition in 0..if mode < 10 { 32 } else { 1 } {
            let mut s = rows(1);
            s[15] = vec![mode, partition];
            let got = bc6h::assemble(&lanes(s), &Tables::empty()).unwrap();
            let neutral = State::default();
            assert_eq!(
                got.blocks,
                bc6h::pack(mode as u8, partition as u8, &neutral).unwrap()
            );
        }
    }
}
#[test]
fn simple_mode_11_has_authored_literal_bits_and_zero_hdr() {
    // A one-region unsigned BC6H zero: prefix 00011, six explicit zero
    // endpoint fields, zero indices. Prediction-domain fields are sign biased.
    let state = State {
        endpoints: [[0x8000; 4]; 3],
        indices: [-8; 16],
    };
    let block = bc6h::pack(10, 0, &state).unwrap();
    let mut expected = [0; 16];
    expected[0] = 3;
    assert_eq!(block, expected);
    assert_eq!(pixels::bc6h_block_half(&block, false), [[0; 3]; 16]);
    assert_eq!(pixels::bc6h_block_half(&block, true), [[0; 3]; 16]);
    let rgba = pixels::blocks_to_rgba(Mode::Bc6h, false, &block, 1, 1, 4, 4).unwrap();
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]));
}
#[test]
fn preset_endpoints_and_indices_are_independent_and_missing_values_refuse() {
    for (ep, ix) in [(1, 0), (0, 1), (255, 0), (0, 255)] {
        let mut s = rows(1);
        s[15][0] = 10;
        refs(&mut s, 0, ep, ix);
        assert!(bc6h::assemble(&lanes(s.clone()), &Tables::empty()).is_err());
        let mut doc = table_doc();
        if ep != 0 {
            doc["endpoints"][ep] = serde_json::json!(([[0x8000; 4]; 3]));
        }
        if ix != 0 {
            doc["indices"][ix] = serde_json::json!(([-8; 16]));
        }
        let t = Tables::from_json(&doc.to_string()).unwrap();
        assert_eq!(bc6h::assemble(&lanes(s), &t).unwrap().dictionary_refs, 1);
    }
}
#[test]
fn full_anchor_precision_is_kept_for_in_chunk_prediction() {
    let mut s = rows(2);
    s[15] = vec![0, 0, 10, 0];
    // In two-region mode 0/partition 0, pixel 15 is a three-bit anchor.
    // Its +1 signed predictor produces code 5; the packed anchor omits bit 2.
    s[14][1] = 8; // odd deinterleave -> zigzag 2 -> +1, aligned to four bits = +2.
    refs(&mut s, 1, 0, 1);
    let got = bc6h::assemble(&lanes(s), &Tables::empty()).unwrap();
    // Pixel 15 is no longer an anchor in single-region mode 10. Re-reading
    // the previous packed block would lose its high predictor bit here.
    let mut expected = State::default();
    expected.indices[15] = 2;
    assert_eq!(&got.blocks[16..], &bc6h::pack(10, 0, &expected).unwrap());
}

#[test]
fn malformed_controls_lanes_sizes_and_padding_are_rejected() {
    for control in [(14, 0), (10, 1), (0, 32)] {
        let mut s = rows(1);
        s[15] = vec![control.0, control.1];
        assert!(bc6h::assemble(&lanes(s), &Tables::empty()).is_err());
    }
    let mut s = rows(1);
    s[0][0] = 16;
    assert!(bc6h::assemble(&lanes(s), &Tables::empty()).is_err());
    let raw = stream(rows(1));
    for size in [0, 1, 15, 17, 31] {
        assert!(bc6h::decode(&raw, size, &Tables::empty()).is_err());
    }
    let mut padded = raw.clone();
    padded.extend([0; 16]);
    assert!(bc6h::decode(&padded, 16, &Tables::empty()).is_ok());
    padded.push(1);
    assert!(bc6h::decode(&padded, 16, &Tables::empty()).is_err());
    assert!(bc6h::decode(&raw[..raw.len() - 1], 16, &Tables::empty()).is_err());
    let mut bad = lanes(rows(1));
    bad.symbols.pop();
    assert!(bc6h::assemble(&bad, &Tables::empty()).is_err());
    assert!(bc6h::pack(14, 0, &State::default()).is_err());
    assert!(bc6h::pack(10, 1, &State::default()).is_err());
}
#[test]
fn table_json_rejects_invalid_shapes_numbers_and_neutral_state() {
    assert!(Tables::from_json(&table_doc().to_string()).is_ok());
    for value in [
        serde_json::json!(true),
        serde_json::json!(1.5),
        serde_json::json!(-1),
        serde_json::json!(65536),
        serde_json::json!("1"),
    ] {
        let mut d = table_doc();
        d["endpoints"][1] = serde_json::json!(([[0; 4]; 3]));
        d["endpoints"][1][0][0] = value;
        assert!(Tables::from_json(&d.to_string()).is_err());
    }
    for value in [
        serde_json::json!(true),
        serde_json::json!(1.5),
        serde_json::json!(-9),
        serde_json::json!(8),
        serde_json::json!("1"),
    ] {
        let mut d = table_doc();
        d["indices"][1] = serde_json::json!(([0; 16]));
        d["indices"][1][0] = value;
        assert!(Tables::from_json(&d.to_string()).is_err());
    }
    for (key, value) in [
        ("format", serde_json::json!("bad")),
        ("endpoints", serde_json::json!([])),
        ("indices", serde_json::json!([])),
    ] {
        let mut d = table_doc();
        d[key] = value;
        assert!(Tables::from_json(&d.to_string()).is_err());
    }
    let mut d = table_doc();
    d["indices"][0] = serde_json::Value::Null;
    assert!(Tables::from_json(&d.to_string()).is_err());
}
#[test]
fn high_level_api_supports_neutral_bc6h_blocks() {
    let raw = stream(rows(1));
    let out = bcpack::decode_chunk(
        Mode::Bc6h,
        &raw,
        1,
        &bc1::Window::default_table(),
        &bc1::QuadTable::default_table(),
    )
    .unwrap();
    assert_eq!(out.blocks.len(), 16);
    assert_eq!(out.unfitted_blocks, 0);
    assert_eq!(out.consumed, raw.len());
}
#[test]
fn signed_unsigned_hdr_and_reserved_modes() {
    let mut word = 3u128; // mode 11 explicit 10-bit endpoints
    for at in [5, 15, 25, 35, 45, 55] {
        word |= 512u128 << at;
    }
    let block = word.to_le_bytes();
    let unsigned = pixels::bc6h_block_half(&block, false);
    let signed = pixels::bc6h_block_half(&block, true);
    assert!(unsigned.iter().flatten().all(|&v| v & 0x8000 == 0));
    assert!(signed.iter().flatten().all(|&v| v & 0x8000 != 0));
    let rgba = pixels::blocks_to_rgba(Mode::Bc6h, true, &block, 1, 1, 3, 2).unwrap();
    assert_eq!(rgba.len(), 24);
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]));
    for reserved in [19, 23, 27, 31] {
        let mut b = [0; 16];
        b[0] = reserved;
        assert_eq!(pixels::bc6h_block_half(&b, false), [[0; 3]; 16]);
    }
    assert!(pixels::blocks_to_rgba(Mode::Bc6h, false, &[0; 15], 1, 1, 4, 4).is_err());
    assert!(pixels::blocks_to_rgba(Mode::Bc6h, false, &block, 1, 1, 5, 4).is_err());
}
#[cfg(feature = "ttpf")]
#[test]
fn dds_keeps_bc6h_typeless_unsigned_and_signed_identity() {
    for dxgi in [94, 95, 96] {
        let d = bcpack::ttpf::dds(&[3; 16], 4, 4, dxgi).unwrap();
        assert_eq!(&d[84..88], b"DX10");
        assert_eq!(u32::from_le_bytes(d[128..132].try_into().unwrap()), dxgi);
        assert_eq!(&d[148..], &[3; 16]);
    }
}

#[test]
fn tiny_negative_hdr_values_round_to_positive_zero() {
    // Mode 14: base = -1, delta = 0 in each channel. The final signed
    // unquantization truncates the tiny negative value to +0 half bits.
    let word = 15u128
        | (1023 << 5)
        | (1023 << 15)
        | (1023 << 25)
        | (63u128 << 39)
        | (63u128 << 49)
        | (63u128 << 59);
    assert_eq!(
        pixels::bc6h_block_half(&word.to_le_bytes(), true),
        [[0; 3]; 16]
    );
}

#[cfg(feature = "cli")]
#[test]
fn cli_table_flag_environment_precedence_and_refusal_preserve_output() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("bcpack-bc6h-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut s = rows(1);
    s[15][0] = 10;
    refs(&mut s, 0, 1, 0);
    fs::write(dir.join("source.chunk"), stream(s)).unwrap();
    fs::write(dir.join("out.bc6h"), b"keep").unwrap();
    let run = |args: &[&str], env: Option<&str>| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_bcpack"));
        c.args(args)
            .current_dir(&dir)
            .env_remove("BCPACK_BC6H_TABLES");
        if let Some(v) = env {
            c.env("BCPACK_BC6H_TABLES", v);
        }
        c.output().unwrap()
    };
    let base = ["decode-bc6h", "source.chunk", "1", "out.bc6h"];
    let bundled = run(&base, None);
    assert!(
        bundled.status.success(),
        "{}",
        String::from_utf8_lossy(&bundled.stderr)
    );
    assert_eq!(fs::read(dir.join("out.bc6h")).unwrap().len(), 16);
    // An explicit partial override must fail rather than borrowing a bundled entry.
    fs::write(dir.join("out.bc6h"), b"keep").unwrap();
    fs::write(dir.join("partial.json"), table_doc().to_string()).unwrap();
    let refused = run(
        &[
            "decode-bc6h",
            "source.chunk",
            "1",
            "out.bc6h",
            "--bc6h-tables",
            "partial.json",
        ],
        None,
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("endpoint preset 1 unavailable"));
    assert_eq!(fs::read(dir.join("out.bc6h")).unwrap(), b"keep");
    let mut doc = table_doc();
    doc["endpoints"][1] = serde_json::json!(([[0x8000; 4]; 3]));
    fs::write(dir.join("tables.json"), doc.to_string()).unwrap();
    let flagged = run(
        &[
            "decode-bc6h",
            "source.chunk",
            "1",
            "out.bc6h",
            "--bc6h-tables",
            "tables.json",
        ],
        Some("does-not-exist"),
    );
    assert!(
        flagged.status.success(),
        "{}",
        String::from_utf8_lossy(&flagged.stderr)
    );
    assert_eq!(fs::read(dir.join("out.bc6h")).unwrap().len(), 16);
    assert!(run(&base, Some("tables.json")).status.success());
    fs::write(dir.join("tables.json"), vec![b' '; 1024 * 1024 + 1]).unwrap();
    assert!(!run(&base, Some("tables.json")).status.success());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn long_chunks_preserve_separate_histories_across_ring_wraps() {
    let count = 600;
    let mut s = rows(count);
    let mut expected_indices = Vec::new();
    let mut expected = Vec::new();
    for i in 0..count {
        s[15][2 * i] = 10;
        let distance = i.min(255);
        refs(&mut s, i, usize::from(i != 0), distance);
        s[2][2 * i + 1] = 1; // Interleaved endpoint delta = zigzag(+1).
        s[14][2 * i] = 4; // Pixel 12 index delta = zigzag(+1).
        let prior = if distance == 0 {
            0
        } else {
            expected_indices[i - distance]
        };
        let index = ((prior + 1 + 8) & 15) - 8;
        expected_indices.push(index);
        let mut state = State::default();
        state.endpoints[0][0] = ((i + 1) * 64) as u16;
        state.endpoints[0][2] = state.endpoints[0][0];
        state.indices[12] = index;
        expected.extend_from_slice(&bc6h::pack(10, 0, &state).unwrap());
    }
    let raw = stream(s);
    let actual = bc6h::decode(&raw, count * 16, &Tables::empty()).unwrap();
    assert_eq!(actual.blocks, expected);
}

#[test]
fn default_tables_resolve_every_preset_without_external_files() {
    let window = bc1::Window::default_table();
    let quads = bc1::QuadTable::default_table();
    let tables = Tables::default();
    for slot in 1..=255 {
        for (ep, ix) in [(slot, 0), (0, slot)] {
            let mut s = rows(1);
            s[15][0] = 10;
            refs(&mut s, 0, ep, ix);
            let raw = stream(s);
            let out = bcpack::decode_chunk(Mode::Bc6h, &raw, 1, &window, &quads).unwrap();
            assert_eq!(out.blocks.len(), 16);
            assert_eq!(out.unfitted_blocks, 0);
            assert_eq!(out.dictionary_refs, 1);
            assert_eq!(out.blocks, bc6h::decode(&raw, 16, &tables).unwrap().blocks);
        }
    }
}
