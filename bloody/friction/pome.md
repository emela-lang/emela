# Blood friction: pome

What got in the way while porting `crates/emela-pome` to `emela/pome` (and `emela/pome_net`) on Blood
v0.0.19. Each entry has a minimal example and the workaround used. Newest last.

## `toml`'s syntax errors are worded differently from `toml_parser`'s

`toml.parse_cst_bytes_with("x = \"\\q\"\n", .V1_1)` fails with `invalid escape in a string` at the
same position where the Rust `toml` crate says ``missing escaped value, expected `b`, `e`, ...``. The
position (line, column, byte offset) agrees in every case tried, the words do not, and Emela shows the
words to the user (`TOML parse error at line .., column ..`). Workaround: `emela/pome/de.blood`
frames every error the way `toml::de::Error` displays it, translates the messages known to differ
(`duplicate key`, `table is defined more than once`, `invalid escape in a string`), and passes the
others through. A `Pome.toml` with another syntax error shows Blood's wording.

## No typed (serde-like) decoding with spans over `toml`

`toml.Value` has no spans and `toml.parse` gives no way to say "this field of this struct has the
wrong type here". The Rust crate's errors (`missing field`, `invalid type: integer `1`, expected a
string`, untagged-enum failures) carry the span of the offending value. Workaround:
`emela/pome/de.blood` builds its own value tree from the CST's spans, with the spans `toml`'s
deserializer uses (root at 0..0, header tables at `[...]`, implicit tables at their key), visits
tables in key order (the Rust side uses a `BTreeMap`), and decodes each Rust type by hand.

## `toml` cannot edit a document the way `toml_edit` writes it back

`toml.set_value` edits a value's span in place, which is what a human wants, but `toml_edit`
rewrites the whole document from its tree: every key/value and header line ends in `\n` (CRLF
documents come back with LF), all `\r` outside string values goes, a reformatted key loses its
comments, a new table goes after every other table and before trailing comments. To keep edited
`Pome.toml` files byte-identical, `emela/pome/edit/document.blood` models that tree on top of the
CST spans and renders it the way `toml_edit`'s `encode.rs` does.

## `toml`'s string formatting differs from `toml_writer`

`toml.format_toml_string("it's \"q\"")` always writes a basic string with escapes, while
`toml_writer` picks a literal string (`'...'`) when that avoids escapes. Workaround:
`emela/pome/toml_write.blood` ports `TomlStringBuilder::as_default` and `TomlKeyBuilder::as_default`
for `Pome.lock` and edited manifests.

## `match` copies enum payloads, so a tree of enums cannot be edited in place

```blood
match t.items[i].node {
    .Table(child) => { child.dotted = true }   // changes a copy
}
```

Workaround: a flat struct with a `kind` tag and one field per variant (`edit.Item`, `de.Value`), so
`t.items[i].table.dotted = true` writes through.

## A field default that builds a recursive type is refused

```blood
pub struct Item { pub table: Table = Table.new() }   // Table holds Vec<Item>
```

`blood test` refuses it with `[contract] rejected unsupported_type (Item)`, although the same types
without the defaults are fine. Workaround: constructor functions (`Item.of_table`, `Item.of_value`).

## `Vec.remove` fails `NotFound` even for an index known to be in range

Every ordered removal needs a fallback value: `t.items.remove(i) ?? Item.of_table("", "", Table.new())`.
`let _: Option<T> = try v.remove(i)` works but `blood lint` reports it as `silent_try_discard`.

## `[T]` has no `contains`

`fn f(dev: [SourcePath]) { dev.contains(p) }` fails with `no method .contains on [SourcePath]`;
`Vec<T>` has it. Workaround: take `Vec<T>`.

## Adding one environment variable to a child process means copying all of them

`std.sys.Command.env` is `Option<Vec<str>>`: `.None` inherits, `.Some` replaces everything. The Rust
crate runs git with `GIT_TERMINAL_PROMPT=0` added. Workaround: copy `std.sys.Env.vars_bytes()` into
`KEY=VALUE` strings and append the one variable.

## No buffered binary run of a child that also takes stdin

`std.sys.run_bytes` captures stdout as bytes but gives the child no stdin; `std.sys.spawn_io` gives
stdin, but `IoChild.close` returns `stdout: str`. The Rust crate feeds object ids to
`git cat-file --batch` on stdin and reads binary contents back. Workaround: one
`git cat-file blob <oid>` per file through `run_bytes`; the contents are the same.

## Permission bits can only be set on an open descriptor

There is `std.sys.set_file_mode(fd, mode)` but no path-based chmod. Making a cached version
read-only (0444 files, 0555 directories, as the Rust crate does) opens every file and directory
with `OpenHow.Read`, sets the mode, and closes it.

## A service's default layer is not provided in tests

`pub service Progress default Progress.Silent` is wired for `main`, but a test calling a function
that `needs { Progress }` is refused with `service_wiring` until it writes
`provide { emela.pome.fetch.Progress.Silent }`.

## No public Ed25519 point check

`ed25519-dalek`'s `VerifyingKey::from_bytes` refuses 32 bytes that are not a curve point ("not an
Ed25519 key"); `std.crypto` decodes points only inside `ed25519_verify_bytes` (`ed_decode_prime_order`
is private). Workaround: `sumdb/note.blood` checks decompressibility with Euler's criterion over
`std.bigint.BigInt`.

## Error texts of other libraries have no Blood counterpart

The Rust crate shows `io::Error` (`No such file or directory (os error 2)`), `ureq` and `serde_json`
errors inside its own messages. `fetch/cache.blood`'s `io_error_text` rebuilds the `io::Error` form
from `IoKind.message()` and the errno; a `ureq` error (`GET <url>: <error>`) and a malformed proxy
`.info` (`serde_json`'s `expected value at line 1 column 1`) show Blood's `http` and `std.json` words.

## `try` turns only one failure type into a `Result`

`let r = try f()` where `f` fails with two types is refused ("`try` wraps exactly one failure");
the choices are `let r: Option<T> = try f()` (losing the error) or `try { .. } catch { .. }` with an
arm per type.

## `std.r#test.TempDir` is for tests

The fetcher's `direct` needs a temporary bare repository in production code too. Workaround:
`fetch/direct.blood` makes its own directory under `$TMPDIR` with `Fs.temp_seed` and removes it with
`defer`.
