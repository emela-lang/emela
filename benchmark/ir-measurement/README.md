# IR measurement scripts

The scripts that produced the measurements in
`docs/ir-optimization-measurement.md`. They are kept for reproducibility;
the benchmark harness in `benchmark/run.py` remains the supported
measurement path.

Environment variables:

- `IR_MEASURE_WT` — repository root (default: current directory)
- `IR_MEASURE_EMELA` — path to the `emela` binary (default: `target/debug/emela`)
- `IR_MEASURE_OUT` — results directory (default: `ir-measurement-results`)
- `IR_MEASURE_PROBES` — probes directory (default: `benchmark/ir-measurement/probes` under `IR_MEASURE_WT`)

- `measure.py` — builds benchmarks and corpus programs, records
  sizes, build times and interleaved runtime medians.
- `collect_stats.py` — collects `IRMEASURE_STATS` / dump lines per program build.
- `aggregate_stats.py` — aggregates a `collect_stats.py` output file.
- `count_any.py` — counts `Type::Any` occurrences in Core dumps.
- `count_residual.py` — counts residual patterns in final Core dumps.
- `probes/` — the probe programs used by `collect_stats.py`.
