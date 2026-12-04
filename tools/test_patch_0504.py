#!/usr/bin/env python3
"""Regression coverage for Tauridium 0.5.4 shortcuts, preloading, and hibernation."""

from frontend_source import read_frontend_source
from rust_sources import read_orchestration_sources

from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
APP = read_frontend_source(ROOT)
UI = (ROOT / "src/lib/ui.ts").read_text(encoding="utf-8")
UI_TEST = (ROOT / "src/lib/ui.test.ts").read_text(encoding="utf-8")
MAIN = read_orchestration_sources(ROOT)


class ShortcutPreloadHibernationPatchTests(unittest.TestCase):
  def test_all_default_keybindings_share_layout_stable_matching(self) -> None:
    defaults = {
      "quickWorkspaceSwitch": "Ctrl+D",
      "quickServiceSwitch": "Ctrl+S",
      "openSettings": "Ctrl+,",
      "addService": "Ctrl+N",
      "addWorkspace": "Ctrl+Shift+N",
      "nextService": "Ctrl+Tab",
      "previousService": "Ctrl+Shift+Tab",
      "nextWorkspace": "Ctrl+Alt+ArrowDown",
      "previousWorkspace": "Ctrl+Alt+ArrowUp",
      "reloadService": "Ctrl+R",
      "reloadApp": "Ctrl+Shift+R",
      "toggleDevtools": "Ctrl+Alt+I",
    }
    for action, binding in defaults.items():
      self.assertIn(f'{action}: "{binding}"', UI)
      self.assertIn(f'keybindings.insert("{action}".into(), "{binding}".into())', MAIN)
    self.assertIn('if (/^Key[A-Z]$/.test(event.code)) return event.code.slice(3);', UI)
    self.assertIn('Comma: ","', UI)
    self.assertIn('var code = String(e.code || \'\');', MAIN)
    self.assertIn('Comma:\',\'', MAIN)
    self.assertIn('"," => "Comma"', MAIN)
    self.assertIn('expect(strokes).toEqual(Object.values(DEFAULT_KEYBINDINGS));', UI_TEST)

  def test_preload_keeps_webviews_alive_offscreen_until_first_use(self) -> None:
    lifecycle = (ROOT / "src-tauri/src/services/lifecycle.rs").read_text(encoding="utf-8")
    webview = (ROOT / "src-tauri/src/services/webview.rs").read_text(encoding="utf-8")
    preload = lifecycle.split("async fn preload_service", 1)[1].split("fn hide_service_webviews", 1)[0]
    create = webview.split("async fn create_service_webview", 1)[1]
    show = lifecycle.split("async fn show_service", 1)[1].split("async fn preload_service", 1)[0]
    self.assertIn('let offscreen = LogicalPosition::new(-30000.0, 0.0);', preload)
    self.assertNotIn('wv.hide()', preload)
    self.assertIn('.focused(false)', create)
    self.assertIn('creation.commit', create)
    self.assertIn('automatic_preload_blocked', preload)
    self.assertIn('window.is_visible()', lifecycle)
    self.assertIn('window.is_minimized()', lifecycle)
    self.assertGreaterEqual(create.count('creation_blocked(state, win'), 2)
    activate = lifecycle.split('fn activate_service_webview', 1)[1].split("#[tauri::command]", 1)[0]
    self.assertIn('park_service(&wv, hidden, Some(size));', activate)
    self.assertIn('let _ = wv.show();', activate)
    self.assertIn('let _ = wv.set_focus();', activate)
    self.assertIn('PerformanceMode::from_settings(&settings) == PerformanceMode::Performance', lifecycle)
    self.assertIn('creation.wait_turn().await', preload)
    self.assertIn('creation.wait_turn().await', show)
    self.assertIn('state.desired_active.lock().unwrap().as_deref() == Some(service_id.as_str())', show)
    self.assertIn('activate_service_webview(&app, &state, service_id, pos, size)', show)

  def test_hidden_panels_do_not_suspend_background_preloads(self) -> None:
    hide = MAIN.split("fn hide_service_webviews", 1)[1].split("fn hide_all_services", 1)[0]
    self.assertIn('hide_inactive || active.as_deref() == Some(sid.as_str())', hide)
    park = MAIN.split('fn park_service', 1)[1].split('fn refresh_inactive_service_visibility', 1)[0]
    self.assertIn('if hidden {', park)
    self.assertIn('let _ = webview.hide();', park)
    self.assertIn('let _ = webview.set_position(LogicalPosition::new(-30000.0, 0.0));', park)
    self.assertIn('let _ = webview.show();', park)
    self.assertNotIn('.close()', hide)

  def test_hibernation_is_off_by_default_and_only_explicit_timers_close_services(self) -> None:
    self.assertIn('hibernationTimer: 0,', APP)
    self.assertIn('settings.insert("hibernationTimer".into(), 0.into())', MAIN)
    reconcile = APP.split("function reconcileHibernationTimers", 1)[1].split("function selectService", 1)[0]
    self.assertIn('for (const id of [...hibTimers.keys()]) clearHibTimer(id);', reconcile)
    self.assertIn('if (!(appSettings.hibernationTimer > 0))', reconcile)
    self.assertIn('if (appSettings.preloadServices) preloadRest(activeId ?? undefined);', reconcile)
    schedule = APP.split("function scheduleHibernation", 1)[1].split("function reconcileHibernationTimers", 1)[0]
    self.assertIn('svc?.isHibernationEnabled !== true', schedule)
    self.assertIn('hibernateService(sid)', schedule)
    self.assertIn('activeId === sid', schedule)
    self.assertIn('if (key === "hibernationTimer") reconcileHibernationTimers();', APP)

  def test_preload_toggle_applies_immediately_and_stale_chains_cannot_resume(self) -> None:
    queue = (ROOT / "src/lib/controllers/servicePreload.ts").read_text(encoding="utf-8")
    self.assertIn('function cancelPreloading()', APP)
    self.assertIn('preloadQueue.replace([])', APP)
    self.assertIn('if (generation === this.generation)', queue)
    self.assertIn('!this.exposed', queue)
    apply = APP.split('if (key === "preloadServices" || key === "performanceMode")', 1)[1]
    apply = apply.split('if (key === "performanceMode" || key === "fetchMissingServiceIcons")', 1)[0]
    self.assertIn('appSettings.preloadServices && appSettings.performanceMode !== "performance"', apply)
    self.assertIn('preloadRest(activeId ?? undefined);', apply)
    self.assertIn('cancelPreloading();', apply)


if __name__ == "__main__":
  unittest.main()
