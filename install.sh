#!/bin/sh
set -eu

repo="${EMELA_REPO:-emela-lang/emela}"
install_dir="${EMELA_INSTALL_DIR:-$HOME/.emela/bin}"
version="${EMELA_VERSION:-}"

case "$(uname -s)" in
  Darwin) os="apple-darwin" ;;
  Linux) os="unknown-linux-gnu" ;;
  *)
    echo "unsupported OS: $(uname -s)" >&2
    exit 1
    ;;
esac

case "$(uname -m)" in
  arm64 | aarch64)
    if [ "$os" = "apple-darwin" ]; then
      arch="aarch64"
    else
      echo "unsupported architecture for Linux: $(uname -m)" >&2
      exit 1
    fi
    ;;
  x86_64 | amd64)
    if [ "$os" = "unknown-linux-gnu" ]; then
      arch="x86_64"
    else
      echo "unsupported architecture for macOS: $(uname -m)" >&2
      exit 1
    fi
    ;;
  *)
    echo "unsupported architecture: $(uname -m)" >&2
    exit 1
    ;;
esac

target="$arch-$os"
channel="${EMELA_CHANNEL:-stable}"

# curl for the GitHub REST API, sending GITHUB_TOKEN when set to lift the
# unauthenticated 60-requests/hour-per-IP rate limit. No -f: we want the JSON
# body even on HTTP errors so a 403 rate-limit message can be reported.
gh_api() {
  if [ -n "${GITHUB_TOKEN:-}" ]; then
    curl -sSL -H "Authorization: Bearer $GITHUB_TOKEN" "$@"
  else
    curl -sSL "$@"
  fi
}

# Resolve the download URL for the release to install:
#   EMELA_VERSION=x.y.z    -> that exact tag (either channel)
#   EMELA_CHANNEL=stable   -> the latest stable release (default)
#   EMELA_CHANNEL=nightly  -> the latest dev prerelease (published from `dev`)
#
# Pinned and stable installs build the URL from the tag alone, so they never
# touch the rate-limited api.github.com; only nightly needs to list releases.
if [ -n "$version" ]; then
  case "$version" in
    v*) tag="$version" ;;
    *) tag="v$version" ;;
  esac
  asset_url="https://github.com/$repo/releases/download/$tag/emela-$tag-$target.tar.gz"
elif [ "$channel" = "stable" ]; then
  # github.com/.../releases/latest 302-redirects to /releases/tag/<tag>; reading
  # the redirect target costs no API quota, unlike api.github.com/.../latest.
  tag="$(curl -fsSLI -o /dev/null -w '%{url_effective}' \
    "https://github.com/$repo/releases/latest" | sed -n 's#.*/releases/tag/##p')"
  if [ -z "$tag" ]; then
    echo "no stable emela release found in $repo yet" >&2
    echo "try a dev build with EMELA_CHANNEL=nightly, or pin one with EMELA_VERSION=x.y.z" >&2
    exit 1
  fi
  asset_url="https://github.com/$repo/releases/download/$tag/emela-$tag-$target.tar.gz"
elif [ "$channel" = "nightly" ]; then
  api_base="https://api.github.com/repos/$repo/releases"
  release_json="$(gh_api "$api_base?per_page=30" 2>/dev/null || true)"
  if printf '%s' "$release_json" | grep -q 'API rate limit exceeded'; then
    echo "GitHub API rate limit exceeded while looking up nightly builds for $repo" >&2
    echo "set GITHUB_TOKEN=<token> to raise the limit, or install a stable build (unset EMELA_CHANNEL)" >&2
    exit 1
  fi
  asset_url="$(printf '%s\n' "$release_json" \
    | awk -v target="$target" '
        /"prerelease": true/ { prerelease = 1 }
        /"prerelease": false/ { prerelease = 0 }
        /"browser_download_url":/ && prerelease && $0 ~ "emela-.*-" target "\\.tar\\.gz" {
          sub(/^.*"browser_download_url": *"/, "")
          sub(/".*$/, "")
          print
          exit
        }
      ')"
else
  echo "unknown EMELA_CHANNEL '$channel' (expected 'stable' or 'nightly')" >&2
  exit 1
fi

if [ -z "$asset_url" ]; then
  echo "could not find an emela release asset for $target in $repo" >&2
  exit 1
fi

# Prints the SHA-256 of a file in hex.
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum <"$1" | cut -d ' ' -f 1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 <"$1" | cut -d ' ' -f 1
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 <"$1" | sed 's/^.*= *//'
  else
    echo "cannot verify the download: install sha256sum, shasum or openssl" >&2
    return 1
  fi
}

# Succeeds for v0.29.2 and older, which were released without SHA256SUMS. Fails for a tag that is
# not a version, so an unexpected tag is never exempt from the verification.
predates_checksums() {
  printf '%s\n' "$1" | awk '
    !/^v[0-9]+\.[0-9]+\.[0-9]+(-.*)?$/ { exit 1 }
    {
      split(substr($0, 2), part, /[.-]/)
      exit !(part[1] == 0 && (part[2] < 29 || (part[2] == 29 && part[3] <= 2)))
    }
  '
}

asset="${asset_url##*/}"
release_url="${asset_url%/*}"

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT HUP INT TERM

curl -fsSL "$asset_url" -o "$tmp_dir/emela.tar.gz"

# Verify the tarball against the SHA256SUMS of the same release before unpacking it. No -f, to
# tell a release without the file (404) from a failed download.
sums_status="$(curl -sSL -o "$tmp_dir/SHA256SUMS" -w '%{http_code}' "$release_url/SHA256SUMS")"
if [ "$sums_status" = 200 ]; then
  expected="$(awk -v asset="$asset" '$2 == asset { print $1; exit }' "$tmp_dir/SHA256SUMS")"
  if [ -z "$expected" ]; then
    echo "SHA256SUMS of the release has no entry for $asset; not installing" >&2
    exit 1
  fi
  actual="$(sha256_of "$tmp_dir/emela.tar.gz")"
  if [ "$actual" != "$expected" ]; then
    echo "checksum mismatch for $asset; not installing" >&2
    echo "  expected $expected" >&2
    echo "  actual   $actual" >&2
    exit 1
  fi
elif [ "$sums_status" = 404 ] && predates_checksums "${release_url##*/}"; then
  echo "warning: ${release_url##*/} was released without checksums; $asset is not verified" >&2
else
  echo "could not download $release_url/SHA256SUMS (HTTP $sums_status); not installing" >&2
  exit 1
fi

tar -xzf "$tmp_dir/emela.tar.gz" -C "$tmp_dir"

mkdir -p "$install_dir"
# Copy next to the old binary, then rename over it. Overwriting the old file in place keeps its
# inode, and macOS kills the new binary on launch (SIGKILL) because the kernel still holds the old
# code signature for that inode.
staged="$install_dir/.emela.$$"
find "$tmp_dir" -type f -name emela -perm -u+x -exec cp {} "$staged" \; -quit

if [ ! -x "$staged" ]; then
  rm -f "$staged"
  echo "failed to install emela into $install_dir" >&2
  exit 1
fi
mv -f "$staged" "$install_dir/emela"

echo "installed $("$install_dir/emela" --version) to $install_dir/emela"

case ":$PATH:" in
  *":$install_dir:"*) ;;
  *) echo "add $install_dir to PATH to run emela directly" ;;
esac
