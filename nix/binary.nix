# The prebuilt `emela` of a GitHub release. It downloads the tarball that the release workflow
# built and needs no Rust toolchain.
#
# The hashes of the tarballs are in ./versions.json, which nix/pin.sh fills in when a release is
# published. `version = null` selects `latest` there; another pinned version is
# `pkgs.emela.override { version = "0.28.2"; }` or `pkgs.emelaVersions."0.28.2"`.
{ lib
, stdenv
, fetchurl
, autoPatchelfHook
, version ? null
}:

let
  data = builtins.fromJSON (builtins.readFile ./versions.json);

  resolvedVersion = if version == null then data.latest else version;

  release = data.releases.${resolvedVersion} or (throw ''
    emela: no pinned hashes for version '${resolvedVersion}'.
    Known versions: ${lib.concatStringsSep ", " (builtins.attrNames data.releases)}.
    Pin it with `nix/pin.sh v${resolvedVersion}`, or build from source with `.#emela-source`.'');

  # The Nix system and the target triple in the asset's name. Keep in step with nix/pin.sh.
  targets = {
    aarch64-darwin = "aarch64-apple-darwin";
    x86_64-linux = "x86_64-unknown-linux-gnu";
  };

  system = stdenv.hostPlatform.system;
  target = targets.${system} or (throw ''
    emela: no prebuilt release binary is published for '${system}'.
    Build from source instead with `.#emela-source`.'');
  hash = release.${system} or (throw
    "emela ${resolvedVersion}: the release has no asset for '${system}'.");
in
stdenv.mkDerivation {
  pname = "emela";
  version = resolvedVersion;

  src = fetchurl {
    url = "https://github.com/emela-lang/emela/releases/download/v${resolvedVersion}/emela-v${resolvedVersion}-${target}.tar.gz";
    inherit hash;
  };

  # The tarball holds its files at the top level rather than in a directory.
  unpackPhase = ''
    runHook preUnpack
    tar -xzf "$src"
    runHook postUnpack
  '';
  sourceRoot = ".";

  # The Linux binary links against the system's glibc, so its ELF interpreter and rpath are
  # rewritten to point into the Nix store. Nothing to do on Darwin.
  nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [ autoPatchelfHook ];
  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ stdenv.cc.cc.lib ];

  dontConfigure = true;
  dontBuild = true;
  dontStrip = true;

  installPhase = ''
    runHook preInstall
    install -Dm755 emela "$out/bin/emela"
    runHook postInstall
  '';

  # Also checks that autoPatchelf produced a binary that runs.
  doInstallCheck = true;
  installCheckPhase = ''
    "$out/bin/emela" --version
  '';

  meta = {
    description = "Emela compiler and CLI (prebuilt release binary)";
    homepage = "https://github.com/emela-lang/emela";
    changelog = "https://github.com/emela-lang/emela/releases/tag/v${resolvedVersion}";
    license = lib.licenses.asl20;
    mainProgram = "emela";
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
    platforms = builtins.attrNames targets;
  };
}
