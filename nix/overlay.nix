# Adds to a nixpkgs package set:
#
#   emela              the prebuilt binary of the latest pinned release (nix/binary.nix)
#   emela-source       emela built from this checkout's source (nix/source.nix)
#   emelaVersions.<v>  the prebuilt binary of each pinned release, e.g. emelaVersions."0.28.2"
#
# The source build uses `emelaRustPlatform` when the package set defines it (flake.nix pins it to
# rust-toolchain.toml), and nixpkgs' `rustPlatform` otherwise.
final: prev:
let
  data = builtins.fromJSON (builtins.readFile ./versions.json);
  binary = args: final.callPackage ./binary.nix args;
in
{
  emela = binary { };
  emela-source = final.callPackage ./source.nix {
    rustPlatform = final.emelaRustPlatform or final.rustPlatform;
  };
  emelaVersions = final.lib.genAttrs (builtins.attrNames data.releases) (v: binary { version = v; });
}
