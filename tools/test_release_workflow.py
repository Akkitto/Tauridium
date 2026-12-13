#!/usr/bin/env python3
"""Regression coverage for non-mutating local release orchestration."""

from __future__ import annotations

from frontend_source import read_frontend_source
from rust_sources import read_orchestration_sources

import importlib.util
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def load_release_validator():
  path = ROOT / "tools/validate_release.py"
  spec = importlib.util.spec_from_file_location("tauridium_validate_release", path)
  if spec is None or spec.loader is None:
    raise RuntimeError("unable to load release validator")
  module = importlib.util.module_from_spec(spec)
  spec.loader.exec_module(module)
  return module


def load_clean_checker():
  path = ROOT / "tools/check_clean.py"
  spec = importlib.util.spec_from_file_location("tauridium_check_clean", path)
  if spec is None or spec.loader is None:
    raise RuntimeError("unable to load clean-worktree checker")
  module = importlib.util.module_from_spec(spec)
  spec.loader.exec_module(module)
  return module


class ReleaseWorkflowTests(unittest.TestCase):
  def test_release_validator_requires_shared_locked_frontend_native_probe(self) -> None:
    validator = load_release_validator()
    validator.validate_frontend_probe(*(validator.read(path) for path in (
      "tools/init.py", "tools/init.ps1", "tools/check_frontend.mjs",
    )))

  def test_release_validator_rejects_missing_frontend_probe_controls(self) -> None:
    validator = load_release_validator()
    sources = [validator.read(path) for path in (
      "tools/init.py", "tools/init.ps1", "tools/check_frontend.mjs",
    )]
    for index, marker in (
      (0, '["node", "tools/check_frontend.mjs"]'),
      (1, '& node.exe tools/check_frontend.mjs'),
      (2, 'assert.equal(rolldown.VERSION,'),
      (2, 'transformSync("tauridium-probe.ts", input,'),
      (2, 'lightningcss.transform('),
      (2, 'assert.equal(metadata.version,'),
      (2, 'require.resolve(fileURLToPath(binding.base))'),
      (2, 'NAPI_RS_NATIVE_LIBRARY_PATH'),
    ):
      with self.subTest(marker=marker):
        broken = list(sources)
        broken[index] = broken[index].replace(marker, "REMOVED-CONTROL")
        with self.assertRaisesRegex(SystemExit, "locked local frontend APIs"):
          validator.validate_frontend_probe(*broken)

  def test_generate_handler_parser_keeps_commands_after_cfg_attribute(self) -> None:
    validator = load_release_validator()
    source = """
      .invoke_handler(tauri::generate_handler![
        login,
        #[cfg(all(feature = \"native-distribution\", not(feature = \"flatpak\")))]
        check_native_update,
        get_audit_log,
      ])
    """
    handler = validator.extract_generate_handler_body(source)
    self.assertIn("check_native_update", handler)
    self.assertIn("get_audit_log", handler)

  def test_platform_specific_just_recipes_are_disjoint(self) -> None:
    validator = load_release_validator()
    justfile = (ROOT / "justfile").read_text(encoding="utf-8")
    validator.validate_just_recipe_platforms(justfile)

    malformed = justfile.replace("[unix]\npackage-handoff:", "package-handoff:", 1)
    with self.assertRaisesRegex(SystemExit, "duplicate just recipe 'package-handoff'"):
      validator.validate_just_recipe_platforms(malformed)

  def test_release_uses_non_mutating_format_check_and_clean_gates(self) -> None:
    justfile = (ROOT / "justfile").read_text(encoding="utf-8")
    self.assertIn("quality: rust-supply-chain fmt-check lint check test", justfile)
    self.assertIn("ci: quality build", justfile)
    self.assertIn("release: release-clean ci\n  just release-clean\n  just package-if-tagged", justfile)
    self.assertNotIn("release: release-clean ci release-clean package", justfile)
    self.assertIn("python3 tools/package_release.py --if-tagged", justfile)
    self.assertIn("tools/python.ps1 tools/package_release.py --if-tagged", justfile)
    self.assertIn(
      "fmt-check:\n  cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check",
      justfile,
    )
    self.assertNotIn("release: fmt lint", justfile)

  def test_release_cargo_gates_preserve_lockfile(self) -> None:
    justfile = (ROOT / "justfile").read_text(encoding="utf-8")
    for marker in (
      "cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked -- -D warnings",
      "cargo check --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked",
      "cargo test --manifest-path src-tauri/Cargo.toml --all-features --locked",
      "python3 tools/tauri_build.py --no-bundle --ci",
    ):
      self.assertIn(marker, justfile)


  def test_preview_keeps_the_release_dependency_chain_runnable(self) -> None:
    workflow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    parts = re.split(r"\n  ([a-z-]+):\n", workflow)
    jobs = dict(zip(parts[1::2], parts[2::2], strict=True))
    for job in ("chocolatey", "security", "nix", "arch", "gate", "handoff", "build",
                "scoop", "arch-binary", "verify", "sign", "finalize", "publish"):
      with self.subTest(job=job):
        # Skipping an ancestor job also skips descendants with implicit success().
        self.assertNotRegex(jobs[job], r"(?m)^    if:")
    self.assertIn("Preview inventory excludes the Arch binary package", jobs["arch-binary"])
    stable_steps = re.findall(r"^      - (?:uses:|name: Prepare|name: Verify)[^\n]*\n([^\n]*)",
                              jobs["arch-binary"], re.M)
    self.assertEqual(len(stable_steps), 5)
    for step in stable_steps:
      self.assertIn("!contains(github.ref_name, '-')", step)
    completion = jobs["completion"]
    self.assertIn("needs: publish", completion)
    self.assertIn("if: ${{ !cancelled() }}", completion)
    self.assertIn("PUBLICATION_RESULT: ${{ needs.publish.result }}", completion)
    self.assertIn('if [ "$PUBLICATION_RESULT" != success ]; then', completion)
    self.assertIn("exit 1", completion)

  def test_ci_and_tagged_release_enforce_locked_full_quality_gates(self) -> None:
    ci = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    release = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    justfile = (ROOT / "justfile").read_text(encoding="utf-8")
    for marker in (
      "cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked -- -D warnings",
      "cargo test --manifest-path src-tauri/Cargo.toml --all-features --locked",
      "cargo check --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked",
      "cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check",
      "python3 -m unittest discover -s tools -p 'test_*.py'",
      "npm run check",
      "npm test",
    ):
      self.assertIn(marker, justfile)
    self.assertIn("run: just ci", ci)
    self.assertIn("run: just ci", release)
    self.assertNotIn("cargo clippy --manifest-path", release)

  def test_production_runtime_uses_tauri_cli_and_raw_release_is_guarded(self) -> None:
    justfile = (ROOT / "justfile").read_text(encoding="utf-8")
    build_rs = (ROOT / "src-tauri/build.rs").read_text(encoding="utf-8")
    self.assertIn("build:\n  python3 tools/tauri_build.py --no-bundle --ci", justfile)
    main_rs = read_orchestration_sources(ROOT)
    package_release = (ROOT / "tools/package_release.py").read_text(encoding="utf-8")
    self.assertIn('std::env::var("PROFILE")', build_rs)
    self.assertIn("tauri_build::is_dev()", build_rs)
    self.assertIn("cargo:rustc-env=TAURIDIUM_BUILD_MODE", build_rs)
    self.assertIn("cargo:rustc-env=TAURIDIUM_TARGET", build_rs)
    self.assertIn("Refusing a development-mode release binary", build_rs)
    self.assertIn('env!("TAURIDIUM_BUILD_MODE")', main_rs)
    self.assertIn('env!("TAURIDIUM_TARGET")', main_rs)
    self.assertIn('"--build-info-file"', main_rs)
    self.assertIn("validate_build_info", package_release)
    self.assertIn("runtime_zip_name", package_release)
    self.assertIn('"win-x64"', package_release)
    self.assertIn('"linux-x64"', package_release)
    self.assertNotIn("FORBIDDEN_RUNTIME_MARKERS", package_release)

  def test_committed_rust_sources_match_native_rustfmt_baseline(self) -> None:
    main = read_orchestration_sources(ROOT)
    recipes = (ROOT / "src-tauri/src/recipes.rs").read_text(encoding="utf-8")

    # These are the exact forms emitted by rustfmt 1.97.1 on Windows for the
    # recipe code after its extraction into service modules. Keep this lightweight guard so artifact
    # packaging environments without Rust still reject the known drift.
    self.assertIn(
      "pub(crate) async fn recipe_config(\n    app: &AppHandle,\n    app_data: &Path,\n    recipe_id: &str,\n) -> Result<Value, String> {",
      main,
    )
    self.assertIn(
      'async fn recipe_webview_js(\n    app: &AppHandle,\n    app_data: &Path,\n    recipe_id: &str,\n) -> Option<(String, bool)> {',
      main,
    )
    self.assertIn(
      'let Some(id) = recipe.get("id").and_then(Value::as_str).map(str::to_owned) else {',
      recipes,
    )
    self.assertNotIn(
      'let Some(id) = recipe\n                .get("id")',
      recipes,
    )
    self.assertIn(
      '    creations: services::ServiceCreations,',
      main,
    )
    self.assertIn(
      '    let win = app.get_window("main").ok_or("Main window not found")?;',
      main,
    )
    self.assertIn(
      '    let text =\n        fs::read_to_string(path).map_err(|error| format!("Unable to read backup: {error}"))?;',
      (ROOT / "src-tauri/src/backup.rs").read_text(encoding="utf-8"),
    )
    backup = (ROOT / "src-tauri/src/backup.rs").read_text(encoding="utf-8")
    self.assertIn(
      '        let root =\n            std::env::temp_dir().join(format!("tauridium-backup-test-{}", std::process::id()));',
      backup,
    )
    self.assertIn(
      'pub(crate) fn persist_app_settings(\n    app: &AppHandle,\n    state: &AppState,\n    settings: &Value,\n) -> Result<(), String> {',
      main,
    )
    self.assertIn(
      '        let entry =\n            entry.map_err(|error| format!("Unable to read custom recipe entry: {error}"))?;',
      recipes,
    )
    self.assertIn(
      '            return Err(format!(\n                "Custom recipe folder uses a reserved Tauridium id: {id}"\n            ));',
      recipes,
    )
    self.assertIn(
      'pub(crate) fn validate_custom_recipe_backups(backups: &[CustomRecipeBackup]) -> Result<(), String> {',
      recipes,
    )
    self.assertIn(
      '    let parsed = Url::parse(&url).map_err(|error| format!("Invalid external URL: {error}"))?;',
      main,
    )
    self.assertNotIn(
      '    let parsed =\n        Url::parse(&url).map_err(|error| format!("Invalid external URL: {error}"))?;',
      main,
    )
    backup = (ROOT / "src-tauri/src/backup.rs").read_text(encoding="utf-8")
    local_profile = (ROOT / "src-tauri/src/local_profile.rs").read_text(encoding="utf-8")
    self.assertIn(
      '        let verified = load(staging).map_err(std::io::Error::other)?;',
      backup,
    )
    self.assertIn(
      '    Ok(path.with_file_name(format!(".{name}.tauridium-tmp-{}", std::process::id())))',
      backup,
    )
    self.assertIn(
      '        assert!(\n            !migrated\n                .summary(Path::new("legacy.json"))\n                .integrity_verified\n        );',
      backup,
    )
    self.assertIn(
      '        let root =\n            std::env::temp_dir().join(format!("tauridium-backup-size-test-{}", std::process::id()));',
      backup,
    )
    self.assertIn(
      '        let summary = sample().summary(path).with_recovery_backup_path(recovery);',
      backup,
    )
    self.assertIn(
      '                return Err(format!(\n                    "Backup contains duplicate local workspace id: {id}"\n                ));',
      local_profile,
    )
    self.assertIn(
      '    let raw = if raw.is_empty() {\n        service.id.trim()\n    } else {\n        raw\n    };',
      main,
    )
    self.assertIn(
      '    let theme = object\n        .get("theme")\n        .and_then(Value::as_str)\n        .unwrap_or_default();',
      main,
    )
    self.assertIn(
      '    for (key, label) in [("serviceOrder", "Service"), ("workspaceOrder", "Workspace")] {',
      main,
    )
    self.assertIn(
      'fn sync_services_menu(app: AppHandle, services: Vec<NativeServiceMenuEntry>) -> Result<(), String> {',
      main,
    )

  def test_download_notification_uses_valid_quoted_format_string(self) -> None:
    main = read_orchestration_sources(ROOT)
    self.assertIn(r'let message = format!("Downloaded \"{filename}\"");', main)
    self.assertIn('show_system_notification(webview.app_handle(), "Tauridium", Some(&message))', main)
    self.assertIn('.and_then(Path::file_name)', main)
    self.assertNotIn('format!("Downloaded "{}""', main)

  def test_tauridium_menu_opens_settings_and_exposes_about_quick_links(self) -> None:
    main = read_orchestration_sources(ROOT)
    app = read_frontend_source(ROOT)
    menu_builder = main.split("fn build_native_application_menu", 1)[1].split("#[derive(Clone, Copy)]", 1)[0]
    native_menu = main.split("// Native application menu", 1)[1].split("// Request notification", 1)[0]

    self.assertIn('"open-settings"', menu_builder)
    self.assertIn('"Settings"', menu_builder)
    self.assertIn('app.emit("open-settings", ())', native_menu)
    self.assertIn('"open-add-service"', menu_builder)
    self.assertIn('"Add Service"', menu_builder)
    self.assertIn('"Add Workspace"', menu_builder)
    self.assertIn('app.emit("open-add-workspace", ())', native_menu)
    self.assertIn("hide_service_webviews(app, &state);", native_menu)
    self.assertIn('Submenu::with_items(', menu_builder)
    self.assertIn('"About"', menu_builder)
    self.assertIn('"Project Homepage"', menu_builder)
    self.assertIn('"Project Source Code"', menu_builder)
    self.assertIn('"Author Homepage"', menu_builder)
    self.assertIn('open_external(PROJECT_HOMEPAGE)', native_menu)
    self.assertIn('open_external(PROJECT_SOURCE_CODE)', native_menu)
    self.assertIn('open_external(AUTHOR_HOMEPAGE)', native_menu)
    self.assertNotIn("PredefinedMenuItem::about", menu_builder + native_menu)
    self.assertIn('listen("open-settings", openAppSettings)', app)
    self.assertIn('listen("open-about", openAbout)', app)
    about_body = app.split("function openAbout()", 1)[1].split("function backupFileName", 1)[0]
    self.assertIn("hideServices().catch", about_body)
    self.assertIn('settingsTab = "about"', about_body)
    self.assertIn('view = "appSettings"', about_body)
    self.assertIn('["about", "About"]', (ROOT / "src/lib/settingsSearch.ts").read_text(encoding="utf-8"))
    self.assertIn('{:else if settingsTab === "about"}', app)
    self.assertIn('>Repository</span>', app)
    self.assertIn('github.com/Akkitto/Tauridium', app)
    self.assertIn('appMetadata?.license', app)
    self.assertIn('appMetadata?.author', app)

  def test_unix_initializer_bootstraps_tauri_cli_for_release_builds(self) -> None:
    init_py = (ROOT / "tools/init.py").read_text(encoding="utf-8")
    self.assertIn('def ensure_tauri_cli() -> None:', init_py)
    self.assertIn('["cargo", "tauri", "--version"]', init_py)
    self.assertIn(
      '[sys.executable, str(ROOT / "flatpak/prepare-tauri-cli.py"), "--install"]',
      init_py,
    )
    self.assertIn('ensure_pinned_rust_toolchain()\n      ensure_tauri_cli()\n      ensure_cargo_audit()\n      install_javascript_dependencies()', init_py)

  def test_release_packaging_requires_pinned_rustfmt_check(self) -> None:
    toolchain = (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
    package_release = (ROOT / "tools/package_release.py").read_text(encoding="utf-8")
    self.assertIn('channel = "1.97.1"', toolchain)
    self.assertIn('components = ["rustfmt", "clippy"]', toolchain)
    self.assertIn('def require_pinned_rustfmt_clean() -> None:', package_release)
    self.assertIn('\"cargo\",\n        \"fmt\",', package_release)
    self.assertIn('require_pinned_rustfmt_clean()\n  require_rust_supply_chain_clean()\n  release_version = version()', package_release)

  def test_clean_checker_reports_exact_dirty_path(self) -> None:
    with tempfile.TemporaryDirectory() as temp:
      root = Path(temp)
      tools = root / "tools"
      tools.mkdir()
      checker = tools / "check_clean.py"
      checker.write_text((ROOT / "tools/check_clean.py").read_text(encoding="utf-8"), encoding="utf-8")
      (root / "tracked.txt").write_text("clean\n", encoding="utf-8")
      subprocess.run(["git", "init", "-q", "-b", "master"], cwd=root, check=True)
      subprocess.run(["git", "config", "user.name", "Test"], cwd=root, check=True)
      subprocess.run(
        ["git", "config", "user.email", "test@example.invalid"], cwd=root, check=True
      )
      subprocess.run(["git", "config", "commit.gpgsign", "false"], cwd=root, check=True)
      subprocess.run(["git", "add", "."], cwd=root, check=True)
      subprocess.run(["git", "commit", "-q", "-m", "Proj: Test"], cwd=root, check=True)

      clean = subprocess.run(
        ["python3", str(checker)], cwd=root, text=True, capture_output=True, check=False
      )
      self.assertEqual(clean.returncode, 0)
      self.assertIn("Git worktree is clean", clean.stdout)

      (root / "tracked.txt").write_text("dirty\n", encoding="utf-8")
      dirty = subprocess.run(
        ["python3", str(checker)], cwd=root, text=True, capture_output=True, check=False
      )
      self.assertNotEqual(dirty.returncode, 0)
      self.assertIn("tracked.txt", dirty.stderr + dirty.stdout)

  def test_windows_clean_checker_ignores_unsupported_worktree_file_modes(self) -> None:
    checker = load_clean_checker()

    self.assertEqual(
      checker.git_status_command("nt"),
      [
        "git",
        "-c",
        "core.filemode=false",
        "status",
        "--porcelain",
        "--untracked-files=all",
      ],
    )
    self.assertEqual(
      checker.git_status_command("posix"),
      ["git", "status", "--porcelain", "--untracked-files=all"],
    )


if __name__ == "__main__":
  unittest.main()
