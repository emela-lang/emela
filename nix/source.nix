# `emela` built from the source of this checkout (for the flake, the commit it was fetched at).
# `rustPlatform` is normally the toolchain of rust-toolchain.toml (see flake.nix).
{ lib
, rustPlatform
}:

let
  root = ../.;
  cargoToml = builtins.fromTOML (builtins.readFile (root + "/Cargo.toml"));
in
rustPlatform.buildRustPackage {
  pname = "emela";
  version = cargoToml.workspace.package.version;

  # Only what Cargo reads, so a change to the documentation or the specification does not rebuild.
  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/crates")
    ];
  };

  # The dependencies come from the checked-in lockfile, so there is no cargoHash to keep up.
  cargoLock.lockFile = root + "/Cargo.lock";

  cargoBuildFlags = [ "-p" "emela-cli" "--bin" "emela" ];

  # The test suite is slow and CI runs it on every change.
  doCheck = false;

  meta = {
    description = "Emela compiler and CLI (built from source)";
    homepage = "https://github.com/emela-lang/emela";
    license = lib.licenses.asl20;
    mainProgram = "emela";
    sourceProvenance = [ lib.sourceTypes.fromSource ];
    platforms = lib.platforms.unix;
  };
}
