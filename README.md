<p align="center">
  <img src="src-tauri/icons/icon.png" width="128" alt="Tauridium icon" />
</p>

<h1 align="center">Tauridium</h1>

<p align="center">
  <a href="https://github.com/Akkitto/Tauridium/releases/latest"><img src="https://img.shields.io/github/v/release/Akkitto/Tauridium?sort=semver&style=plastic" alt="Release" /></a>
  <a href="https://github.com/Akkitto/Tauridium"><img src="https://img.shields.io/badge/project-source-2a2f33?style=plastic" alt="Source" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/language-Rust-orange.svg?style=plastic" alt="Language: Rust" /></a>
  <a href="https://github.com/Akkitto/Tauridium/commits/master"><img src="https://img.shields.io/github/last-commit/Akkitto/Tauridium/master?style=plastic" alt="Last commit" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-informational?style=plastic" alt="License: MIT" /></a>
</p>

Forget Franz, Ferdi, Ferdium and the rest. This is THE absolute best web app hub of all. I swear. Performant, beautiful and it just works™.

Speedy Gonzales level desktop client for [Ferdium](https://ferdium.org) style web app service-workspace management & usage, built with **Tauri v2** (Rust + native WebView) instead of Electron. Use a Ferdium server for synchronised data, or run accountless with services and workspaces stored locally.

## Why

I got sick and tired of the official [Ferdium](https://ferdium.org) client having long-standing bugs in the most basic features, like re-ordering services, workspace ordering & switching and numerous other functionalities. It feels like vibe-coded slop, before LLM based coding was even possible.

If that wasn't bad enough, Electron made everything so extremely fat, that I had to disable a lot of web apps in the client, because Ferdium was slowing them down so much, to the point of unability of use. Then, I asked myself, what even the point of the desktop client is, if I cannot even use some of the most important web apps in it.

Within a fairly short amount of time, I pimped up Tauridium to be simply overall better, more reliable and bug-free for the most important features, I use sometimes, frequently and every day. All possible due to spec-driven AI Engineering, rather than blindfolded vibe-coding.

To my knowledge, this is, as of now, the only fully open source, fully free of cost web app hub desktop application, which does *NOT* rely on Electron or be otherwise super buggy and badly designed.

## Features

* Accountless local mode or optional Ferdium server synchronisation
* Isolated, persistent native WebView sessions per service
* Workspaces with configurable service organisation, ordering and icons
* Bundled recipes, custom recipes and arbitrary HTTP(S) websites
* Per-service behaviour including page zoom, notifications, badges, hibernation, appearance, proxy, user agent and link handling
* On Windows, **Service settings → Background lifecycle** explains why a loaded service stays awake, shows the last observed background decision for the current page and links to the relevant controls.
* Configurable themes, sidebar, keybindings and service interaction
* [Settings search](docs/SETTINGS-SEARCH.md) with keyboard navigation and direct links to controls
* Shared sandboxes for deliberately sharing login/session state between compatible services
* Native notifications, tray operation, persistent window state and launch-at-login
* Browser-style downloads with global, workspace and service configuration
* Optional download completion toasts with configurable, privacy-conscious location details ([settings and checks](docs/download-notifications.md))
* Native file drag-and-drop into service attachment and upload areas ([checks and platform guidance](docs/file-drops.md))
* Portable workspace exports, transactional backups and a local structured audit log

## Installation

### Windows

Tauridium is prepared for official distribution through the [Scoop Extras](https://github.com/ScoopInstaller/Extras) bucket. As of now, you get Tauridium by using the author's bucket, as follows.

```powershell
scoop bucket add master https://github.com/Akkitto/scoop-bucket-master
scoop install tauridium
```

Alternatively, download the native installer or x64/ARM64 portable ZIP from [GitHub Releases](https://github.com/Akkitto/Tauridium/releases/latest). Windows builds require the Microsoft Edge WebView2 Runtime, which is normally provided by supported Windows 10 releases and Windows 11.

A self-contained [local Chocolatey package](packaging/chocolatey/README.md) can also be built from reviewed release installers and installed from a local folder; it is not submitted to the community feed.

See [Installation](docs/installation.md) for package details, persistence behavior and release integrity, and [Scoop packaging](packaging/scoop/README.md) for the upstream submission fixture and validation flow.

Windows initialization prefers Scoop, then WinGet for Minisign. If neither is
available, it installs the checksum-verified native x64 or ARM64 verifier in an
ignored workspace cache. Later commands rediscover and revalidate that cache;
no persistent PATH change or signing key is required. `-NoSystemChanges` permits
using a verified existing cache and refuses downloading a missing tool.

### Linux

For NixOS or Nix profiles, use the source-built flake package rather than an
AppImage or native ZIP. See [Nix/NixOS installation and development](docs/NIX.md)
for locked releases, direct-package and overlay consumption, NixOS `specialArgs`,
Home Manager `extraSpecialArgs`, updates and safe autostart.

Download the appropriate native package from [GitHub Releases](https://github.com/Akkitto/Tauridium/releases/latest):

* DEB for Debian-based distributions
* RPM for RPM-based distributions
* AppImage for portable installation

### Other

All officially provided platform packages and portable builds are available from [GitHub Releases](https://github.com/Akkitto/Tauridium/releases/latest).

macOS is currently not maintained.

## Development

[`just`](https://github.com/casey/just) is the development entry point.

On Nix/NixOS, `just nix-dev` provides the pinned Rust/Node/GTK toolchain;
`just nix-build`, `just nix-check`, `just nix-smoke` and `just nix-nixos-test`
validate packaging. See [the Nix guide](docs/NIX.md). Native Windows commands
remain independent of Nix and WSL.

### Windows

Install `just` with Scoop:

```powershell
scoop install just
```

Then bootstrap and run Tauridium:

```powershell
just init-self-test
just init
just run
```

### Linux

With `just` installed:

```sh
just init
just run
```

### Quality gates

```text
just fmt-check
just lint
just check
just test
just build
```

## Technology

* **Tauri v2 / Rust** - native application shell, WebViews and operating-system integration
* **Svelte 5 / TypeScript** - user interface
* **Vite 8 / Vitest 5** - frontend development/build pipeline and unit tests
* **reqwest + rustls** - server communication outside the WebView
* **wry** - vendored and patched for recipe IPC compatibility

Temporary service-specific compatibility workarounds are documented in [Compatibility](docs/compatibility.md).

## Releases

See [`CHANGELOG.md`](CHANGELOG.md) for release history and [GitHub Releases](https://github.com/Akkitto/Tauridium/releases) for packaged releases.

Run `just release` from a clean worktree to execute every quality gate and the native
production build. On a development or post-release commit it finishes successfully without
creating release ZIPs. At the exact version tag it also creates the source, runtime, and
documentation ZIPs. The lower-level `just package` command remains tag-only so immutable
artifacts cannot accidentally be produced from an untagged commit.

When a full-Git checkpoint is moved from Linux to Windows, `just init` normalizes the
checkout's local Git file-mode setting so Windows does not report unchanged executable
scripts as modified.

Version tags trigger the release workflow after the repository quality gates pass.
Protected signing/publication additionally requires the owner activation described in
[Secure releases](docs/SECURE-RELEASES.md). See [Security policy](SECURITY.md),
[build controls](docs/BUILD-SECURITY.md), [artifact inspection](docs/ARTIFACT-SECURITY.md)
and [Windows browser privacy](docs/BROWSER-PRIVACY.md) for their boundaries and limitations.

## Licence

Copyright © 2026  [Daniel Braniewski](https://brani.dev/)

Tauridium is free software released under the [MIT License](LICENSE). You may use, copy,
modify, merge, publish, distribute, sublicense, and/or sell copies subject to the complete
license terms. The software is provided **AS IS**, without warranty of any kind.
