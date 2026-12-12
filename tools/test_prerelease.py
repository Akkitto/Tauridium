"""Release channel invariants used at the native build and artifact boundaries."""
import unittest
from unittest import mock

import release_assets
import release_policy
from package_release import validate_build_info


class PrereleaseTests(unittest.TestCase):
  def test_supported_versions(self):
    self.assertFalse(release_policy.is_preview("1.1.0"))
    for channel in ("alpha", "beta", "rc"):
      self.assertTrue(release_policy.is_preview(f"1.1.0-{channel}.12"))
    for version in ("1.1.0-rc", "1.1.0-rc.01", "01.1.0", "1.1.0-rc.1/", "1.1.0+build"):
      with self.subTest(version=version), self.assertRaises(SystemExit):
        release_policy.is_preview(version)

  def test_preview_public_inventory_excludes_stable_update_feed_and_installer_family(self):
    stable = release_policy.public_names("1.1.0")
    self.assertIn("latest.json", stable)
    self.assertIn("tauridium-1.1.0-windows-x64.msi", stable)
    version = "1.1.0-rc.1"
    preview = release_policy.public_names(version)
    self.assertNotIn("latest.json", preview)
    self.assertFalse(any(name.endswith((".msi", ".deb", ".rpm", "-system.zip")) for name in preview))
    self.assertIn(f"tauridium-{version}-scoop-preview.json", preview)
    self.assertIn(f"tauridium-{version}-windows-x64-portable.zip.sig", preview)
    with mock.patch.object(release_assets, "version", return_value=version), self.assertRaisesRegex(SystemExit, "never produce"):
      release_assets.generate_updater_manifest(None, None, True)

  def test_preview_packager_requires_isolated_updater_free_binary(self):
    info = {"name": "Tauridium", "version": "1.1.0-rc.1", "buildMode": "production",
            "target": "x86_64-pc-windows-msvc", "identifier": "dev.brani.tauridium.preview",
            "distribution": {"updaterManagedExternally": True}}
    self.assertEqual(validate_build_info(info, info["version"])[1], "win-x64")
    for patch in ({"identifier": "dev.brani.tauridium"}, {"distribution": {"updaterManagedExternally": False}}):
      with self.subTest(patch=patch), self.assertRaisesRegex(SystemExit, "isolated identity"):
        validate_build_info({**info, **patch}, info["version"])
