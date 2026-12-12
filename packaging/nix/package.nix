{
  lib,
  stdenv,
  rustPlatform,
  cargo-tauri,
  fetchNpmDeps,
  npmHooks,
  nodejs_24,
  pkg-config,
  wrapGAppsHook3,
  gtk3,
  webkitgtk_4_1,
  openssl,
  glib-networking,
  libayatana-appindicator,
  xdotool,
  xdg-utils,
  glib,
  gst_all_1,
  appstream,
  desktop-file-utils,
  python3,
  dbus,
}:

let
  config = lib.importJSON ../../src-tauri/tauri.conf.json;
  program = if lib.hasInfix "-" config.version then "tauridium-preview" else "tauridium";
  desktopId = config.identifier;
in
rustPlatform.buildRustPackage (finalAttrs: {
  pname = program;
  inherit (config) version;

  # Explicit inclusion excludes worktree output, credentials, .git and caches.
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../package.json
      ../../package-lock.json
      ../../.npmrc
      ../../index.html
      ../../vite.config.ts
      ../../svelte.config.js
      ../../tsconfig.json
      ../../tools/check_deepmerge.mjs
      ../../tools/check_picomatch.mjs
      # The package's Rust tests verify the audited upstream recipe bytes.
      ../../tools/fixtures/badges/github.js
      ../../tools/fixtures/badges/discord.js
      ../../src
      ../../vendor
      ../../data
      ../../LICENSE
      ../../src-tauri/Cargo.toml
      ../../src-tauri/Cargo.lock
      ../../src-tauri/build.rs
      ../../src-tauri/tauri.conf.json
      ../../src-tauri/src
      ../../src-tauri/assets
      ../../src-tauri/icons
      ../../src-tauri/capabilities
      ../../src-tauri/permissions
      ../../src-tauri/bundled-recipes
    ];
  };

  cargoRoot = "src-tauri";
  buildAndTestSubdir = finalAttrs.cargoRoot;
  cargoDepsName = "tauridium";
  cargoHash = "sha256-jJ9wq+myrBmOJdlPIG5Zf9CzmxI7C7K6PmjISs9qvoU=";
  npmDeps = fetchNpmDeps {
    inherit (finalAttrs) src;
    hash = "sha256-Esc74pIhsrX1ejpSNEx9LOdKegKMeUFTztmjpv0Z3ps=";
  };
  npmRoot = ".";
  env.npm_config_ignore_scripts = "true";
  nativeBuildInputs = [
    cargo-tauri.hook
    nodejs_24
    npmHooks.npmConfigHook
    pkg-config
    wrapGAppsHook3
  ];
  buildInputs = [
    gtk3
    webkitgtk_4_1
    openssl
    glib-networking
    libayatana-appindicator
    xdotool
    gst_all_1.gst-plugins-base
    gst_all_1.gst-plugins-good
    gst_all_1.gst-plugins-bad
    gst_all_1.gst-libav
  ];
  buildNoDefaultFeatures = true;
  buildFeatures = [ "nix" ];
  checkFeatures = [
    "nix"
    "tauri/custom-protocol"
  ];
  tauriBuildFlags = [
    "--no-bundle"
    "--ci"
  ];
  dontTauriInstall = true;
  installPhase = ''
    runHook preInstall
    install -Dm755 target/${stdenv.hostPlatform.rust.cargoShortTarget}/release/tauridium "$out/bin/${program}"
    desktop="$out/share/applications/${desktopId}.desktop"
    metainfo="$out/share/metainfo/${desktopId}.metainfo.xml"
    mkdir -p "$(dirname "$desktop")" "$(dirname "$metainfo")"
    substitute data/dev.brani.tauridium.desktop "$desktop" \
      --replace-fail 'Name=Tauridium' 'Name=${config.productName}' \
      --replace-fail 'Exec=tauridium' 'Exec=${program}' \
      --replace-fail 'Icon=dev.brani.tauridium' 'Icon=${desktopId}'
    substitute data/dev.brani.tauridium.metainfo.xml "$metainfo" \
      --replace-fail '<name>Tauridium</name>' '<name>${config.productName}</name>' \
      --replace-fail 'dev.brani.tauridium' '${desktopId}'
    install -Dm644 src-tauri/icons/icon.png "$out/share/icons/hicolor/512x512/apps/${desktopId}.png"
    install -Dm644 data/dev.brani.tauridium.svg "$out/share/icons/hicolor/scalable/apps/${desktopId}.svg"
    install -Dm644 LICENSE "$out/share/licenses/${program}/LICENSE"
    runHook postInstall
  '';
  preFixup = ''
    gappsWrapperArgs+=(
      --prefix LD_LIBRARY_PATH : "${lib.makeLibraryPath [ libayatana-appindicator ]}"
      --prefix PATH : "${
        lib.makeBinPath [
          xdg-utils
          glib
        ]
      }"
    )
  '';
  nativeCheckInputs = [ dbus ];
  doInstallCheck = true;
  nativeInstallCheckInputs = [
    appstream
    desktop-file-utils
    python3
  ];
  installCheckPhase = ''
    runHook preInstallCheck
    desktop-file-validate "$out/share/applications/${desktopId}.desktop"
    appstreamcli validate --no-net "$out/share/metainfo/${desktopId}.metainfo.xml"
    test -x "$out/bin/${program}"
    test -s "$out/share/icons/hicolor/512x512/apps/${desktopId}.png"
    "$out/bin/${program}" --build-info-file "$TMPDIR/tauridium-build-info.json"
    python3 - "$TMPDIR/tauridium-build-info.json" <<'PY'
    import json, sys
    with open(sys.argv[1], encoding="utf-8") as handle:
        info = json.load(handle)
    assert info["buildMode"] == "production" and info["identifier"] == "${desktopId}", info
    policy = info["distribution"]
    assert policy["mode"] == "nix" and policy["updaterManagedExternally"] is True, info
    for flag in ("portalFileAccess", "portalNotifications", "portalAutostart", "downloadsRequireDestination", "automaticBackupsUsePrivateStorage"):
        assert policy[flag] is False, (flag, info)
    PY
    runHook postInstallCheck
  '';
  meta = {
    description = "Native WebView desktop hub for web services and workspaces";
    homepage = "https://github.com/Akkitto/Tauridium";
    license = lib.licenses.mit;
    mainProgram = program;
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
})
