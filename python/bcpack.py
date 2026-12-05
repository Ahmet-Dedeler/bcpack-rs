#!/usr/bin/env python3
# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Reference decoder for Xbox Series BCPack BC1 chunks (pure Python, stdlib only).

This is the readable mirror of the Rust decoder in ../src. It is slow (about
0.1-0.3 MB/s) and exists to pin down the format and to cross-check the Rust
code byte for byte. Run under `python3 -I`.

    python3 -I python/bcpack.py decode-bc1 CHUNK.bin BLOCKS OUT.bc1
    python3 -I python/bcpack.py symbols CHUNK.bin BLOCKS        # 12 lane symbol lists
    python3 -I python/bcpack.py selftest

Layers (docs/BCPACK_SPEC.md has the evidence for each):
  1. Entropy: 12 rANS lanes, each a cycle-level port of the `decoder` module in
     Microsoft's MIT-licensed silicon-rans Verilog (mdu_minirans.v), with its
     exact model tables (bcpack_tables.py, generated). Lanes share one byte stream:
     each clock the lanes that request a byte are served in lane order 0..11,
     at most 8 bytes per clock. Symbols leave in lockstep vectors (one per lane).
  2. Endpoints: lane 0 = back-reference distance into the last 256 blocks
     (refs before block 0 read a fixed preset window), lanes 2-7 = zigzag
     residuals of R0 G0 B0 R1 G1 B1 modulo 2^width.
  3. Indices: lanes 8-11 = 2x2 quadrants TL, TR, BL, BR; each symbol indexes
     a fixed 256-entry codebook of 2x2 patterns of BC1 2-bit codes.
  4. Output: BC1 blocks in stream order, which is the stored Gfx10 tile order.

Licensed MIT OR Apache-2.0. Tables: MIT, Copyright (c) Microsoft Corporation.
"""
from __future__ import annotations

import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from bcpack_tables import BASE_TABLE, FREQ_TABLE, RF_TABLE, RN_TABLE, RS_TABLE, TABLES_SHA256  # noqa: E402

DATA = os.path.join(os.path.dirname(HERE), "data")

L = 1 << 24
LEGAL = (L, L >> 8, L >> 16)
FEED_WINDOW = 8

# BC1 lane layout: alphabet_bits = symbol width - 1 (the Verilog `alphabet_bits` input)
BC1_ALPHABET_BITS = (7, 7, 4, 5, 4, 4, 5, 4, 7, 7, 7, 7)
BC1_ENDPOINT_WIDTHS = (5, 6, 5, 5, 6, 5)   # lanes 2..7 = R0 G0 B0 R1 G1 B1

IDLE, HDR0, HDR1, HDR2, PROC, DRAIN = range(6)


class BCPackError(ValueError):
    pass


# ---------------------------------------------------------------------------
# Model (mdu_minirans.v inverse / forward paths)
# ---------------------------------------------------------------------------
class Model:
    def __init__(self, eab, q):
        self.eab, self.q = eab, q
        self.base = BASE_TABLE[eab][q]
        self.freq = FREQ_TABLE[eab][q]
        self.rf = RF_TABLE[eab][q]
        self.rs = RS_TABLE[eab][q]
        self.rn = RN_TABLE[eab][q]
        self.nseg = eab + 2           # segment k is enabled iff eab >= k - 1

    def inverse(self, cf):
        """Symbol for the low 16 state bits: comparator chain, then reciprocal divide."""
        b = self.base
        seg = 0
        for k in range(self.nseg - 1, 0, -1):
            if cf >= b[k]:
                seg = k
                break
        base_x = 0 if seg == 0 else 1 << (seg - 1)
        dist = ((cf - b[seg]) + self.rn[seg]) & 0xFFFF
        steps = (((dist * self.rf[seg]) & 0xFFFFFFFF) >> 15 >> self.rs[seg]) & 0x1FF
        return (base_x + steps) & 0x1FF

    def forward(self, sym):
        """(freq, cumulative freq) of sym; slot 0 is reserved (cf 0 -> f-1, 1)."""
        if sym < 0 or sym >= 512:
            raise ValueError("rANS symbol %d out of range (must be 0..511)" % sym)
        seg = sym.bit_length()
        st = 0 if seg == 0 else 1 << (seg - 1)
        fa = self.freq[seg]
        cfa = (self.base[seg] + fa * (sym - st)) & 0xFFFF
        if cfa == 0:
            return (fa - 1) & 0xFFFF, 1
        return fa, cfa


_MODELS = {}


def model(eab, q):
    m = _MODELS.get((eab, q))
    if m is None:
        m = _MODELS[(eab, q)] = Model(eab, q)
    return m


# ---------------------------------------------------------------------------
# Cycle-level multi-lane decoder
# ---------------------------------------------------------------------------
class Lane:
    __slots__ = ("idx", "ab", "target", "state", "ib", "ib_full", "sym", "sym_full", "in_rem",
                 "out_rem", "p0", "p1", "hdr3", "flush", "q", "eab", "model", "done", "go",
                 "stall", "syms", "nbytes", "final", "frags")

    def __init__(self, idx, ab, target):
        self.idx, self.ab, self.target = idx, ab, target
        self.state = IDLE
        self.ib = 0
        self.ib_full = False
        self.sym = 0
        self.sym_full = False
        self.in_rem = self.out_rem = 0
        self.p0 = self.p1 = 0
        self.hdr3 = self.flush = False
        self.q = self.eab = 0
        self.model = None
        self.done = False
        self.go = True
        self.stall = False
        self.syms = []
        self.nbytes = 0
        self.final = None
        self.frags = []        # (header byte, payload budget)

    def need_byte(self):
        if self.ib_full:
            return False
        if self.state in (HDR0, HDR1, HDR2):
            return True
        return self.state == PROC and self.in_rem > 0

    def forward_state(self, x, sym):
        f, cf = self.model.forward(sym)
        return (f * (x >> 16) + (x & 0xFFFF) - cf) & 0xFFFFFFFF


def decode_lanes(data, alphabet_bits, targets, window=FEED_WINDOW, source=None):
    """Run the lanes over one shared byte stream.

    data: the chunk bytes (trailing zero padding allowed). source: optional
    callable(lane_index) -> next byte, used by the synthetic encoder to learn
    the interleave order (then `data` is ignored and the order is recorded).
    Returns dict(syms, consumed, cycles, lanes, order). Raises BCPackError
    unless every lane finished with a legal end state.
    """
    n = len(alphabet_bits)
    if type(window) is not int or not 1 <= window <= FEED_WINDOW:
        raise BCPackError("feed window must be in 1..=8")
    if n == 0 or n > 16:
        raise BCPackError("lane count %d not in 1..=16" % n)
    if len(targets) != n:
        raise BCPackError("targets length %d != lane count %d" % (len(targets), n))
    for i, ab in enumerate(alphabet_bits):
        if type(ab) is not int or not (0 <= ab <= 8):
            raise BCPackError("lane %d: alphabet_bits %d not in 0..=8" % (i, ab))
    for i, t in enumerate(targets):
        if type(t) is not int or not 0 < t <= 0x7fffffff:
            raise BCPackError("lane %d: bad symbol count %d" % (i, t))
    lanes = [Lane(i, alphabet_bits[i], targets[i]) for i in range(n)]
    slots = [False] * n
    pos = 0
    end = len(data) if source is None else 1 << 62
    order = []
    cycle = 0
    max_cycles = 64 * (sum(targets) + (len(data) if source is None else 0)) + 1000
    last_prog, last_change = None, 0
    while cycle < max_cycles:
        # phase 0: forward update, byte feed (lane order, <= window per clock), symbol hand-off
        served = 0
        for ln in lanes:
            sym_ready = not slots[ln.idx]
            blocked_out = ln.sym_full and not sym_ready
            need = ln.need_byte()
            req = need and not blocked_out
            valid = False
            byte = 0
            if req and served < window and pos < end:
                if source is None:
                    byte = data[pos]
                    valid = True
                else:
                    b = source(ln.idx)
                    if b is not None:
                        byte = b
                        valid = True
                        order.append(ln.idx)
            ln.stall = (need and not valid) or blocked_out
            if ln.stall:
                continue
            if ln.state in (PROC, DRAIN):
                ln.p0 = ln.forward_state(ln.p1, ln.sym) if ln.sym_full else ln.p1
            if valid:
                ln.ib = byte
                pos += 1
                served += 1
                ln.nbytes += 1
                ln.ib_full = True
            if ln.sym_full:
                slots[ln.idx] = True
                ln.syms.append(ln.sym)
                ln.sym_full = False
        # phase 1: header FSM, renormalisation, symbol decode
        for ln in lanes:
            if ln.stall:
                continue
            st = ln.state
            if st == IDLE:
                if ln.go:
                    ln.go = False
                    ln.state = HDR0
                    ln.out_rem = ln.target
                    ln.p0 = ln.p1 = 0
            elif st == HDR0:
                if ln.ib_full:
                    b = ln.ib
                    ln.ib_full = False
                    ln.in_rem = 0
                    ln.state = HDR1
                    ln.q = b & 15
                    ln.hdr3 = bool(b & 0x20)
                    ln.flush = bool(b & 0x10)
                    e = ln.ab - (b >> 6)
                    if e < 0:
                        e &= 15
                    ln.eab = e if e < 10 else 9
                    ln.frags.append([b, None])
                    if ln.eab > 8:
                        raise BCPackError("lane %d: header selects alphabet index %d" % (ln.idx, ln.eab))
            elif st == HDR1:
                if ln.ib_full:
                    ln.ib_full = False
                    ln.model = model(ln.eab, ln.q)
                    if ln.hdr3:
                        ln.in_rem = ln.ib
                        ln.state = HDR2
                    else:
                        ln.in_rem = ln.ib + 1
                        ln.state = PROC
                        ln.frags[-1][1] = ln.in_rem
            elif st == HDR2:
                if ln.ib_full:
                    ln.ib_full = False
                    ln.in_rem = ((ln.ib << 8) | (ln.in_rem & 0xFF)) + 257
                    ln.frags[-1][1] = ln.in_rem
                    ln.state = PROC
            else:  # PROC or DRAIN
                will = st == PROC and ln.p0 < L and ln.in_rem > 0 and ln.ib_full
                x = (((ln.p0 & 0xFFFFFF) << 8) | ln.ib) if will else ln.p0
                nsf = x > L and ln.out_rem > 0
                new_out = ln.out_rem - 1 if nsf else ln.out_rem
                ln.p1 = x
                ln.out_rem = new_out
                if nsf:
                    ln.sym = ln.model.inverse(x & 0xFFFF)
                ln.sym_full = nsf
                if st == PROC:
                    if will:
                        ln.in_rem -= 1
                        ln.ib_full = False
                    if ln.in_rem == 0:
                        if new_out > 0:
                            if x == L:
                                ln.state = HDR0
                                if ln.flush:
                                    ln.p1 = 0
                            else:
                                ln.state = DRAIN
                        else:
                            ln.done = True
                            ln.state = IDLE
                            ln.final = ln.forward_state(x, ln.sym) if nsf else x
                elif x <= L:
                    if ln.flush and x not in LEGAL:
                        raise BCPackError("lane %d: flushed fragment ended in an illegal state" % ln.idx)
                    if new_out > 0:
                        ln.state = HDR0
                        if ln.flush:
                            ln.p0 = ln.p1 = 0
                    else:
                        ln.done = True
                        ln.state = IDLE
                        ln.final = ln.forward_state(x, ln.sym) if nsf else x
        # lockstep symbol vector: released when every still-active lane has a symbol
        active = [i for i in range(n) if not (lanes[i].done and not lanes[i].sym_full and not slots[i])]
        if any(slots) and all(slots[i] for i in active):
            slots = [False] * n
        cycle += 1
        if all(ln.done and not ln.sym_full for ln in lanes):
            bad = [ln.idx for ln in lanes if ln.final not in LEGAL]
            if bad:
                raise BCPackError("lanes %s ended in an illegal state" % bad)
            return dict(syms=[ln.syms for ln in lanes], consumed=pos, cycles=cycle, order=order,
                        lanes=[dict(nbytes=ln.nbytes, final=ln.final, frags=ln.frags) for ln in lanes])
        prog = (pos, sum(len(ln.syms) for ln in lanes), sum(ln.state for ln in lanes))
        if prog != last_prog:
            last_prog, last_change = prog, cycle
        elif cycle - last_change > 64:
            raise BCPackError("no progress (stream truncated or not BCPack BC1) at byte %d" % pos)
    raise BCPackError("cycle limit reached")


def decode_symbols(chunk, blocks):
    """BC1 chunk -> 12 lane symbol lists (each `blocks` long). Checks that every
    byte after the last consumed one is zero padding."""
    r = decode_lanes(chunk, BC1_ALPHABET_BITS, [blocks] * 12)
    if any(chunk[r["consumed"]:]):
        raise BCPackError("non-zero bytes after the end of the stream (%d of %d consumed)"
                          % (r["consumed"], len(chunk)))
    return r["syms"], r


# ---------------------------------------------------------------------------
# BC1 semantics
# ---------------------------------------------------------------------------
def load_window(path=os.path.join(DATA, "bc1_window.json")):
    """Validated endpoint window (None for unavailable slots) and known-entry mask."""
    with open(path, encoding="utf-8") as handle:
        document = json.load(handle)
    slots = document.get('slots') if isinstance(document, dict) else None
    if not isinstance(slots, list) or len(slots) != 256:
        raise BCPackError('window needs 256 slots')
    result = [None]*256
    known = [False]*256
    for i,entry in enumerate(slots):
        if entry is None:continue
        row=entry.get('value') if isinstance(entry,dict) else None
        if not isinstance(row,list) or len(row)!=6 or any(type(v) is not int or not 0<=v<1<<bits for v,bits in zip(row,BC1_ENDPOINT_WIDTHS)):
            raise BCPackError('invalid endpoint window entry')
        result[i]=tuple(row);known[i]=True
    return result,known


def load_quad_table(path=os.path.join(DATA, "bc1_quad_table.json")):
    with open(path, encoding="utf-8") as handle:
        document=json.load(handle)
    entries=document.get('entries') if isinstance(document,dict) else None
    if not isinstance(entries,list) or len(entries)!=256:
        raise BCPackError('quad table needs 256 symbols')
    result=[None]*256
    seen=set()
    for entry in entries:
        if not isinstance(entry,dict):raise BCPackError('invalid quad entry')
        sym=entry.get('sym');codes=entry.get('codes')
        if type(sym) is not int or not 0<=sym<256 or sym in seen:
            raise BCPackError('invalid or duplicate quad symbol')
        seen.add(sym)
        if codes is None:continue
        if not isinstance(codes,list) or len(codes)!=4 or any(type(v) is not int or not 0<=v<4 for v in codes):
            raise BCPackError('invalid quadrant codes')
        result[sym]=tuple(codes)
    return result


def load_index_history(path=os.path.join(DATA, "bc1_index_history.json")):
    with open(path, encoding="utf-8") as handle:
        d = json.load(handle)
    slots = d.get("slots") if isinstance(d, dict) else None
    if not isinstance(slots, list) or len(slots) != 256:
        raise BCPackError("index history needs 256 slots")
    result = []
    for row in slots:
        if row is None:
            result.append(None)
            continue
        if not isinstance(row, list) or len(row) != 16 or any(type(v) is not int or not 0 <= v <= 3 for v in row):
            raise BCPackError("index history needs 16 integer positions in 0..3")
        result.append(sum(v << (2*p) for p,v in enumerate(row)))
    return result


def back_distance(v):
    """Lane 0 symbol -> distance: unzigzag(v) mod 256 (0 = no reference)."""
    return (v >> 1) if not (v & 1) else 255 - (v >> 1)


def unzigzag(v):
    return -((v + 1) >> 1) if v & 1 else v >> 1


def references(d, x):
    """Lane 0 (signed delta) and lane 1 (index reference) -> (endpoint, index) references."""
    return (x + unzigzag(d)) & 255, x


def _endpoints(syms, window, fitted=None):
    """Lanes 0-7 -> list of (R0, G0, B0, R1, G1, B1) per block, plus the number of
    blocks whose reference chain reaches an unfitted window slot."""
    n = len(syms[0])
    l0, l1 = syms[0], syms[1]
    res = [syms[2 + k] for k in range(6)]
    mods = [1 << w for w in BC1_ENDPOINT_WIDTHS]
    E = [None] * n
    tainted = [False] * n
    zero = (0, 0, 0, 0, 0, 0)
    for i in range(n):
        d, _ = references(l0[i] & 255, l1[i] & 255)
        t = False
        if d == 0:
            P = zero
        elif d <= i:
            P = E[i - d]
            t = tainted[i - d]
        else:
            slot = (i - d) & 255
            P = window[slot]
            t = P is None or (fitted is not None and not fitted[slot])
            if P is None: P = zero  # Diagnostic placeholder; strict decode rejects taint.
        E[i] = tuple((P[k] + unzigzag(res[k][i])) % mods[k] for k in range(6))
        tainted[i] = t
    return E, tainted


def endpoints(syms, window, fitted=None):
    """Diagnostic endpoint reconstruction and number of unknown endpoint blocks."""
    values,unknown=_endpoints(syms,window,fitted)
    return values,sum(unknown)


QUAD_ORIGIN = ((0, 0), (2, 0), (0, 2), (2, 2))   # (x, y) of TL, TR, BL, BR groups
GROUP_PIXEL = ((0, 0), (1, 0), (0, 1), (1, 1))   # codes order inside a group


def quad_masks(table):
    """symbol -> 32-bit index-word contribution for each of the 4 quadrants."""
    out = []
    for q, (ox, oy) in enumerate(QUAD_ORIGIN):
        row = []
        for codes in table:
            if codes is None:
                row.append(0)
                continue
            w = 0
            for k, (dx, dy) in enumerate(GROUP_PIXEL):
                x, y = ox + dx, oy + dy
                w |= codes[k] << (2 * (4 * y + x))
            row.append(w)
        out.append(row)
    return out


CODE_TO_LINE = (0, 3, 1, 2)   # BC1 codes 0, 2, 3, 1 sit at line positions 0, 1, 2, 3
LINE_TO_CODE = (0, 2, 3, 1)


def add_index_reference(word, ref_lines):
    """Residual index word + the reference block's line positions -> (word, lines)."""
    lines = 0
    for p in range(16):
        v = (CODE_TO_LINE[(word >> (2 * p)) & 3] + ((ref_lines >> (2 * p)) & 3)) & 3
        lines |= v << (2 * p)
    word = 0
    for p in range(16):
        word |= LINE_TO_CODE[(lines >> (2 * p)) & 3] << (2 * p)
    return word, lines


def assemble_bc1(syms, window, table, fitted=None, index_history=None):
    if index_history is None: index_history = load_index_history()
    E, endpoint_unknown = _endpoints(syms, window, fitted)
    index_unknown = [False]*len(E)
    masks = quad_masks(table)
    out = bytearray()
    lines = [0] * len(E)
    for i, e in enumerate(E):
        c0 = (e[0] << 11) | (e[1] << 5) | e[2]
        c1 = (e[3] << 11) | (e[4] << 5) | e[5]
        idx = masks[0][syms[8][i]] | masks[1][syms[9][i]] | masks[2][syms[10][i]] | masks[3][syms[11][i]]
        x = syms[1][i] & 255
        if 0 < x <= i:
            ref, unknown = lines[i-x], index_unknown[i-x]
        elif x > i:
            ref = index_history[(i-x)&255]
            unknown = ref is None
            ref = ref or 0
        else:
            ref, unknown = 0, False
        index_unknown[i] = unknown or any(table[syms[lane][i]] is None for lane in range(8,12))
        idx, lines[i] = add_index_reference(idx, ref)
        out += struct.pack("<HHI", c0, c1, idx)
    return bytes(out), sum(e or x for e,x in zip(endpoint_unknown,index_unknown))


def decode_bc1(chunk, blocks, window=None, table=None, index_history=None):
    """BCPack BC1 chunk bytes -> BC1 blocks (8 bytes each, stream / Gfx10 order)."""
    if window is None:
        window, fitted = load_window()
    else:
        fitted = None
    table = table or load_quad_table()
    syms, _ = decode_symbols(chunk, blocks)
    data, unknown = assemble_bc1(syms, window, table, fitted, index_history)
    if unknown:raise BCPackError("%d BC1 blocks depend on unknown table entries" % unknown)
    return data


# ---------------------------------------------------------------------------
# Self-test: synthetic vectors written by the Rust encoder (tests/vectors)
# ---------------------------------------------------------------------------
def selftest():
    import hashlib
    t = [BASE_TABLE, FREQ_TABLE, RF_TABLE, RS_TABLE, RN_TABLE]
    text = "".join(",".join(str(v) for e in tab for q in e for v in q) + "\n" for tab in t)
    assert hashlib.sha256(text.encode()).hexdigest() == TABLES_SHA256, "table checksum"
    # reciprocal inverse == exact division for every model and cf
    for eab in range(9):
        for q in range(16):
            m = model(eab, q)
            for cf in range(1, 65536, 7):
                s = m.inverse(cf)
                f, c = m.forward(s)
                assert c <= cf < c + f, (eab, q, cf, s)
    vdir = os.path.join(os.path.dirname(HERE), "tests", "vectors")
    n = 0
    for fn in sorted(os.listdir(vdir)) if os.path.isdir(vdir) else []:
        if not fn.endswith(".json"):
            continue
        v = json.load(open(os.path.join(vdir, fn)))
        chunk = bytes.fromhex(v["chunk_hex"])
        syms, _ = decode_symbols(chunk, v["blocks"])
        assert syms == v["symbols"], fn
        if "bc1_sha256" in v:
            # same test tables as tests/roundtrip.rs::test_tables
            win = [tuple((s * 7 + k * 13) % (1 << BC1_ENDPOINT_WIDTHS[k]) for k in range(6)) for s in range(256)]
            tab = [tuple((s >> (2 * k)) & 3 for k in range(4)) for s in range(256)]
            # Frozen hashes include diagnostic placeholders; they are not successful decodes.
            out, unknown = assemble_bc1(syms, win, tab, index_history=[None]*256)
            if unknown:
                try:decode_bc1(chunk,v['blocks'],window=win,table=tab,index_history=[None]*256)
                except BCPackError:pass
                else:raise AssertionError('unknown history must be refused')
            assert hashlib.sha256(out).hexdigest() == v["bc1_sha256"], fn
        n += 1
    print("selftest ok: tables, inverse, %d synthetic vectors" % n)


def main(argv):
    if len(argv) >= 2 and argv[1] == "selftest":
        selftest()
    elif len(argv) == 5 and argv[1] == "decode-bc1":
        data = open(argv[2], "rb").read()
        out = decode_bc1(data, int(argv[3]))
        open(argv[4], "wb").write(out)
        print("wrote %d blocks" % (len(out) // 8))
    elif len(argv) == 4 and argv[1] == "symbols":
        syms, r = decode_symbols(open(argv[2], "rb").read(), int(argv[3]))
        print("consumed %d bytes, %d cycles" % (r["consumed"], r["cycles"]))
        for i, s in enumerate(syms):
            print(i, " ".join(map(str, s)))
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    try:sys.exit(main(sys.argv))
    except (OSError, ValueError) as exc:
        print("bcpack: "+str(exc),file=sys.stderr)
        sys.exit(1)
