{
  description = "Tauridium: source-built Linux desktop package and development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
      # Pin production builders as well as the development shell. The channel's
      # default compiler can contain regressions absent from our tested toolchain.
      rustPlatformFor =
        pkgs:
        let
          toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        in
        pkgs.makeRustPlatform {
          cargo = toolchain;
          rustc = toolchain;
        };
    in
    {
      # Keep the tested compiler/dependency lock even on an older NixOS channel.
      overlays.default = final: prev: {
        tauridium = self.packages.${final.stdenv.hostPlatform.system}.tauridium;
      };
      packages = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
          rustPlatform = rustPlatformFor pkgs;
        in
        {
          tauridium = pkgs.callPackage ./packaging/nix/package.nix {
            inherit rustPlatform;
            cargo-tauri = pkgs.callPackage ./packaging/nix/tauri-cli.nix { inherit rustPlatform; };
          };
          default = self.packages.${system}.tauridium;
          smoke = import ./packaging/nix/smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          download-toast-smoke = import ./packaging/nix/download-toast-smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          service-menu-smoke = import ./packaging/nix/service-menu-smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          service-menu-wayland-smoke = import ./packaging/nix/service-menu-wayland-smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          unread-badges-smoke = import ./packaging/nix/unread-badges-smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          settings-smoke = import ./packaging/nix/settings-smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          security-boundary-smoke = import ./packaging/nix/security-boundary-smoke.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
          };
          nixos-test = import ./packaging/nix/nixos-test.nix {
            inherit pkgs;
            package = self.packages.${system}.tauridium;
            smoke = self.packages.${system}.smoke;
          };
        }
      );
      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = (pkgsFor system).lib.getExe self.packages.${system}.tauridium;
          meta.description = "Tauridium desktop service hub";
        };
        smoke = {
          type = "app";
          program = "${self.packages.${system}.smoke}/bin/tauridium-nix-smoke";
          meta.description = "Isolated production Nix/WebKit graphical smoke test";
        };
        download-toast-smoke = {
          type = "app";
          program = "${self.packages.${system}.download-toast-smoke}/bin/tauridium-download-toast-smoke";
          meta.description = "Isolated production download and notification UI tests";
        };
        service-menu-smoke = {
          type = "app";
          program = "${self.packages.${system}.service-menu-smoke}/bin/tauridium-service-menu-smoke";
          meta.description = "Isolated production styled service-menu layering and interaction tests";
        };
        service-menu-wayland-smoke = {
          type = "app";
          program = "${
            self.packages.${system}.service-menu-wayland-smoke
          }/bin/tauridium-service-menu-wayland-smoke";
          meta.description = "Isolated native Wayland production menu rendering and input regressions";
        };
        unread-badges-smoke = {
          type = "app";
          program = "${self.packages.${system}.unread-badges-smoke}/bin/tauridium-unread-badges-smoke";
          meta.description = "Isolated production service unread badge regressions";
        };
        settings-smoke = {
          type = "app";
          program = "${self.packages.${system}.settings-smoke}/bin/tauridium-settings-smoke";
          meta.description = "Isolated production Settings navigation and control tests";
        };
        security-boundary-smoke = {
          type = "app";
          program = "${
            self.packages.${system}.security-boundary-smoke
          }/bin/tauridium-security-boundary-smoke";
          meta.description = "Isolated production native-authority and navigation negative tests";
        };
      });
      formatter = forAllSystems (system: (pkgsFor system).nixfmt);
      checks = forAllSystems (system: {
        package = self.packages.${system}.tauridium;
      });
      devShells = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
          toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          pinnedTauriCli = pkgs.callPackage ./packaging/nix/tauri-cli.nix {
            rustPlatform = rustPlatformFor pkgs;
          };
          pinnedCargoAudit =
            assert
              pkgs.cargo-audit.version == (builtins.fromJSON (builtins.readFile ./data/build-toolchain.json))
              .cargoAudit;
            pkgs.cargo-audit;
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              toolchain
              pinnedTauriCli
              pinnedCargoAudit
              minisign
              nodejs_24
              python3
              dbus
              just
              pkg-config
              gst_all_1.gstreamer
              git
              appstream
              desktop-file-utils
              flatpak
              flatpak-builder
              nixfmt
            ];
            buildInputs = with pkgs; [
              gtk3
              webkitgtk_4_1
              openssl
              glib-networking
              librsvg
              libayatana-appindicator
              xdotool
              gst_all_1.gst-plugins-base
              gst_all_1.gst-plugins-good
              gst_all_1.gst-plugins-bad
              gst_all_1.gst-libav
            ];
            TAURIDIUM_NIX_DEV_SHELL = "1";
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [ pkgs.libayatana-appindicator ];
          };
        }
      );
    };
}
