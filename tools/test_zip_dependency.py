"""No withdrawn ZIP parser in the application or its Windows updater feature."""
from pathlib import Path
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]


class ZipDependencyTests(unittest.TestCase):
  def test_runtime_and_windows_updater_use_the_exact_maintained_parser(self):
    lock = tomllib.loads((ROOT / "src-tauri/Cargo.lock").read_text(encoding="utf-8"))
    self.assertEqual([row["version"] for row in lock["package"] if row["name"] == "zip"], ["9.9.0"])
    [updater] = [row for row in lock["package"] if row["name"] == "tauri-plugin-updater"]
    self.assertEqual(updater["version"], "2.14.1")
    self.assertEqual(updater["source"], "registry+https://github.com/rust-lang/crates.io-index")
    self.assertEqual(updater["checksum"], "d957abbcb3f9f6c76d22a3a0f012f30880640d0bccb5634d2b12a9937e4c872b")
    self.assertIn("zip", updater["dependencies"])



if __name__ == "__main__":
  unittest.main()
