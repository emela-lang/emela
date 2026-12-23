# Refactoring candidates: pome

Places in `emela/pome` and `emela/pome_net` where a Blood feature that Rust lacks would make the code
clearer, for the refactoring pass at the end of M1. Output must stay the same.

## Already used while porting

- Services instead of trait objects: `fetch.Transport` (the Rust `Transport` value in `Fetcher<T>`)
  and `fetch.Progress` with `default Progress.Silent` (the boxed `dyn Progress`). The driver and the
  language server will only name `needs { Transport }`; the language server provides
  `Transport.Offline`, the command line `emela.pome.net.Http`.
- Callbacks with `fails E` instead of the `Requirements` and `TileSource` traits with associated
  error types (`mvs.build_list`, `tlog.verify_inclusion`).
- `AddOptions` instead of two `bool` parameters of `Project.add` (`blood lint`'s `bool_param_flag`).

## Applied (milestone-1 refactoring pass)

- `2c769800`: `requires` on the Merkle tree helpers: `tree_range` (`lo < hi && hi <= size`),
  `TreeReader.root` (`n <= size`), `TreeReader.root_with_leaf` (`index < n && n <= size`),
  `hash_at` (`i < data.len() / 32`). A violation now blames the caller instead of trapping on an
  index deep inside.
- `856ca0f3`: property tests (`std.Tape`) for minimal version selection on random graphs: the build
  list does not depend on the order of the root requirements; every root requirement is met; adding
  a root requirement never drops a selected Pome or lowers its version. (The law "raising one root
  requirement" is false when the raised version stops requiring something, so the test adds one.)
- `216bd3cd` (a fix found on the way, not a refactoring): `Cache.put_dir` left its temporary
  directory behind when writing a file failed; the Rust crate's `tempfile::TempDir` removes it on
  every failure before `keep`. The staging steps moved to `staged_dir` with one
  `errdefer remove_read_only(tmp)`, which also replaced the explicit removal for a bad file name.
  `fetch/cache_tests.blood` checks it.
- `eac0ec14`: `pub bundle Fetching = { Transport, Progress, std.sys.Fs, std.sys.Process, std.sys.Env }`
  names the row thirteen functions of `Fetcher` and `Project` repeated. A bundle expands to the same
  services, so callers that list them one by one (the driver) are unchanged.
- `0777baf8`: property tests that `toml_write.string_repr` and `key_repr` read back as the string
  or key whichever spelling they pick.

An offline comparison with the oracle (`emela pome remove`, `EMELA_POMEPROXY=off`, dependencies
replaced by local directories) on seven manifests (comments, CRLF, `[dev-dependencies]`, a
literal-string key, the only dependency, an absent one, `github:` form) gave byte-identical
`Pome.toml`, `Pome.lock` and requirement changes. The harness was throwaway and is not committed.

## Rejected

- `type Commit = str where is_commit(self)`: `Locked.commit` is not an invariant of the type.
  `Lock.parse` decodes every entry first and reports a bad commit as a `LockError` after the format
  version check, and `lock_tests` builds a `Locked` with `commit = "abc"` on purpose.
- `H1` as a refined `str`: the struct with a private field already lets only `H1.parse`,
  `tree_hash` and `manifest_hash` build one; a refined `str` would expose the text and check the
  predicate at every construction.
- A refined tile `width`: `Tile` is a public struct the vector tests build from a parsed width, so
  every construction would need `TileWidth(..)`; the width is bounded by the one place that makes it
  (`tree_subtree`).
- `@derive(std.Json)` for the proxy's `.info`: the decode errors are shown to the user
  (`missing field `version``, `invalid type: expected a string`), and the derive words them
  differently.
- A `linear` guard for `direct`'s bare repository: one `defer remove_read_only(dir)` already covers
  every path. For the cache's temporary directory `errdefer` says the rule (removed on failure,
  kept on success) in one line; a linear value would need an explicit discard before each of the
  five `fail`s.
- `std.sys.MemFs` for the proxy-only tests: the cache sets permission bits through descriptors
  (`set_file_mode`), which `MemFs` refuses; taking the mode change as a service would add a service
  to the public API for tests only.

## Cross-package proposals

- `Config.from_env(home: Option<str>, var: str -> Option<str>)` could read `std.sys.Env` itself
  (`Config.from_env(home: Option<str>) needs { std.sys.Env }`), and `config_tests` would provide
  `std.sys.Env.Test`. Callers: `emela/driver/command/doctor.blood` (`pome_report`),
  `emela/driver/oracle/check_tests.blood`, `emela/driver/oracle/run_tests.blood`, and the CLI port.
- `edit/document.blood` (a `toml_edit`-compatible document model) and `toml_write.blood`
  (`toml_writer`'s spellings) do not depend on Emela: candidates for a general package under `pkg/`
  (a TOML editor that writes back what `toml_edit` writes). `emela/pome` would depend on it; nothing
  else uses them today.
- The driver's functions that list the five fetching services could name `emela.pome.fetch.Fetching`.

## Candidates noted while porting


- Refined types for values whose rule Rust checks by hand: a commit as
  `type Commit = str where lock.is_commit(self)` (40 lowercase hex digits; `Lock.parse` and the
  proxy's `.info` check it), `H1` as a refined `str` instead of a struct with a private field, a
  tile's `width` as `u64 where self >= 1 && self <= TILE_WIDTH`.
- Contracts on the Merkle tree helpers: `tlog.tree_range` `requires lo < hi`, `tlog.hash_at`
  `requires (i + 1) * 32 <= data.len`, `TreeReader.root` `requires n <= size`. They now rely on the
  callers alone, as in Rust.
- `@derive(std.Json)` for the proxy's `.info` / `@latest` document (`fetch.parse_info` decodes it by
  hand because `commit` is optional and unknown fields are ignored).
- A `linear` guard for the cache's temporary directory in `Cache.put_dir` and for `direct`'s bare
  repository, so that "removed on every path" is checked instead of arranged with `defer` and
  explicit cleanup calls.
- Property tests (`verify`) for the laws of minimal version selection that the Rust tests show by
  example: raising one root requirement never lowers a selected version, and the result does not
  depend on the order of the root requirements.
- `std.sys.MemFs` in the tests that need no real files: the manifest, lock and edit tests are
  already pure; `fetch_tests` and `project_tests` use real temporary directories because `direct`
  runs `git` and the cache sets permission bits through native descriptors (`MemFs` refuses
  `set_file_mode`). The proxy-only tests could run on `MemFs` if the cache took the mode change as a
  service.
- `edit/document.blood` (a `toml_edit`-compatible document model) and `toml_write.blood`
  (`toml_writer`'s string spellings) do not depend on Emela: candidates for a general package under
  `pkg/` (a TOML editor that writes back what `toml_edit` writes).
