#!/bin/sh
# Lets cargo use the library crates of the workspace that a build of main compiled.
#
#   scripts/ci/libraries.sh record <list>   after the build of main: lists its sources in <list>
#   scripts/ci/libraries.sh reuse <list>    before another build, with those libraries in target/
#
# Cargo compiles a crate again when one of its sources is newer than the last build of the crate. A
# checkout writes every file anew, so all of them are newer, whatever they contain. `reuse` compares
# the files of the checkout with the list by the hash Git has of their contents, and gives those that
# are the same an old time. The others keep the time of the checkout: cargo compiles their crates,
# and the crates that depend on them.
#
# Cargo itself notices any other difference that matters: the version of rustc, the profile, the
# flags, the features and the versions of the dependencies.
set -eu

# Mode, hash, stage and, after a tab, path of every file of the checkout.
files() {
  git -c core.quotePath=false ls-files --stage | LC_ALL=C sort
}

case "$1" in
record)
  files >"$2"
  ;;
reuse)
  files | LC_ALL=C comm -12 "$2" - | cut -f 2 | tr '\n' '\0' |
    xargs -0 touch -c -h -t 200001010000
  echo "changed since the build of the libraries:"
  files | LC_ALL=C comm -13 "$2" - | cut -f 2 | sed 's/^/  /'
  ;;
*)
  echo "usage: $0 record|reuse <list>" >&2
  exit 2
  ;;
esac
