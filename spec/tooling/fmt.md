# formatter `[fmt]`

This section defines the shape of the source the formatter outputs. The formatter is shared by `emela fmt` (`[cmd.fmt]`) and the language server's formatting (`[lsp.formatting]`). Whichever calls it, it returns the same output for the same input.

## Input and output `[fmt.io]`

- The line width is 100. Width is counted as display width, and a full-width character counts as 2. A line that does not fit because a string or name is long can exceed the width.
- A file with a syntax error is not formatted. E1404 (`use` in the place of the uses clause), E1405 (`fn(...)` in an expression) and E1406 (a guard written after `if`) are not syntax errors here: the formatter rewrites them (`[fmt.signature]`, `[fmt.closure]`, `[fmt.block]`). It also rewrites `uses {}` on an external function as `pure fn` (W5001, and E5002 from the minor version after the one that adds `Io`, `[fmt.signature]`).
- `use E` written as an expression (E4410, and E4402 for a host effect, a host kind or External, `[effect.use]`) is not a syntax error here either, also with `.` or `(` directly after it. The formatter does not rewrite it: the expression is kept as written, and the file is formatted.
- The formatter re-reads the formatted result and confirms that it has no syntax error and that its token sequence and order of comments match the input, apart from these rewrites. If they do not match, it is an internal error, and the input is not rewritten.
- Line endings are normalized to LF, trailing whitespace is removed, and the file ends with a single newline. An empty file is output empty.
- The indentation and width cannot be changed. The formatting options the language server receives (`[lsp.formatting]`) do not change them either.

## Whitespace and line breaks `[fmt.space]`

- Indentation is two spaces.
- Consecutive blank lines are collapsed into one. Blank lines at the start and end of a file, a block, or a sequence of arms are removed. Blank lines inside sequences such as arguments are also removed.
- Blank lines between top-level declarations are kept as in the original source (0 or 1). No blank lines are added.
- One space is placed before and after operators, after `,`, and after `:`. No space is placed before `:`, inside parentheses, or before and after `.` and `..`. Only the braces of an effect set get spaces inside (`uses { Io, Clock }`).
- Experimental (`option-error-operators`). No space is placed before postfix `?` or `!`, or inside `?T?` (`x?ParseError?`), except that one space separates a `?` from the postfix `?` or `?T?` after it (`x?ParseError? ?Late?`, `[grammar.expr]`).
- The space between `-` and a number in a pattern is removed (`[fn.match]`).
- The shorthand of named arguments and field patterns (`id:`) is kept as is. `id: id` is not rewritten to the shorthand either.
- The `=` of bindings is not aligned, because adding one line would make the surrounding lines part of the diff.
- A trailing comment is preceded by one space and is not aligned, for the same reason as the `=` of bindings.

## Blocks and control constructs `[fmt.block]`

- A block or a sequence of arms (match, escape) stays on one line as long as it was written on one line in the original source (no line breaks, at most one statement or arm) and fits in the width. If the original spans multiple lines, it is formatted on multiple lines. An empty block is `{}`.
- The blocks of if, else if, and else are broken together. If any of them is multiline, all of them are multiline.
- One space is placed on each side of the `<-` of a `for` and before its block (`for x <- xs { ... }`).
- A `}` followed by `else {` on the next line is normalized to `} else {` (rule 3 of `[lex.continuation]`). However, if the `}` is followed by a trailing comment, `else` is placed on the next line.
- The formatter rewrites `if` before the guard of a match or escape arm (E1406) as `where`.
- Experimental (`ensure`). The formatter writes the `instead` of an ensure statement on the line where the condition, or the value and the guard, end, after one space. However, if that line ends with a trailing comment, `instead` is placed on the next line. The instead block follows the first item of this section. A long ensure statement is broken only by the rules of `[fmt.wrap]` inside the condition, the value or the guard, and inside the instead block: the formatter does not break before `where` or `instead`, or after `=`.
- Experimental (`scoped-with`). The items of a scoped with are formatted by the rule for the items of a with (`[fmt.wrap]`), with the end of the statement in place of the `{`.
- The `->` of match and escape arms is aligned only among the arms of the same sequence that fit on one line. If alignment makes some arm exceed the width, the arm with the longest head (pattern and guard) is excluded from alignment and alignment is redone. Arms that contain comments are not aligned.
- Experimental (`dyn-handler`). `provide { ... }` is formatted as a block of items, like a handler body (`[fmt.decl]`): one space between `provide` and `{`, items one per line (with up to one blank line kept), and `release { ... }` formatted as a block by the first item of this section.

## Wrapping `[fmt.wrap]`

- A sequence of arguments, parameters, tuple elements, list elements, type arguments, or pattern arguments is put on one line without a trailing comma if it fits. If it does not fit, it is put one element per line with a trailing comma. A trailing comma in the original source does not affect how it is broken.
- However, if the last element has a trailing comment and the original source has no comma, no comma is added, because the added comma would go inside the comment.
- The `..expr` of a record update (`User(name: "b", ..user)`) is treated as the last element of the argument sequence, and when broken, it also gets a trailing comma.
- If the last argument is an anonymous function with a block (it can also be the value of a named argument), the formatter keeps the parenthesis open and hugs the body, as long as the other arguments fit on one line and the text up to `f(xs, |x| {` fits in the width.
- Binary operators are broken by grouping a chain of operators of the same precedence, breaking before each operator and indenting one level. The formatter does not break before `-` or `||` outside brackets, because a `-` at the start of a line starts a new statement as unary minus and a `||` as an anonymous function (`[lex.continuation]`). A chain of `||` that does not fit outside brackets is enclosed in parentheses, and broken before each `||` inside them. A chain already inside brackets is broken without adding parentheses.
- A pipeline is broken before every `|>` if the original source has a line break before at least one `|>`. Otherwise, the width decides. If there is a single pipe and its right side can be broken inside a hugged anonymous function, the pipe is not broken as long as the first line fits (`xs |> List.map(|x| {`).
- The formatter does not break after the `=` of a binding or after the `->` of an arm, because an expression at the start of a line starts a new statement.
- For a postfix match or escape, when its left side is a pipeline and that pipeline is broken (the `|>` lines are lined up indented one level), `match {` or `escape {` is placed on the next line indented one level, and the arms are indented one more level. When the left-side pipeline fits on one line, when it breaks only inside a hugged anonymous function, or when the left side is not a pipeline, the construct continues on the same line, like `} match {`. When the pipeline fits on one line but adding `match {` exceeds the width, only `match {` is moved to the next line. A line starting with `match` continues the previous line by rule 1 of `[lex.continuation]`.
- The inside of a string interpolation `#{ }` is not broken by width. Whitespace inside it is normalized. Only line breaks caused by comments and multiline blocks are kept.
- The item list of a with expression (`[effect.with]`) is put on one line without parentheses and without a trailing comma (`with A, B {`) if the header up to `{` fits in the width and contains no comments or constructs that force a line break inside the list. When a with has two or more items and the header up to `{` does not fit, or when a comment inside `with (...)` forces a line break, the item list is enclosed in parentheses (`with (`), put one item per line with a trailing comma, and closed with `) {`. As for other sequences, no comma is added after a trailing comment when the original source has no comma. When a with has a single item whose arguments do not fit, the item's argument list is broken without adding parentheses around the item list.
- A sequence or expression that contains a multiline string is always broken there.

## Anonymous functions `[fmt.closure]`

- No space is placed inside the parameter list (`|x|`, `|a, b|`, `||`). One space is placed after it.
- Nested anonymous functions are separated by a space (`|x| |y| x`).
- An anonymous function that is the right operand of a binary operator or `|>`, or the operand of a unary operator, is enclosed in parentheses (`a || (|| b)`).
- When the whole body is a block that was written on one line with one expression, the braces are removed (`|x| { x + 1 }` becomes `|x| x + 1`). A block written over several lines keeps its braces, even with one expression, as the body of an if does: the line breaks are taken as the writer's intent.
- The formatter rewrites `fn(params) { body }` in an expression (E1405) as an anonymous function: `|params| e` when the block has one expression on one line, and `|params| { ... }` otherwise. It adds the parentheses that the extent of the body requires (`fn(x) { x }(1)` becomes `(|x| x)(1)`).

## Signatures `[fmt.signature]`

The signatures of fn declarations and effect operations are formatted as follows.

- In a function declaration, only the parameter sequence is broken by width. `->` is not broken and is placed on the same line as `)`.
- The `fails` and `uses` clauses (rule 4 of `[lex.continuation]`) form a single group placed after the parameter sequence. If they do not fit on the line, both are placed on the next line, indented one level (the form in the example of `[lex.continuation]`). If the first line still does not fit, the parameter sequence is broken.
- When the parameter sequence is broken, the clauses stay on the `)` line as long as they fit there.
- The `{` of the body is attached to the last line of the signature.
- Experimental (`default-arguments`). A default value (`[fn.args]`) is written on the line of its parameter, with a space on each side of `=`.
- The inside of a clause (the `|` sequence of `fails`, the set of `uses`) is not broken, except for things that force a line break, such as a comment inside `uses { ... }`.
- A uses clause always has braces. The formatter adds them around a bare name (`uses Db` becomes `uses { Db }`, `uses R` becomes `uses { R }`), and rewrites the old clause (E1404: `use Db` becomes `uses { Db }`). Set type arguments of named types are not changed.
- On an fn declaration that has `@external`, no body, no `suspend` and no `pure`, the formatter removes a uses clause `uses {}` and writes `pure` before `fn` (W5001, and E5002 from the minor version after the one that adds `Io`, `[ext.decl]`). It goes by the written form only: an fn whose `@external` is not among its attributes is not changed. A clause written `use {}` (E1404) is rewritten in the same run. A uses clause with a comment inside is not rewritten, since the formatter keeps every comment (`[fmt.io]`).
- A signature that fits is put on one line. However, if the original source wrote the clauses on the next line, they stay on the next line even if they fit. If either clause is on the next line, the whole group is broken, so both are lined up on the next line. Line breaks in the parameter sequence of the original source are not kept.

```emel
pub fn get(url: String) -> Response
  fails InvalidUrl | ConnectionFailed | ResponseNotText
  uses { Http } {
  ...
}
```

## Declarations `[fmt.decl]`

- The heads of declarations follow the same rules as fn. Sequences of type parameters, arguments, and fields are written directly after the name, and everything else is separated by one space. Experimental (`dyn-handler`): `dyn handler` declarations and `dyn handler` member declarations follow the signature wrapping rules of `[fmt.signature]` (`->` on the `)` line, `fails` wrapped if needed, one space between `dyn` and `handler`).
- Attributes are placed one per line. The inside of `@external(js, "x")` is formatted by the same rules as an argument sequence. A field attribute (`@json("n") name: String`) is placed on the same line as the field.
- The bodies of enum variants, layer handlers, effect, handler, trait, and impl are put one item per line with the separating commas removed if they span multiple lines in the original source (the form in the example of `[data.enum]`). If the original is on one line, they keep the `{ Red, Green, Blue }` form as long as they fit, and become multiline otherwise. Up to one blank line between items is kept.
- An fn written with `by` (`fn compare by compare_my_float`) is put on one line if it fits. A line break after `by` would end the item (`[lex.continuation]`), so the formatter does not break after `by`, as after the `=` of a binding (`[fmt.wrap]`): an expression that does not fit is broken inside it by the rules of `[fmt.wrap]`.
- `derive` is placed on the next line, indented one level, if it was written on the next line in the original source. If it was written on the same line and does not fit, it is moved to the next line.
- Field types of a type and trailing comments of variants are not aligned.
- The name list of an import `.{Json, decode}` has no spaces inside the braces (the form in the example of `[module.import]`).

## Strings and literals `[fmt.literal]`

- The contents of a multiline string `"""` are not changed by a single character. Indentation and trailing whitespace are part of the value, so even if the indentation of the enclosing block changes, the inner lines and the closing `"""` do not move. Only the position of the opening `"""` moves when formatting.
- Hexadecimal and binary integers and escapes are output as written. `0xff` is not normalized to `0xFF`.

## Comments `[fmt.comment]`

- A comment attaches to the preceding token if it is on the same line as that token, and to the following token if it is on its own line.
- A comment attached before a declaration, statement, arm, sequence element, operator, or closing bracket is placed in front of it, at that line's indentation.
- A comment in any other position (before `.` or `escape`, inside type arguments, and so on) is output as is before or after the token it is attached to, with a line break inserted if needed. Those positions are inside brackets or in a continuation position, so inserting a line break does not change how the code is read.
- `##` documentation comments (`[lex.comment]`) are handled the same as `#` comments.

## Markup `[fmt.markup]`

Experimental (`markup`). `emela fmt` formats `.emelx` files as `.emel` files, and markup as follows.

- The value of a run of text (`[fn.markup]`) does not change. The formatter adds no line break next to text.
- An opening tag is written on one line, or, when it does not fit, with one attribute on each line, indented one level, and its `>` or `/>` on a line of its own.
- When there is no line break among the children, they stay on the line of the tags. Otherwise, each line of them is indented one level inside the element. Blank lines among the children are removed.
- An element that has a comment inside a hole that has an expression is kept as written, and only indented.
- A hole with only comments stays at its place among the children. The first comment follows the `{`, each further one is on a line of its own, indented one level inside the hole, and the `}` is on a line of its own.
