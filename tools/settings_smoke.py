#!/usr/bin/env python3
"""Exercise production Settings navigation and download controls in isolated profiles."""
from __future__ import annotations

import argparse
import csv
import io
import json
import os
from pathlib import Path
import signal
import struct
import subprocess
import tempfile
import time

from nix_smoke import application_id, isolated_environment


def control_phrase(rows: list[dict], label: str, *, checkbox=False) -> tuple[int, int] | None:
  """Locate a complete rendered value, never its description or a clipped value."""
  lines: dict[tuple, list[dict]] = {}
  for row in rows:
    key = tuple(row[field] for field in ("page_num", "block_num", "par_num", "line_num"))
    lines.setdefault(key, []).append(row)
  for words in lines.values():
    words.sort(key=lambda row: row["left"])
    # A checked native checkbox can be recognized as a standalone symbol.
    # Keep requiring the entire label; never accept a substring of a description.
    if checkbox and len(words) > 1:
      symbol = words[0]["text"].strip()
      if 1 <= len(symbol) <= 3 and not any(character.isalnum() for character in symbol):
        words = words[1:]
    # Ignore only the native dropdown indicator, not extra description words.
    if words[-1]["text"].strip() in ("v", "V", "⌄"):
      words = words[:-1]
    if " ".join(row["text"].strip() for row in words).casefold() != label.casefold():
      continue
    left, top = min(row["left"] for row in words), min(row["top"] for row in words)
    right = max(row["left"] + row["width"] for row in words)
    bottom = max(row["top"] + row["height"] for row in words)
    return (left + right) // 2, (top + bottom) // 2
  return None


def main() -> int:
  parser = argparse.ArgumentParser(description=__doc__)
  parser.add_argument("--binary", type=Path, required=True)
  parser.add_argument("--dbus-config", type=Path, required=True)
  parser.add_argument("--output", type=Path, default=Path("release/evidence/settings-smoke"))
  parser.add_argument("--theme", choices=("dark", "light", "oled"), action="append")
  parser.add_argument("--service-id", choices=("__proto__", "constructor", "toString"),
                      help="Run real service Settings persistence/reopening controls for a special valid ID")
  args = parser.parse_args()
  if not args.binary.is_file() or not os.environ.get("DISPLAY"):
    parser.error("requires a production executable and an isolated X11 DISPLAY")
  if os.environ.get("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS"):
    parser.error("remove the WebKit sandbox override before testing")
  output = args.output.resolve()
  output.mkdir(parents=True, exist_ok=True)
  reports = []

  def xdo(*arguments):
    return subprocess.check_output(["xdotool", *map(str, arguments)], text=True, timeout=10).strip()

  def wait_for(predicate, description, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
      if predicate():
        return
      time.sleep(0.15)
    raise RuntimeError(f"Timed out waiting for {description}")

  def capture(window, name, *, psm=11):
    png = output / f"{name}.png"
    subprocess.run(["magick", "import", "-window", window, str(png)], check=True, timeout=10)
    rows = []
    scale = 3 if psm == 6 else 2
    enlarged = subprocess.run(["magick", str(png), "-resize", f"{scale * 100}%", "png:-"], capture_output=True, check=True, timeout=10)
    ocr = subprocess.run(["tesseract", "stdin", "stdout", "--psm", str(psm), "tsv"], input=enlarged.stdout, capture_output=True, check=True, timeout=30)
    rows.extend(csv.DictReader(io.StringIO(ocr.stdout.decode("utf-8")), delimiter="\t"))
    rows = [row for row in rows if row["text"].strip()]
    for row in rows:
      for key in ("left", "top", "width", "height"):
        row[key] = round(int(row[key]) / scale)
    text = " ".join(row["text"] for row in rows)
    (output / f"{name}.txt").write_text(text + "\n", encoding="utf-8")
    return text, rows, struct.unpack(">II", png.read_bytes()[16:24])

  def word(rows, label, rightmost=False):
    matches = [row for row in rows if row["text"].strip().lower() == label.lower()]
    if not matches:
      raise RuntimeError(f"Rendered UI control not found: {label}")
    row = max(matches, key=lambda item: item["left"]) if rightmost else min(matches, key=lambda item: item["top"])
    return row["left"] + row["width"] // 2, row["top"] + row["height"] // 2

  def click(point):
    xdo("mousemove", "--sync", *point)
    xdo("click", 1)
    time.sleep(0.3)

  def top(width, height, *, steps=30):
    xdo("mousemove", "--sync", width - 25, height // 2)
    xdo("click", "--repeat", steps, "--delay", 15, 4)
    time.sleep(0.3)

  for theme in args.theme or ("dark", "light", "oled"):
    for width, height in ((1100, 900), (760, 600)):
      name = f"{theme}-{width}"
      title = f"Tauridium UI Regression {name}"
      print(f"Production Settings case: {name}", flush=True)
      with tempfile.TemporaryDirectory(prefix="tauridium-settings-smoke-") as temporary:
        root = Path(temporary)
        env = isolated_environment(root)
        env.update(GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1", WEBKIT_DISABLE_DMABUF_RENDERER="1")
        app_id = application_id(args.binary, root, env)
        data = root / "data" / app_id
        data.mkdir()
        settings = {"theme": theme, "closeToSystemTray": False, "fetchMissingServiceIcons": False,
                    "customTitleTemplatesEnabled": True, "windowTitleTemplate": title,
                    "taskbarTitleTemplate": title, "downloadToasts": False}
        profile = {"version": 1, "services": [], "workspaces": []}
        if args.service_id:
          profile["services"].append({"id": args.service_id, "name": "Identity canary", "recipeId": "custom-website",
                                      "isLocalRecipe": True, "isEnabled": False, "customUrl": "https://example.invalid"})
          settings["preloadServices"] = False
        for filename, value in (("session.json", {"mode": "local", "version": 1}),
                                ("local_profile.json", profile),
                                ("app_settings.json", settings)):
          (data / filename).write_text(json.dumps(value), encoding="utf-8")

        def saved(key, value):
          return json.loads((data / "app_settings.json").read_text(encoding="utf-8")).get(key) == value

        with (output / f"{name}.log").open("w", encoding="utf-8") as log:
          process = subprocess.Popen(["dbus-run-session", f"--config-file={args.dbus_config}", "--", str(args.binary.resolve()), "--startup-diagnostics"], env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
          window = None
          try:
            def visible_window():
              if process.poll() is not None:
                raise RuntimeError(f"Production app exited: {process.returncode}; see {name}.log")
              result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", f"^{title}$"], capture_output=True, text=True, check=False, timeout=5)
              return result.returncode == 0 and bool(result.stdout.strip())

            wait_for(visible_window, "production window")
            window = xdo("search", "--onlyvisible", "--name", f"^{title}$").splitlines()[0]
            xdo("windowmove", window, 0, 0)
            xdo("windowsize", window, width, height)
            xdo("windowfocus", "--sync", window)
            time.sleep(0.5)
            xdo("key", "ctrl+comma")
            time.sleep(0.5)
            text, rows, size = capture(window, f"{name}-general")
            assert size == (width, height), f"Requested window size was not rendered: {size}"
            assert "Startup" in text, text
            if args.service_id:
              def open_identity_settings(*, expected_directory=None):
                # Dense tab text needs line OCR, unlike sparse switch controls.
                text, rows, _ = capture(window, f"{name}-identity-navigation", psm=6)
                click(word(rows, "Services", rightmost=True))
                for step in range(24):
                  text, rows, _ = capture(window, f"{name}-identity-list-{step}")
                  if "Identity canary" in text and "Service settings" in text:
                    click(word(rows, "settings", rightmost=True))
                    break
                  xdo("mousemove", "--sync", width - 25, height // 2)
                  xdo("click", "--repeat", 2, "--delay", 30, 5)
                  time.sleep(0.2)
                else:
                  raise RuntimeError("Synthetic service Settings control is not reachable")
                for step in range(32):
                  text, rows, _ = capture(window, f"{name}-identity-downloads-{step}")
                  control = control_phrase(rows, "Override download settings for this service", checkbox=True)
                  if control is not None and (expected_directory is None or expected_directory in text):
                    return text, rows, control
                  xdo("mousemove", "--sync", width - 25, height // 2)
                  # Keep the override checkbox and its persisted directory visible
                  # together on compact windows; the label can appear before the value.
                  xdo("click", "--repeat", 1 if control is not None else 3, "--delay", 30, 5)
                  time.sleep(0.2)
                raise RuntimeError("Service download settings failed to render for a special ID")

              text, rows, control = open_identity_settings()
              assert "Inherited" in text, "Missing ID inherited a prototype property"
              click(control)
              preference = {"directory": "", "askEachDownload": False}
              wait_for(lambda: saved("serviceDownloadSettings", {args.service_id: preference}), "special-ID own override")
              top(width, height, steps=120)
              text, rows, _ = capture(window, f"{name}-identity-close")
              click(word(rows, "close"))
              text, rows, control = open_identity_settings(expected_directory="System Downloads folder")
              assert "System Downloads folder" in text, "Saved special-ID override did not reopen"
              click(control)
              wait_for(lambda: saved("serviceDownloadSettings", {}), "special-ID override removal")
              top(width, height, steps=120)
              text, rows, _ = capture(window, f"{name}-identity-finish")
              click(word(rows, "close"))
              top(width, height, steps=120)
              text, rows, _ = capture(window, f"{name}-identity-return", psm=6)
              click(word(rows, "General"))
              text, _, _ = capture(window, f"{name}-identity-final")
              assert "Startup" in text, "Service Settings broke global navigation"
              reports.append({"serviceId": args.service_id, "size": [width, height], "ownOverridePersisted": True,
                              "reopened": True, "removed": True, "globalNavigation": True})
              continue
            before_search = json.loads((data / "app_settings.json").read_text(encoding="utf-8"))

            def search_capture(suffix, predicate, description, *, required_word=None):
              rendered = []
              def ready():
                rendered[:] = capture(window, f"{name}-search-{suffix}")
                control_ready = required_word is None or any(
                  row["text"].strip().casefold() == required_word.casefold() for row in rendered[1])
                return predicate(rendered[0]) and control_ready
              wait_for(ready, description)
              return rendered

            def verify_search_value(expected):
              # Use only this test's isolated X11 clipboard. Sparse-text OCR can
              # omit an editable field even when it is visibly rendered correctly.
              def copied_value():
                xdo("key", "--clearmodifiers", "ctrl+a", "ctrl+c")
                result = subprocess.run(["xclip", "-selection", "clipboard", "-out"],
                                        capture_output=True, text=True, check=False, timeout=10)
                return result.returncode == 0 and result.stdout == expected
              wait_for(copied_value, "exact editable Settings search value")
              xdo("key", "--clearmodifiers", "Right")

            def enter_search_query(query):
              xdo("key", "--clearmodifiers", "ctrl+f")
              xdo("type", "--clearmodifiers", "--delay", "1", query)
              verify_search_value(query)

            def search_setting(query, caption, suffix):
              enter_search_query(query)
              search_capture(f"{suffix}-results", lambda text: "matching setting" in text.lower(), "rendered Settings search results")
              xdo("key", "--clearmodifiers", "Return")
              opened_text, opened_rows, _ = search_capture(f"{suffix}-opened", lambda text: caption in text, f"search destination: {caption}")
              return opened_text, opened_rows

            # This private X11 selection contains only a synthetic canary; never
            # inspect the user's desktop clipboard.
            clipboard_canary = "synthetic support clipboard canary"
            enter_search_query("support information")
            search_capture("support-results", lambda text: "matching setting" in text.lower(), "rendered support search results")
            subprocess.run(["xclip", "-selection", "clipboard"], input=clipboard_canary, text=True, check=True, timeout=10)
            xdo("key", "--clearmodifiers", "Return")
            search_capture("support-opened", lambda text: "Copy support information" in text, "support search destination")
            read_clipboard = lambda: subprocess.check_output(
              ["xclip", "-selection", "clipboard", "-out"], text=True, timeout=10)
            assert read_clipboard() == clipboard_canary, "Support navigation must not copy automatically"
            for step in range(12):
              text, rows, _ = capture(window, f"{name}-support-copy-{step}")
              copy_control = control_phrase(rows, "Copy support information")
              if copy_control is not None:
                break
              xdo("mousemove", "--sync", width - 25, height // 2)
              xdo("click", "--repeat", 2, "--delay", 30, 5)
              time.sleep(0.2)
            else:
              raise RuntimeError("Copy support information is not reachable")
            # Search focuses the section heading; Tab reaches the copy button.
            # Exercise its real keyboard activation as well as native readback.
            xdo("key", "--clearmodifiers", "Tab", "Return")
            search_capture("support-copied", lambda value: "Support information copied" in value, "native support clipboard acknowledgement")
            copied_report = read_clipboard()
            assert copied_report.startswith('```text\nTauridium support information\n'), "Native support report was not copied"
            assert "Build mode: production" in copied_report, "Support report must identify the actual build"
            assert "WebView engine: WebKitGTK" in copied_report
            for private_value in (clipboard_canary, str(data), title, "https://example.invalid"):
              assert private_value not in copied_report, "Support report included unrelated private data"
            # Native keyboard navigation opens the disclosure and focuses the
            # read-only preview without depending on OCR of a small disclosure.
            xdo("key", "--clearmodifiers", "Tab", "space", "Tab")
            capture(window, f"{name}-support-preview-open")
            # The next focusable control is the read-only preview. Prove manual
            # copying works by replacing the selection before the keyboard action.
            subprocess.run(["xclip", "-selection", "clipboard"], input=clipboard_canary, text=True, check=True, timeout=10)
            xdo("key", "--clearmodifiers", "ctrl+a", "ctrl+c")
            wait_for(lambda: read_clipboard() == copied_report, "selectable support preview fallback")

            search_setting("show service names", "Show service names", "services")
            search_setting("parent folders", "Show download completion toasts", "prerequisite")
            assert saved("downloadToasts", False), "Search must not enable a prerequisite setting"
            search_setting("restore backup", "Manual backup", "action")
            search_setting("theme", "Theme", "appearance")
            search_setting("Advanced", "Performance mode", "tab-start")
            assert json.loads((data / "app_settings.json").read_text(encoding="utf-8")) == before_search, "Search or navigation changed persisted settings"
            enter_search_query("zzznosuchsettingzzz")
            search_capture("no-results", lambda text: "No settings match" in text, "no-results feedback")
            xdo("key", "--clearmodifiers", "Escape")
            xdo("key", "--clearmodifiers", "Escape")
            # Type without refocusing/selecting: any uncleared query would prefix
            # this probe, so exact native clipboard readback proves the field cleared.
            xdo("type", "--clearmodifiers", "--delay", "1", "clearprobe")
            verify_search_value("clearprobe")
            xdo("key", "--clearmodifiers", "Escape")
            xdo("key", "--clearmodifiers", "Escape")
            text, rows, _ = search_capture("cleared", lambda text: "No settings match" not in text, "cleared search and rendered General tab", required_word="General")
            assert json.loads((data / "app_settings.json").read_text(encoding="utf-8")) == before_search, "Search queries or clearing changed persisted settings"
            click(word(rows, "General"))
            text, rows, _ = capture(window, f"{name}-search-return-general")
            assert "Startup" in text, "Search trapped normal tab navigation"
            click(word(rows, "Advanced"))
            text, rows, _ = capture(window, f"{name}-advanced")
            assert "Performance mode" in text, f"Advanced layout obscures its first section: {text}"
            assert "Fine-tuning" in text, "Performance fine-tuning is not reachable"
            assert "Use styled service context menu" not in text, "Performance fine-tuning must begin collapsed"
            style_label = "Use styled service context menu"
            warm_label = "Pre-warm the service context menu"
            search_setting(style_label, style_label, "service-menu-style")
            xdo("key", "--clearmodifiers", "space")
            wait_for(lambda: saved("prettyServiceContextMenu", False), "native context menu preference")
            search_setting(warm_label, warm_label, "service-menu-warm-unavailable")
            xdo("key", "--clearmodifiers", "space")
            assert saved("prewarmServiceContextMenu", True), "Native mode must preserve the pre-warming preference"
            search_setting(style_label, style_label, "service-menu-restore-style")
            xdo("key", "--clearmodifiers", "space")
            wait_for(lambda: saved("prettyServiceContextMenu", True), "restored styled context menu")
            search_setting(warm_label, warm_label, "service-menu-warm")
            xdo("key", "--clearmodifiers", "space")
            wait_for(lambda: saved("prewarmServiceContextMenu", False), "pre-warming opt-out")
            top(width, height)
            _, rows, _ = capture(window, f"{name}-advanced-return-tabs")
            general = word(rows, "General")
            click(general)
            text, rows, _ = capture(window, f"{name}-return-general")
            assert "Startup" in text, f"Advanced intercepted General navigation: {text}"
            click(word(rows, "Advanced"))
            for step in range(16):
              text, rows, _ = capture(window, f"{name}-downloads-{step}")
              if "Show download completion toasts" in text:
                break
              xdo("mousemove", "--sync", width - 25, height // 2)
              xdo("click", "--repeat", 2, "--delay", 30, 5)
              time.sleep(0.2)
            else:
              raise RuntimeError("Download notification toggle is not reachable by scrolling")
            assert saved("downloadToasts", False), "Notifications must default to off"
            click(word(rows, "completion"))
            wait_for(lambda: saved("downloadToasts", True), "enabled notification toggle")
            for step in range(8):
              text, rows, _ = capture(window, f"{name}-enabled-options-{step}")
              location = control_phrase(rows, "Filename only")
              if location is not None:
                break
              xdo("mousemove", "--sync", width - 25, height // 2)
              xdo("click", "--repeat", 2, "--delay", 30, 5)
              time.sleep(0.2)
            else:
              raise RuntimeError("Saved-location selector is not reachable by scrolling")
            click(location)
            xdo("key", "End", "Return", "Tab")
            wait_for(lambda: saved("downloadToastLocation", "partial"), "partial-path selector")
            xdo("key", "Escape")
            click((40, height // 2))
            for step in range(8):
              text, rows, _ = capture(window, f"{name}-partial-options-{step}")
              if "Parent folders to show" in text:
                break
              xdo("mousemove", "--sync", width - 25, height // 2)
              xdo("click", "--repeat", 2, "--delay", 30, 5)
              time.sleep(0.2)
            else:
              raise RuntimeError("Parent-folder input is not reachable by scrolling")
            # The implicit label focuses the number input even when its small
            # value/spin buttons cannot be recognized reliably by OCR.
            click(word(rows, "Parent"))
            xdo("key", "ctrl+a")
            time.sleep(0.15)
            xdo("type", "--clearmodifiers", "3")
            time.sleep(0.15)
            xdo("key", "Tab")
            wait_for(lambda: saved("downloadToastParentLevels", 3), "parent-folder input")
            for step in range(8):
              text, rows, _ = capture(window, f"{name}-parent-options-{step}")
              duration = control_phrase(rows, "8 seconds")
              if duration is not None:
                break
              xdo("mousemove", "--sync", width - 25, height // 2)
              xdo("click", "--repeat", 2, "--delay", 30, 5)
              time.sleep(0.2)
            else:
              raise RuntimeError("Display-time selector is not reachable by scrolling")
            click(duration)
            xdo("key", "End", "Return", "Tab")
            wait_for(lambda: saved("downloadToastDuration", 0), "display-time selector")
            # Blur the native select before locating another control. WebKit can
            # scroll a focused select into view when the pointer moves away.
            xdo("key", "Escape")
            click((40, height // 2))
            for step in range(8):
              text, rows, _ = capture(window, f"{name}-enabled-controls-{step}")
              if "Show download completion toasts" in text:
                break
              xdo("mousemove", "--sync", width - 25, height // 2)
              xdo("click", "--repeat", 2, "--delay", 30, 4)
              time.sleep(0.2)
            else:
              raise RuntimeError("Enabled download notification toggle is not reachable")
            click(word(rows, "completion"))
            wait_for(lambda: saved("downloadToasts", False), "disabled notification toggle")
            top(width, height)
            text, rows, size = capture(window, f"{name}-navigation-after-toggle")
            click(word(rows, "General"))
            text, rows, _ = capture(window, f"{name}-final-general")
            assert "Startup" in text, text
            click((size[0] - (57 if size[0] > 760 else 47), word(rows, "Settings")[1]))
            text, _, _ = capture(window, f"{name}-closed")
            assert "application-wide" not in text and "Startup" not in text, "Close Settings remained blocked"
            xdo("key", "ctrl+comma")
            time.sleep(0.3)
            text, rows, _ = capture(window, f"{name}-reopened")
            assert "Startup" in text, "Settings could not reopen after Advanced"
            click(word(rows, "Advanced"))
            text, _, _ = capture(window, f"{name}-advanced-again")
            assert "Performance mode" in text, text
            reports.append({"theme": theme, "size": [width, height], "navigation": True,
                            "closeAndReopen": True, "downloadControlsPersisted": True,
                            "settingsSearch": True, "searchPreservesPreferences": True, "supportClipboardRoundTrip": True, "supportPreviewFallback": True})
          except Exception:
            (output / f"{name}-failure-settings.json").write_text((data / "app_settings.json").read_text(encoding="utf-8"), encoding="utf-8")
            if window is not None and process.poll() is None:
              try:
                capture(window, f"{name}-failure")
              except (subprocess.SubprocessError, OSError) as diagnostic:
                print(f"Could not capture failure screenshot: {diagnostic}", flush=True)
            raise
          finally:
            try:
              os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
              pass
            try:
              process.wait(timeout=10)
            except subprocess.TimeoutExpired:
              os.killpg(process.pid, signal.SIGKILL)
              process.wait(timeout=10)
  (output / "result.json").write_text(json.dumps({"passed": True, "cases": reports}, indent=2) + "\n", encoding="utf-8")
  print(f"Production Settings smoke passed: {len(reports)} cases; {output}")
  return 0


if __name__ == "__main__":
  raise SystemExit(main())
