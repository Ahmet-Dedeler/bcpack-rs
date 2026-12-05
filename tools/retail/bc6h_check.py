#!/usr/bin/env python3
# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Replay private BC6H hash observations through the CLI without fitting tables.

Manifest: {"format":"bcpack-bc6h-cases-v1", "cases":[
  {"chunk":"relative/path.chunk", "out_size":65536, "sha256":"64 lowercase hex digits"}
]}. Source files and outputs remain caller-local; only pass/fail is printed.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bcpack", type=Path, required=True)
    p.add_argument("--tables", type=Path, help="optional history override; default: bundled")
    p.add_argument("--manifest", type=Path, required=True)
    a = p.parse_args(argv)
    try:
        doc = json.loads(a.manifest.read_text())
        if (
            not isinstance(doc, dict)
            or doc.get("format") != "bcpack-bc6h-cases-v1"
            or not isinstance(doc.get("cases"), list)
            or not doc["cases"]
        ):
            raise ValueError("invalid or empty BC6H cases manifest")
        failures = 0
        with tempfile.TemporaryDirectory(prefix="bc6h-check-") as d:
            output = Path(d) / "result.blocks"
            for i, case in enumerate(doc["cases"]):
                if not isinstance(case, dict):
                    raise ValueError(f"invalid case {i} object")
                size = case.get("out_size")
                digest = case.get("sha256")
                if (
                    type(size) is not int
                    or size <= 0
                    or size % 16
                    or not isinstance(digest, str)
                    or len(digest) != 64
                    or any(c not in "0123456789abcdef" for c in digest)
                ):
                    raise ValueError(f"invalid case {i} size/hash")
                source = Path(case["chunk"])
                if not source.is_absolute():
                    source = a.manifest.resolve().parent / source
                output.unlink(missing_ok=True)
                command = [str(a.bcpack.resolve()), "decode-bc6h", str(source), str(size // 16), str(output)]
                if a.tables:
                    command.extend(["--bc6h-tables", str(a.tables)])
                environment = os.environ.copy()
                environment.pop("BCPACK_BC6H_TABLES", None)
                result = subprocess.run(command, env=environment, capture_output=True, timeout=120)
                good = (
                    result.returncode == 0
                    and output.is_file()
                    and output.stat().st_size == size
                    and hashlib.sha256(output.read_bytes()).hexdigest() == digest
                )
                failures += not good
                print(f"case {i}: " + ("PASS" if good else "FAIL"))
                if result.returncode:
                    print(result.stderr.decode(errors="replace").strip())
        print(
            f"{len(doc['cases']) - failures}/{len(doc['cases'])} BC6H observations matched"
        )
        return bool(failures)
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as e:
        p.exit(1, f"validation failed: {e}\n")


if __name__ == "__main__":
    raise SystemExit(main())
