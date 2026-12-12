{
  description = "Emela: the prebuilt release binary, a source build, and a development shell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      inherit (nixpkgs) lib;

      # Release binaries exist for aarch64-darwin and x86_64-linux; aarch64-linux gets the source
      # build as its default package. nixpkgs no longer supports x86_64-darwin.
      binarySystems = [ "aarch64-darwin" "x86_64-linux" ];
      systems = binarySystems ++ [ "aarch64-linux" ];

      toolchainOverlay = final: prev: {
        emelaRustToolchain = final.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        emelaRustPlatform = final.makeRustPlatform {
          cargo = final.emelaRustToolchain;
          rustc = final.emelaRustToolchain;
        };
      };

      pkgsFor = system: import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default toolchainOverlay self.overlays.default ];
      };

      forAllSystems = f: lib.genAttrs systems (system: f system (pkgsFor system));
    in
    {
      # `pkgs.emela` (release binary), `pkgs.emela-source` and `pkgs.emelaVersions.<v>`.
      overlays.default = import ./nix/overlay.nix;

      packages = forAllSystems (system: pkgs:
        let hasBinary = builtins.elem system binarySystems;
        in {
          emela-source = pkgs.emela-source;
          default = if hasBinary then pkgs.emela else pkgs.emela-source;
        } // lib.optionalAttrs hasBinary {
          emela = pkgs.emela;
        });

      # The Rust toolchain of rust-toolchain.toml, for working on the compiler.
      devShells = forAllSystems (system: pkgs: {
        default = pkgs.mkShell {
          packages = [ pkgs.emelaRustToolchain pkgs.rust-analyzer ];
        };
      });
    };
}
