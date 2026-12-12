#!/usr/bin/env python3
"""Regression coverage for Tauridium 0.8.5 per-service page zoom."""

from frontend_source import read_frontend_source
from rust_sources import read_orchestration_sources

from pathlib import Path
import json
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
APP = read_frontend_source(ROOT)
API = (ROOT / "src/lib/api.ts").read_text(encoding="utf-8")
UI = (ROOT / "src/lib/ui.ts").read_text(encoding="utf-8")
UI_TEST = (ROOT / "src/lib/ui.test.ts").read_text(encoding="utf-8")
MAIN = read_orchestration_sources(ROOT)
README = (ROOT / "README.md").read_text(encoding="utf-8")


class ServiceZoomPatchTests(unittest.TestCase):
  def read(self, path: str) -> str:
    return (ROOT / path).read_text(encoding="utf-8")

  def test_release_identity_remains_synchronized(self) -> None:
    version = json.loads(self.read("package.json"))["version"]
    self.assertEqual(json.loads(self.read("package.json"))["version"], version)
    self.assertEqual(json.loads(self.read("src-tauri/tauri.conf.json"))["version"], version)
    self.assertIn(f'version = "{version}"', self.read("src-tauri/Cargo.toml"))
    self.assertIn(f'name = "tauridium"\nversion = "{version}"', self.read("src-tauri/Cargo.lock"))
    self.assertIn(f'INIT_VERSION = "{version}"', self.read("tools/init.py"))
    self.assertIn(f'$InitVersion = "{version}"', self.read("tools/init.ps1"))

  def test_patch_release_metadata_is_present(self) -> None:
    self.assertIn("## [0.8.5] - 2026-09-25", self.read("CHANGELOG.md"))
    self.assertIn(
      '<release version="0.8.5" date="2026-09-25">',
      self.read("data/dev.brani.tauridium.metainfo.xml"),
    )
    manifest = self.read("flatpak/dev.brani.tauridium.yml")
    current = tuple(map(int, json.loads(self.read("package.json"))["version"].split("-", 1)[0].split(".")))
    tags = re.findall(r"^\s*tag: v([0-9]+\.[0-9]+\.[0-9]+)$", manifest, flags=re.MULTILINE)
    self.assertEqual(len(tags), 1)
    self.assertLessEqual(tuple(map(int, tags[0].split("."))), current)
    self.assertIn(f"## [{tags[0]}] - ", self.read("CHANGELOG.md"))
    pins = re.findall(r"^\s*commit:\s*(\S+)$", manifest, flags=re.MULTILINE)
    self.assertEqual(len(pins), 1)
    self.assertRegex(pins[0], r"^[0-9a-f]{40}$")

  def test_zoom_uses_bounded_browser_style_levels_and_shortcuts(self) -> None:
    self.assertIn(
      "SERVICE_ZOOM_LEVELS = [50, 67, 80, 90, 100, 110, 125, 150, 175, 200]",
      UI,
    )
    for action, binding in {
      "zoomIn": "Ctrl+Shift+=",
      "zoomOut": "Ctrl+-",
      "resetZoom": "Ctrl+0",
    }.items():
      self.assertIn(f'{action}: "{binding}"', UI)
      self.assertIn(f'keybindings.insert("{action}".into(), "{binding}".into())', MAIN)
    self.assertIn("steps service zoom through bounded browser-style levels", UI_TEST)

  def test_backend_applies_saved_zoom_without_exposing_remote_ipc(self) -> None:
    create = MAIN.split("async fn create_service_webview", 1)[1].split(
      "struct ServiceViewRequest", 1
    )[0]
    command = MAIN.split("fn set_service_zoom", 1)[1].split(
      "fn get_distribution_info", 1
    )[0]
    self.assertIn("effective_service_zoom_percent", create)
    self.assertIn("webview.set_zoom", create)
    self.assertIn("persist_app_settings", command)
    self.assertIn("previous_percent", command)
    self.assertIn("additionally unable to restore", command)
    self.assertNotIn("core:webview:allow-set-webview-zoom", (ROOT / "src-tauri/capabilities/default.json").read_text(encoding="utf-8"))

  def test_zoom_is_persisted_as_validated_tauridium_local_metadata(self) -> None:
    self.assertIn("serviceZoomLevels: Record<string, number>", API)
    self.assertIn('"serviceZoomLevels".into()', MAIN)
    self.assertIn("validate_service_zoom_levels", MAIN)
    self.assertIn("SERVICE_ZOOM_MIN_PERCENT: u16 = 50", MAIN)
    self.assertIn("SERVICE_ZOOM_MAX_PERCENT: u16 = 200", MAIN)
    self.assertIn("patch_0805_service_zoom_defaults_persist_and_validate_safely", MAIN)

  def test_zoom_is_reachable_and_lifecycle_safe(self) -> None:
    self.assertIn('case "zoomIn": if (activeService)', APP)
    self.assertIn('case "zoomOut": if (activeService)', APP)
    self.assertIn('case "resetZoom": if (activeService)', APP)
    self.assertIn('text: "Reset zoom (100%)"', APP)
    self.assertIn('<div class="set-title">Page zoom</div>', APP)
    self.assertIn("serviceZoomOperations", APP)
    self.assertIn("copyOwnEntry(serviceZoomLevels, service.id, newId)", APP)
    self.assertIn("delete serviceZoomLevels[s.id]", APP)
    self.assertIn("page zoom, notifications", README)


if __name__ == "__main__":
  unittest.main()
