# Dependency security reassessment, 3 December 2026

The application and patched Tauri builder were reviewed against the current
official RustSec database, commit `9afcb8773b181437b23d6cb3bed67e416adb0e66`.
The gate scans both complete lockfiles. It fails on new findings, yanks,
expired assessments or changes to the lock fingerprints.

- Application lock SHA-256 `57884822f1a8242744299994f4dcd5f9177b8e55cba27e14be708a3da4d6a66a`.
- Builder lock SHA-256 `c2ae3dbdd40e626059e96e852c30772e6c316f5472d18c8e552402c0b1e09653`.
- The Tauri CLI 2.13.0 and bundler 2.11.0 use the supported
  tauri-macos-sign 2.5.0 parent and RSA 0.10.0. The RSA 0.9 exception has
  been removed. The new builder also drops rustybuzz and ttf-parser.
  Both builder sources are checksum-verified. Their prepared build retains
  the reviewed ZIP pin, unsigned RPM path and signing-credential rejection.
- Both locks now use non-yanked pin-project-lite 0.2.19.
- Chrono remains an informational maintenance finding in both locks.
  Application serde_with and the builder certificate dependencies retain it.
  The Linux vault and notifications still constrain the separate zbus 5
  family while Tauridium's portal uses zbus 6.6.0. The corresponding
  standalone-crate advisories assert maintenance status. These exact
  assessments are due for review on 3 January 2027. The existing GTK
  proc-macro-error and builder paste assessments retain their January
  deadlines.
- The npm registry still publishes deepmerge 4.3.1 and picomatch 4.0.7 as
  latest. GitHub lists both originally assessed advisories as withdrawn.
  Current npm advisory responses are empty for those versions. Tauridium
  retains the exact provenance-checked backports and real runtime resolution
  checks, with reassessment due 3 January 2027.
- The 7.3.3 Svelte Vite plugin failed the real Svelte configuration merge
  safety check. Use 7.3.2, which passes that check with Svelte 5.60.0 and
  Vite 8.4.1. Svelte Check 4.7.9's supported TypeScript range ends at 6.x.
  Keep Tauri 2.12 and its matching JS packages until the patched runtime,
  Wry and native dialogs can migrate together.

The updater 2.14.1 sources match the prior vendored runtime source byte
for byte and now select ZIP 9 upstream. The application and builder both pin ZIP 9.9.0. This refresh includes the
upstream fix for [the strict validation and streaming extraction mismatch](https://github.com/zip-rs/zip2/security/advisories/GHSA-h5xf-qc2v-94w6).
Tauridium retains the updater signature check and existing extraction limits.
