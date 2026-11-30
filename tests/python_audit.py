# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Authored regression fixtures for the Python reference; no game bytes."""
import collections,json,sys,tempfile,unittest
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'python'))
import bcpack as bc


def fragment(values,width):
    state=1<<24;tail=[];unit=65536>>width
    for value in reversed(values):
        f=unit-(value==0);cf=max(1,value*unit)
        while state>=f<<16:tail.append(state&255);state>>=8
        state=((state//f)<<16)+state%f+cf
    raw=state.to_bytes(4,'big')+bytes(reversed(tail));return bytes((16,len(raw)-1))+raw

def encode(rows):
    q=[collections.deque(fragment(row,w+1))for row,w in zip(rows,bc.BC1_ALPHABET_BITS)];out=bytearray()
    def source(i):
        v=q[i].popleft();out.append(v);return v
    bc.decode_lanes(b'',bc.BC1_ALPHABET_BITS,[len(rows[0])]*12,source=source)
    assert not any(q);return bytes(out)


class ReferenceAudit(unittest.TestCase):
    def test_unknown_endpoint_index_and_rank_fail_closed(self):
        w=[(0,)*6]*256;table=[(0,)*4]*256;s=[[0]*2 for _ in range(12)]
        self.assertEqual(len(bc.decode_bc1(encode(s),2,window=w,table=table)),16)
        s[1][0]=1
        with self.assertRaises(bc.BCPackError):bc.decode_bc1(encode(s),2,window=w,table=table,index_history=[None]*256)
        s[1][0]=0;s[0][0]=1
        with patch.object(bc,'load_window',return_value=(w,[False]*256)):
            with self.assertRaises(bc.BCPackError):bc.decode_bc1(encode(s),2,table=table)
        s[0][0]=0;s[8][0]=7;table[7]=None
        with self.assertRaises(bc.BCPackError):bc.decode_bc1(encode(s),2,window=w,table=table)

    def test_explicit_loaded_window_preserves_unavailable_slots(self):
        rows=[[0]*2 for _ in range(12)];table=[(0,)*4]*256
        slots=[{"value":[0]*6}for _ in range(256)];slots[1]=None
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/"window.json";path.write_text(json.dumps({"slots":slots}))
            window,known=bc.load_window(path)
            self.assertFalse(known[1])
            # An unused unavailable slot must not prevent a literal decode.
            self.assertEqual(len(bc.decode_bc1(encode(rows),2,window=window,table=table)),16)
            rows[0][0]=1  # Endpoint distance 255, addressing preset slot 1.
            rows[0][1]=2  # Propagate the unknown endpoint through a prior block.
            with self.assertRaises(bc.BCPackError):
                bc.decode_bc1(encode(rows),2,window=window,table=table)
            with patch.object(bc,'load_window',return_value=(window,known)):
                with self.assertRaises(bc.BCPackError):bc.decode_bc1(encode(rows),2,table=table)
            slots[1]={"value":[0]*6};path.write_text(json.dumps({"slots":slots}))
            window,_=bc.load_window(path)
            self.assertEqual(len(bc.decode_bc1(encode(rows),2,window=window,table=table)),16)

    def test_invalid_flushed_fragment_is_not_erased(self):
        raw=bytes([16,3,0,0,0,0])+fragment([0],8)
        with self.assertRaises(bc.BCPackError):bc.decode_lanes(raw,[7],[1])

    def test_invalid_arguments_and_padding(self):
        for bits,targets,window in [([7],[True],8),([True],[1],8),([7],[1],0),([7],[1],9),([7],[],8)]:
            with self.assertRaises(bc.BCPackError):bc.decode_lanes(b'',bits,targets,window=window)
        s=[[0]*2 for _ in range(12)];raw=encode(s)
        self.assertEqual(bc.decode_symbols(raw+b'\0'*5,2)[0],s)
        for damaged in (raw[:-1],raw+b'\1'):
            with self.assertRaises(bc.BCPackError):bc.decode_symbols(damaged,2)

    def test_table_shapes_duplicates_and_unknown_ranks(self):
        with tempfile.TemporaryDirectory() as directory:
            p=Path(directory)/'table.json'
            for d in [{},[],{'slots':[]},{'slots':[{'value':[True]*6}]*256}]:
                p.write_text(json.dumps(d))
                with self.assertRaises(bc.BCPackError):bc.load_window(p)
            entries=[{'sym':s,'codes':[(s>>(2*p))&3 for p in range(4)]}for s in range(256)]
            entries[7]['codes']=None;p.write_text(json.dumps({'entries':entries}))
            self.assertIsNone(bc.load_quad_table(p)[7])
            entries[8]['sym']=7;p.write_text(json.dumps({'entries':entries}))
            with self.assertRaises(bc.BCPackError):bc.load_quad_table(p)

    def test_independent_unknown_components(self):
        w=[(0,)*6]*256;known=[True]*256;known[1]=False;table=[(0,)*4]*256
        s=[[0]*4 for _ in range(12)];s[0][0]=1
        s[0][2]=3;s[1][2]=2;s[0][3]=4
        _,n=bc.assemble_bc1(s,w,table,known);self.assertEqual(n,1)

    def test_index_presets_and_invalid_shapes(self):
        slots=bc.load_index_history()
        self.assertEqual(len(slots),256)
        self.assertTrue(all(v is not None for v in slots))
        rows=[[0]*4 for _ in range(12)];rows[1]=[3,2,1,3]
        window=[(0,)*6]*256;table=[(0,)*4]*256
        history=[None]*256;history[253]=0x55555555;history[255]=0xaaaaaaaa
        output,unknown=bc.assemble_bc1(rows,window,table,index_history=history)
        self.assertEqual(unknown,0)
        words=[int.from_bytes(output[i+4:i+8],"little")for i in range(0,len(output),8)]
        self.assertEqual(words,[0xaaaaaaaa,0xffffffff,0xffffffff,0xaaaaaaaa])
        with tempfile.TemporaryDirectory() as tmp:
            path=Path(tmp)/"index.json"
            for bad in [[],[None]*255,[[True]*16]*256,[[4]*16]*256]:
                path.write_text(json.dumps({"slots":bad}))
                with self.assertRaises(bc.BCPackError):bc.load_index_history(path)



class ImportTests(unittest.TestCase):
    def test_importer_keeps_unknowns_and_rejects_coercion(self):
        import contextlib
        import importlib.util
        import io
        spec = importlib.util.spec_from_file_location("table_importer", Path(__file__).resolve().parents[1] / "tools/import_tables.py")
        importer = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(importer)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "data").mkdir()
            importer.ROOT = tmp
            entries = [{"sym": s, "codes": [(s >> (2 * k)) & 3 for k in range(4)]} for s in range(256)]
            entries[1]["codes"] = None
            source = root / "input.json"
            source.write_text(json.dumps({"format": "authored", "source": "synthetic", "entries": entries}))
            with contextlib.redirect_stdout(io.StringIO()):
                importer.import_quad(source)
            out = json.loads((root / "data/bc1_quad_table.json").read_text())
            self.assertIsNone(out["entries"][1]["codes"])
            self.assertFalse(out["bijection"])
            for bad in [True, "1", 1.5]:
                with self.assertRaises(ValueError):
                    importer._validate_endpoint_value(0, [bad, 0, 0, 0, 0, 0])


if __name__=='__main__':unittest.main()
