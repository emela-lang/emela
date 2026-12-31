# Changelog

The version of the extension follows the version of the `emela` binary it was released with.

## 0.30.0

Released with `emela` 0.30.0. The features of 0.30.0 come from `emela lsp`. The syntax highlighting
covers the new syntax:

- `dyn handler`, `provide` and `scoped with`.
- `fn name by e`, and `X by S` in the items of `with`.
- `pure fn`, `loop`, `for` and `break`.
- `where` as the guard of an arm.
- The unsigned integer types `UInt8`, `UInt` and `UInt64`.
- `ensure` and `instead`, of the experimental feature `ensure`.

`finally`, `continue`, `null`, `nil` and `typeof`, which are reserved from 0.30, are marked as errors.

## 0.29.0

Released with `emela` 0.29.0. The features of 0.29.0 come from `emela lsp`.

- `<-` in an effect alias (`console <- Console`) is one operator. It was coloured as `<`
  followed by `-`.

## 0.28.0

Released with `emela` 0.28.0. The extension itself has no changes: the features of 0.28.0 come
from `emela lsp`, and the syntax highlighting covers the new syntax (`use E` as a type, local
`fn`, `derive`) with its current rules.

## 0.27.0

- The extension has an icon on the Visual Studio Marketplace and in the Extensions view.
- `.emel` files have a file icon.

## 0.25.0

The first release on the Visual Studio Marketplace.

- Syntax highlighting follows the current grammar: `#` comments, attributes (`@export`,
  `@entry`, `@test`, ...), string interpolation, multi-line strings, effects, handlers and
  layers.
- The command **Emela: Restart Language Server**.
- A status bar item with the state of the language server. Clicking it restarts the server.
- Changing `emela.serverPath` restarts the server.
- The `emela` binary is looked up on `PATH` and then in `~/.emela/bin`. When it is not found, a
  notification links to the install instructions and the setting.
- Removed `emela.packageRoots`. It passed `--package` arguments, which `emela lsp` no longer
  takes, and kept the server from starting.
