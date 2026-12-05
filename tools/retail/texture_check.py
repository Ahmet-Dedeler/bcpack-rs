#!/usr/bin/env python3
# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Replay caller-local mip hashes against full-chain DDS exports without fitting.

Manifest: {"format":"bcpack-texture-cases-v1", "cases":[
  {"pool":"relative/pool.ttpf", "index":0, "width":4, "height":4, "dxgi":71,
   "mips":["64 lowercase SHA-256 hex digits per mip, largest first"]}
]}. Arrays/cubes replace "mips" with "slices": [[mip hashes], ...],
and set "cube": true for cubes (six faces per cube, DDS face order).
No game files are bundled. BCPACK_GAME_ROOT may supply --game-root.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile

BLOCK_BYTES = {70:8,71:8,72:8,76:16,77:16,78:16,79:8,80:8,81:8,
               82:16,83:16,84:16,94:16,95:16,96:16,97:16,98:16,99:16}


def cases_from_manifest(document, root):
    if (not isinstance(document, dict) or document.get("format") != "bcpack-texture-cases-v1"
            or not isinstance(document.get("cases"), list) or not document["cases"]):
        raise ValueError("invalid or empty texture cases manifest")
    result = []
    for row in document["cases"]:
        if not isinstance(row, dict):
            raise ValueError("invalid case object")
        for key in ("index", "width", "height", "dxgi"):
            if type(row.get(key)) is not int:
                raise ValueError(f"invalid {key}")
        if row["index"] < 0 or not 1 <= row["width"] <= 16384 or not 1 <= row["height"] <= 16384 or row["dxgi"] not in BLOCK_BYTES:
            raise ValueError("unsupported dimensions, format or index")
        chains_from_row(row)
        pool = row.get("pool")
        if not isinstance(pool, str) or not pool or Path(pool).is_absolute():
            raise ValueError("pool must be relative to game root")
        path = (root/pool).resolve()
        if not path.is_relative_to(root):
            raise ValueError("pool escapes game root")
        result.append((row,path))
    return result


def chains_from_row(row):
    cube = row.get("cube", False)
    if type(cube) is not bool:
        raise ValueError("invalid cube flag")
    if "slices" in row and "mips" in row:
        raise ValueError("use mips or slices, not both")
    chains = row.get("slices") if "slices" in row else [row.get("mips")]
    if (not isinstance(chains,list) or not 1 <= len(chains) <= 2048
            or (cube and (len(chains)%6 or row["width"]!=row["height"]))):
        raise ValueError("invalid surface count or cube dimensions")
    count = None
    for hashes in chains:
        if (not isinstance(hashes,list) or not 1 <= len(hashes) <= max(row["width"],row["height"]).bit_length()
                or (count is not None and len(hashes)!=count)
                or any(not isinstance(v,str) or len(v)!=64 or any(c not in "0123456789abcdef" for c in v) for v in hashes)):
            raise ValueError("invalid mip hashes")
        count = len(hashes)
    return chains, cube


def check_dds(raw, row):
    def u(at): return struct.unpack_from("<I",raw,at)[0]
    if len(raw)<128 or raw[:4]!=b"DDS " or u(4)!=124 or u(76)!=32 or not u(80)&4:
        raise ValueError("invalid DDS header")
    chains,cube = chains_from_row(row)
    if (u(16),u(12),u(28))!=(row["width"],row["height"],len(chains[0])):
        raise ValueError("DDS dimensions or mip count mismatch")
    if row["dxgi"]==71 and len(chains)==1 and not cube:
        if raw[84:88]!=b"DXT1": raise ValueError("expected BC1_UNORM DDS")
        at=128
    else:
        if len(raw)<148 or raw[84:88]!=b"DX10" or (u(128),u(132),u(136),u(140))!=(row["dxgi"],3,4 if cube else 0,len(chains)//6 if cube else len(chains)):
            raise ValueError("DDS format or resource declaration mismatch")
        if cube and (u(112)!=0xfe00 or not u(108)&8):
            raise ValueError("DDS cube caps mismatch")
        at=148
    for surface,hashes in enumerate(chains):
        for mip,expected in enumerate(hashes):
            size=((max(1,row["width"]>>mip)+3)//4)*((max(1,row["height"]>>mip)+3)//4)*BLOCK_BYTES[row["dxgi"]]
            level=raw[at:at+size]
            if len(level)!=size or hashlib.sha256(level).hexdigest()!=expected:
                raise ValueError(f"surface {surface}, mip {mip}: block hash mismatch")
            at+=size
    if at!=len(raw): raise ValueError("DDS has extra payload")


def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bcpack",type=Path,required=True)
    parser.add_argument("--manifest",type=Path,required=True)
    parser.add_argument("--game-root",type=Path,default=os.environ.get("BCPACK_GAME_ROOT"))
    args=parser.parse_args(argv)
    try:
        if args.game_root is None: raise ValueError("--game-root or BCPACK_GAME_ROOT is required")
        cases=cases_from_manifest(json.loads(args.manifest.read_text()),args.game_root.resolve())
        env=os.environ.copy();env.pop("BCPACK_BC6H_TABLES",None)
        with tempfile.TemporaryDirectory(prefix="bcpack-texture-check-") as tmp:
            output=Path(tmp)/"texture.dds"
            failures=0
            for i,(row,pool) in enumerate(cases):
                try:
                    run=subprocess.run([str(args.bcpack.resolve()),"ttpf-export",str(pool),str(row["index"]),str(output)],
                                       env=env,capture_output=True,timeout=180)
                    if run.returncode: raise ValueError("export refused")
                    check_dds(output.read_bytes(),row)
                    chains,_=chains_from_row(row)
                    print(f"case {i}: pass ({len(chains)} surfaces, {len(chains[0])} mips)")
                except (OSError,ValueError,subprocess.TimeoutExpired) as error:
                    failures+=1;print(f"case {i}: FAIL: {error}")
        return int(failures!=0)
    except (OSError,ValueError,TypeError) as error:
        parser.exit(1,f"texture-check: {error}\n")


if __name__=="__main__":
    raise SystemExit(main())
