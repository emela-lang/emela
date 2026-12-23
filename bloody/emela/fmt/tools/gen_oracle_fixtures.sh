#!/bin/sh
# Rewrites the oracle's outputs in testdata/oracle for the inputs they name.
#
# A fixture `crates__emela-syntax__test_data__parser__ok__closures.emel.out` is the standard
# output of `emela fmt -` (the Rust formatter at the reference commit) for the repository file
# `crates/emela-syntax/test_data/parser/ok/closures.emel` (`__` stands for `/`). An input the
# oracle refuses has `<name>.codes` instead: the codes of its `error[CODE]` lines, in order.
#
# Run from bloody/: sh emela/fmt/tools/gen_oracle_fixtures.sh
set -eu
oracle="$HOME/.cache/bloody-emela/emela-oracle-cc709495"
dir=emela/fmt/testdata/oracle
tmp=$(mktemp)
for fixture in "$dir"/*.out "$dir"/*.codes; do
  [ -e "$fixture" ] || continue
  name=$(basename "$fixture")
  name=${name%.out}
  name=${name%.codes}
  src="../$(printf '%s' "$name" | sed 's|__|/|g')"
  if "$oracle" fmt - < "$src" > "$dir/$name.out" 2> "$tmp"; then
    [ ! -e "$dir/$name.codes" ] || mv "$dir/$name.codes" "$tmp.old"
  else
    grep -o 'error\[[A-Z0-9]*\]' "$tmp" | sed 's/error\[\(.*\)\]/\1/' > "$dir/$name.codes"
    mv "$dir/$name.out" "$tmp.old"
  fi
done
rm -f "$tmp" "$tmp.old"
