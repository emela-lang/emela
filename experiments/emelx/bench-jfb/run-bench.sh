#!/bin/sh
# Runs the runner of js-framework-benchmark on the frameworks we compare, and prints the table.
# The server must be running (`cd jfb/server && npm start`).
#
#   ./run-bench.sh [count] [framework ...]
#
# BENCHMARKS: which ones (default: the nine for CPU and three for memory).
# count: runs of each CPU benchmark (default 10). The results go to `results/<label>/`.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
count=${1:-10}
[ $# -gt 0 ] && shift
frameworks=${*:-calyx vanillajs solid svelte react-hooks vue}
chrome=${CHROME:-$HOME/.cache/puppeteer/chrome/mac_arm-152.0.7977.42/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing}
label=${LABEL:-$(date +%Y%m%d-%H%M)}
args=""
for f in $frameworks; do args="$args keyed/$f"; done

echo "load before: $(uptime)"
cd "$here/jfb/webdriver-ts"
mkdir -p results
# The runner adds to `results/`; start from an empty one so that the table is of this run only.
mkdir -p "$here/results/raw"
if [ -n "$(ls results)" ]; then mv results "$here/results/raw/previous-$label" && mkdir results; fi
# shellcheck disable=SC2086
npm run bench -- --headless --chromeBinary "$chrome" --count "$count" --framework $args \
  --benchmark ${BENCHMARKS:-01_ 02_ 03_ 04_ 05_ 06_ 07_ 08_ 09_ 21_ 22_ 25_} >"$here/results/raw/$label.log" 2>&1 ||
  echo "the runner reported errors: grep failed $here/results/raw/$label.log"
echo "load after: $(uptime)"
mv results "$here/results/raw/$label"
mkdir results
node "$here/tools/table.mjs" "$here/results/raw/$label" | tee "$here/results/$label.md"
