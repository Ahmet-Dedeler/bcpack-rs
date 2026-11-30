# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Private BC6H replay-tool regressions; no game assets required."""

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "tools/retail/bc6h_check.py"
spec = importlib.util.spec_from_file_location("bc6h_check", SCRIPT)
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)


class ReplayTests(unittest.TestCase):
    def test_rejects_malformed_manifest_structures(self):
        with tempfile.TemporaryDirectory() as directory:
            manifest = Path(directory) / "cases.json"
            for text in ("[]", '{"format":"bcpack-bc6h-cases-v1","cases":[3]}'):
                manifest.write_text(text)
                with contextlib.redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit) as error:
                        checker.main(
                            ["--bcpack", "unused", "--manifest", str(manifest)]
                        )
                self.assertEqual(error.exception.code, 1)


if __name__ == "__main__":
    unittest.main()
