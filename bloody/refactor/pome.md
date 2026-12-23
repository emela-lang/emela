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

## Candidates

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
