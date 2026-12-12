#!/usr/bin/env bash
# Records the hashes of a release's binary tarballs in nix/versions.json and makes it the latest
# version, so the flake's `emela` package fetches that release.
#
#   nix/pin.sh v0.29.0
#
# The release workflow runs it once the release is public. It needs only curl, openssl and jq (no
# Nix): the hash Nix checks for `fetchurl` is the SHA-256 of the file, written as `sha256-<base64>`.
set -euo pipefail

repo="${EMELA_REPO:-emela-lang/emela}"
json="$(cd "$(dirname "$0")" && pwd)/versions.json"

tag="${1:?usage: nix/pin.sh <tag, e.g. v0.29.0>}"
version="${tag#v}"

# The Nix system and the target triple in the asset's name. Keep in step with `targets` in
# nix/binary.nix.
systems="aarch64-darwin:aarch64-apple-darwin x86_64-linux:x86_64-unknown-linux-gnu"

entry='{}'
for pair in $systems; do
  system="${pair%%:*}"
  target="${pair##*:}"
  url="https://github.com/$repo/releases/download/v$version/emela-v$version-$target.tar.gz"
  echo "fetching $url" >&2
  hash="sha256-$(curl -fsSL "$url" | openssl dgst -sha256 -binary | base64)"
  entry="$(jq -c --arg s "$system" --arg h "$hash" '.[$s] = $h' <<< "$entry")"
done

tmp="$(mktemp)"
jq --arg v "$version" --argjson e "$entry" '.latest = $v | .releases[$v] = $e' "$json" > "$tmp"
mv "$tmp" "$json"
jq --arg v "$version" '.releases[$v]' "$json" >&2
