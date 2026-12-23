# Refactoring ideas: driver, project

Places in `emela/driver/project*.blood` where a Blood feature that Rust lacks would make the code
easier to follow. Not done during the port, to keep it a port.

- Done (`Dependencies.refs_in_range()`, ensured by `project_dependencies` and required by
  `add_dependencies`; `root_names` requires `dependency_refs_below(refs, pomes.len())`;
  `check_dependency_targets` only compares the indices, so it needs no contract):
  `DependencyRef.pome` is an index into `Dependencies.pomes`, and `root_names` and
  `check_dependency_targets` indexed with it unchecked. A `requires` on the functions that take both
  (every `r.pome < pomes.len()`), checked once where `project_dependencies` builds them, would state
  the invariant the Rust code keeps in a doc comment.
- `check_compiler_version` compares `(u64, u64, u64)` tuples parsed by hand, with a copy of Rust's
  `str::parse::<u64>` (`dependencies_parse_u64`, for the leading `+`). A refined
  `CompilerVersion` with `Ord` and a `parse` that fails would name the rule ("missing parts are 0,
  parts after the third are ignored") in one place.
- `project_features_in` threads `mut sources` and a `mut file: Option<FileId>` cache through
  `experimental_at` to add `Pome.toml` to the sources only once and only when a diagnostic points
  into it. A small `ManifestSource { text, path, file }` value, or a service the pipeline provides,
  would replace the two out-parameters, and `check_license` could share it.
- `root_names` keeps a sorted `Vec<(str, u64)>` to imitate the Rust `BTreeMap` and searches it
  linearly for a duplicate. A sorted map type (or `std.OrderedMap` plus a sort) would say "unique
  names, in name order" directly.
- The `PomeError` messages of `project_dependencies` are built as strings at each failure (`"$file:
  $message"`). A `fails { ManifestAt { file, error } , LockMissing, .. }` row with the formatting
  in one `Show` would let the language server tell the failures apart without parsing messages.
- `Features` hides its `Vec<str>` and sorts it in `Features.new`. A refined type
  (`where` sorted and unique) would let `features_enabled_in` and the flag loop of
  `project_features_in` build it without a second sort.
