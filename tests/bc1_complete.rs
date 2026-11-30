// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
//! Authored BC1 preset addressing, arithmetic and malformed-table tests.
use bcpack::{
    bc1::{self, IndexHistory, QuadTable, Window},
    encode, format, rans,
};

#[test]
fn all_default_presets_and_quadrants_are_available() {
    assert_eq!(Window::default_table().fitted_count(), 255);
    assert!(IndexHistory::default_table().known.iter().all(|&v| v));
    let q = QuadTable::default_table();
    assert!(q.known.iter().all(|&v| v));
    // Every rank must denote one distinct pattern, including the four corrected ranks.
    assert_eq!(
        q.codes
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        256
    );
}

#[test]
fn preset_index_addressing_residuals_and_ring_wraps() {
    let n = 1030;
    let mut history = IndexHistory::empty();
    for slot in 0..256 {
        history.known[slot] = true;
        for p in 0..16 {
            history.lines[slot] |= (((slot + p) & 3) as u32) << (2 * p);
        }
    }
    let w = Window {
        slots: [[0; 6]; 256],
        fitted: [true; 256],
    };
    let q = QuadTable::from_codes([[2; 4]; 256]); // code 2 = +1 along endpoint line
    let mut symbols = vec![0; n * 12];
    let mut expected: Vec<[u8; 16]> = Vec::new();
    let codes = [0, 2, 3, 1];
    for i in 0..n {
        let distance = 255;
        let (d, x) = format::reference_codes(0, distance);
        symbols[i] = d as u16;
        symbols[n + i] = x as u16;
        let mut row = [0; 16];
        for (p, v) in row.iter_mut().enumerate() {
            let prior = if distance <= i {
                expected[i - distance][p]
            } else {
                (((i as isize - distance as isize).rem_euclid(256) as usize + p) & 3) as u8
            };
            *v = (prior + 1) & 3;
        }
        expected.push(row);
    }
    let lanes = rans::LaneOutput {
        lanes: 12,
        target: n,
        symbols: symbols.clone(),
        consumed: 0,
        cycles: 0,
        stats: vec![],
    };
    let out = bc1::assemble_with_history(&lanes, &w, &q, &history);
    assert_eq!(out.unfitted_blocks, 0);
    for (i, b) in out.blocks.as_chunks::<8>().0.iter().enumerate() {
        let want: u32 = expected[i]
            .iter()
            .enumerate()
            .map(|(p, &v)| codes[v as usize] << (2 * p))
            .sum();
        assert_eq!(&b[4..], &want.to_le_bytes(), "block {i}");
    }
    let rows: Vec<_> = symbols
        .chunks(n)
        .map(|row| {
            vec![encode::Fragment {
                symbols: row.to_vec(),
                q: 0,
                z: 0,
            }]
        })
        .collect();
    let chunk = encode::encode_lanes(&bc1::BC1_ALPHABET_BITS, &rows).unwrap();
    assert_eq!(
        bc1::decode_with_history(&chunk, n, &w, &q, &history)
            .unwrap()
            .blocks,
        out.blocks
    );
    history.known.fill(false);
    assert!(bc1::decode_with_history(&chunk, n, &w, &q, &history).is_err());
}

#[test]
fn index_history_json_rejects_invalid_rows_and_keeps_unknowns() {
    let mut rows = vec![serde_json::json!(vec![0; 16]); 256];
    rows[7] = serde_json::Value::Null;
    let parse = |rows: &[serde_json::Value]| {
        IndexHistory::from_json(&serde_json::json!({"slots":rows}).to_string())
    };
    let table = parse(&rows).unwrap();
    assert!(!table.known[7]);
    assert!(table.known[8]);
    for bad in [
        serde_json::json!([0]),
        serde_json::json!(vec![true; 16]),
        serde_json::json!(vec![4; 16]),
        serde_json::json!(vec![-1; 16]),
    ] {
        rows[8] = bad;
        assert!(parse(&rows).is_err());
    }
    assert!(parse(&rows[..255]).is_err());
}
