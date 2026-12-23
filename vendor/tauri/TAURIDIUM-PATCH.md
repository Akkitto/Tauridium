# Tauridium patch to Tauri 2.12.4

This directory is the upstream `tauri` crate version 2.12.4 with local patches for Tauridium.

## Temporary patch for hosted Proton compatibility

Tauri's document-start runtime marker is normally defined as a non-configurable
`window.isTauri === true` property. Tauridium changes only the property's
`configurable` descriptor to `true`; its value remains `true` everywhere by default.

Tauridium's Proton compatibility module can therefore delete the marker only in the
selected hosted Proton service WebViews before page JavaScript runs. No Tauri IPC
capability, ACL, command, plugin, or `__TAURI_INTERNALS__` behavior is changed.

This exists solely to work around the upstream Proton web-client environment-detection
regression that treats any page exposing the generic Tauri marker as a Proton native
desktop application.

## Removal

When Proton no longer classifies ordinary hosted Proton web clients from the generic
Tauri marker alone:

1. remove `src-tauri/src/proton_compat.rs`;
2. remove its conditional initialization-script injection from `src-tauri/src/main.rs`;
3. remove this `vendor/tauri` directory and the `tauri` entry from `[patch.crates-io]`;
4. restore the ordinary crates.io Tauri dependency and regenerate `Cargo.lock`;
5. remove the corresponding 0.7.5 regression invariants.

Do not expand this patch into a general hosted-site compatibility layer.
Keep the vendored crate while any other patch described here is still needed.

## Windows native menu accelerators

When a child WebView receives keyboard input and its root window owns a visible
classic menu, the message hook sends translated menu commands to that root.
The native menu's window procedure owns command dispatch. The existing dispatch
path still handles windows without a native menu. The production Windows smoke
test exercises the Settings shortcut in unified and classic modes.
