# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Synthetic validation of the caller-local full-chain hash replay tool."""
import hashlib
import importlib.util
from pathlib import Path
import struct
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("texture_check", Path(__file__).resolve().parents[1] / "tools/retail/texture_check.py")
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


class ReplayTests(unittest.TestCase):
    def test_manifest_rejects_invalid_shapes_and_escaping_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp).resolve()
            row={"pool":"test.ttpf","index":0,"width":4,"height":4,"dxgi":71,"mips":["0"*64]}
            def parse(row):
                return check.cases_from_manifest({"format":"bcpack-texture-cases-v1","cases":[row]},root)
            self.assertEqual(len(parse(row)),1)
            for key,bad in [("pool","../test.ttpf"),("pool","/absolute.ttpf"),("index",True),
                            ("width",0),("dxgi",1),("mips",[]),("mips",["x"*64]),("mips",["0"*64]*4)]:
                with self.assertRaises(ValueError):parse({**row,key:bad})
            with self.assertRaises(ValueError):check.cases_from_manifest({"cases":[]},root)

    def test_dds_level_boundaries_formats_and_trailing_data(self):
        levels=[bytes([v])*8 for v in (1,2,3)]
        row={"width":4,"height":4,"dxgi":71,"mips":[hashlib.sha256(b).hexdigest()for b in levels]}
        raw=bytearray(128)
        raw[:4]=b"DDS "
        for at,v in ((4,124),(12,4),(16,4),(28,3),(76,32)):
            struct.pack_into("<I",raw,at,v)
        raw[84:88]=b"DXT1";raw.extend(b"".join(levels))
        check.check_dds(raw,row)
        for bad in (raw[:-1],raw+b"x",raw[:128]+b"".join(reversed(levels))):
            with self.assertRaises(ValueError):check.check_dds(bad,row)
        with self.assertRaises(ValueError):check.check_dds(raw,{**row,"dxgi":72})


if __name__=="__main__":unittest.main()
