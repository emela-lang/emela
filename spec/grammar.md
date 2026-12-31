# 17. Grammar `[grammar]`

This chapter is the first version that turns the decisions so far into EBNF. Ambiguities are found while implementing the formatter, and the grammar is finalized together with the conformance tests.

## 17.1 Notation `[grammar.notation]`

- `{ x }` is zero or more repetitions, `[ x ]` is optional, and `|` is a choice. Quoted items are terminal symbols.
- NL is a newline that acts as a statement terminator (2.5). Newlines judged to be line continuations, newlines inside `(` and `[`, and newlines inside the braces of an effect set (`uses { ... }`) are removed during lexical analysis.
- A trailing comma in a list is allowed everywhere. The rules omit it.

## 17.2 Lexical grammar `[grammar.lex]`

Tokens are split by longest match. `""""` is `"""` followed by `"`, not two empty strings `""`.

```ebnf
lower_name = ( "a".."z" | "_" ) { letter | digit | "_" }      (* excluding reserved words *)
type_name  = "A".."Z" { letter | digit }                      (* contains at least one lowercase letter *)
upper_name = "A".."Z" { "A".."Z" | digit | "_" }

dec_lit    = digit { digit | "_" }
int_lit    = dec_lit
           | "0x" hex_digit { hex_digit | "_" }
           | "0b" ( "0" | "1" ) { "0" | "1" | "_" }
float_lit  = dec_lit "." dec_lit [ ( "e" | "E" ) [ "+" | "-" ] dec_lit ]
string_lit = '"' { char | escape | "#{" expr "}" } '"'
           | '"""' NEWLINE { line } '"""'                (* multi-line; indentation rules in 2.4 *)
escape     = '\\' ( '"' | '\\' | "n" | "t" | "r" | "#" | "u{" hex_digit { hex_digit } "}" )
literal    = int_lit | float_lit | string_lit
```

- `letter` and `digit` are limited to ASCII.
- `char` is any character except `"`, `\`, and newline. `hex_digit` is `0` to `9`, `a` to `f`, and `A` to `F`.
- `1..2` reads as `dec_lit ".." dec_lit`, and `1.x` reads as `dec_lit "." lower_name`. If no digit follows the decimal point, the literal is not a floating-point number.
- `<-` is one token. A comparison with a negated operand is written with a space between `<` and `-` (`a < -1`).
- `<-` after an operand in an expression (`a<-1`, `a <- 1`) is a compile error (E1113). `<-` is written only in a statement `x <- E` and in a `for` (`[grammar.expr]`).
- In a statement `x <- R`, R that is not an effect name (`x <- 1`, `x <- LIMIT`, `x <- Int.abs(3)`) is a compile error (E1113). The diagnostic shows the comparison written with a space, `x < -R`, as a help.

## 17.3 Modules and declarations `[grammar.decl]`

```ebnf
module       = { import NL } { decl NL }

import       = "import" module_path [ "." "{" import_item { "," import_item } "}" ]
module_path  = type_name { "." type_name }
import_item  = lower_name | type_name | upper_name

decl         = { annotation NL } [ "pub" [ "opaque" ] ] item
             | impl_decl
item         = fn_decl | type_decl | enum_decl | error_decl | const_decl
             | effect_decl | handler_decl | dyn_handler_decl | layer_decl | trait_decl   (* dyn_handler_decl: experimental dyn-handler *)

annotation   = "@" lower_name [ "(" annot_arg { "," annot_arg } ")" ]
annot_arg    = lower_name | literal | lower_name ":" literal | qualified
qualified    = type_name { "." type_name } "." lower_name

fn_decl      = [ "pure" ] [ "suspend" ] "fn" lower_name [ type_params ]
               "(" [ params ] ")" [ signature ] [ block ]
signature    = [ "->" type [ "fails" error_set ] ] [ "uses" effect_set ]
params       = param { "," param }
param        = "self" | lower_name [ ":" type [ "=" expr ] ]   (* a default value: experimental default-arguments; 6.2 *)

type_params  = "[" type_param { "," type_param } "]"
type_param   = ( upper_name | type_name ) [ ":" bound { "+" bound } ]
bound        = type_ref

type_decl    = "type" type_name [ type_params ] [ "(" [ fields ] ")" ] [ "uses" effect_ref ] [ derive ]   (* a capability-bound type; 9.4 *)
enum_decl    = "enum" type_name [ type_params ] [ "uses" effect_ref ] "{" variant { sep variant } "}" [ derive ]
variant      = { annotation } type_name [ "(" ( fields | type { "," type } ) ")" ]
error_decl   = "error" type_name [ "(" [ fields ] ")" ] [ derive ]
fields       = field { "," field }
field        = { annotation } lower_name ":" type
derive       = "derive" type_ref { "," type_ref }
sep          = "," | NL

const_decl   = "const" upper_name [ ":" type ] "=" expr

effect_decl  = "effect" type_name [ type_params ] "{" { effect_member NL } "}"
             | "effect" type_name "of" type_ref [ "[" type_arg { "," type_arg } "]" ]   (* label; 8.9 *)
effect_member = op_sig | member_sig | static_member_sig | dyn_member_sig
op_sig       = [ "suspend" ] "fn" lower_name [ type_params ] "(" [ params ] ")"
               "->" type [ "fails" error_set ]     (* type_params only for built-in effects; 8.1 *)
member_sig   = [ "suspend" ] "handler" type_name "(" [ params ] ")" ":" effect_ref { "+" effect_ref }
               [ "fails" error_set ]                              (* a handler member; 8.1 *)
static_member_sig = "handler" type_name ":" effect_ref { "+" effect_ref }   (* experimental dyn-handler; [effect.dyn-handler] *)
dyn_member_sig    = [ "suspend" ] "dyn" "handler" type_name "(" [ params ] ")"
                    "->" effect_ref { "+" effect_ref } [ "fails" error_set ] (* experimental dyn-handler; [effect.dyn-handler] *)

handler_decl = "handler" type_name [ type_params ] [ "(" [ fields ] ")" ]
               ":" effect_ref { "+" effect_ref } [ "{" { handler_item NL } "}" ]
dyn_handler_decl = "dyn" "handler" type_name [ type_params ] "(" [ params ] ")"
                   "->" effect_ref { "+" effect_ref } [ "fails" error_set ] [ block ] (* experimental dyn-handler *)
effect_ref   = type_ref [ "[" type_arg { "," type_arg } "]" ]
handler_item = "init" [ "(" [ params ] ")" ] [ block ]
             | "release" block
             | "fn" lower_name "(" [ pat_param { "," pat_param } ] ")" block
             | "fn" lower_name "by" expr                           (* delegation; 8.4 *)
             | handler_decl                                      (* inner handler; 8.4 *)
             | "handler" type_name "{" { handler_item NL } "}"    (* static handler member impl; experimental dyn-handler *)
             | "dyn" "handler" type_name "(" [ pat_param { "," pat_param } ] ")" block (* dyn handler member impl; experimental dyn-handler *)

layer_decl   = "layer" type_name [ "(" [ params ] ")" ] "{" supply { sep supply } "}"
supply       = type_ref [ "." type_name ] [ "[" type_arg { "," type_arg } "]" ] [ "(" [ args ] ")" ]
             | lower_name "." type_name [ "(" [ args ] ")" ]      (* a handler member of a capability; "(" ... ")" optional for static member under experimental dyn-handler *)

trait_decl   = "trait" type_name [ ":" bound { "+" bound } ] "{" { trait_item NL } "}"
trait_item   = "fn" lower_name "(" [ params ] ")" [ signature ] [ block ]
             | derive_rule                                    (* syntax not yet decided *)

impl_decl    = "impl" type_ref [ type_params ] ":" type_ref "{" { impl_item NL } "}"
impl_item    = "fn" lower_name "(" [ impl_param { "," impl_param } ] ")" block
             | "fn" lower_name "by" expr                           (* delegation; 10.2 *)
impl_param   = "self" | pat_param
pat_param    = pattern [ ":" type ]                              (* 8.4, 10.2 *)
```

The following restrictions apply outside the grammar.

- An fn_decl without a body, and a top-level suspend fn, are allowed only when they have `@external`. A trait_item fn does not need a default implementation, and this restriction does not apply to it.
- `pure` is a contextual keyword (3.2). It is allowed only on an fn_decl that has `@external`, no body and no `suspend` (E5005, `[ext.decl]`).
- `fails` and `uses` are contextual keywords (3.2). Writing `use` in the place of `uses` is a compile error (E1404), and the diagnostic shows the rewrite.
- A `qualified` annot_arg is allowed only as the argument of `@entry`.
- `opaque` can be applied only to type and enum.
- Each parameter of init or of a layer is a lower_name with a type (8.4, 8.5).
- The type_params of a handler_decl are not allowed on an inner handler (E1213).
- The type arguments of a supply can be written only when it names a handler with type parameters; an effect with type parameters is still parsed on the right of `by` and in a named item, and is a compile error (E4306, `[effect.label]`, `[effect.with]`).
- In the type arguments of an effect or a handler, a set (`{ ... }`, `E1 | E2`) can be written only for a set type parameter of a built-in effect or built-in handler (Tasks, Spawn, Background, Generator, 8.1, 11.2).
- Whether a supply has parentheses is decided by what it names (`[effect.with]`). A layer, a handler member, a built-in handler and a handler that has an init, fields or a release have them. Any other handler, and an effect or a label on the right of `by` or in a named item, do not (E4104). Leaving out required parentheses is a compile error (E4108, or E4104 where an argument is needed). Experimental (`dyn-handler`): a `dyn handler` and a `dyn handler` member have them, and a static `handler` member does not.
- A type_decl without fields is allowed only when it has `@external` (or `@intrinsic` in the bundled sources, 3.5). One that has `@external` cannot have `uses` (E5007, `[ext.host-type]`).
- A handler_decl without a body, and an init without a block, are allowed only in a top-level handler_decl with `@intrinsic` in the bundled sources (a built-in handler, 3.5). Elsewhere the missing `{` is a syntax error (E1101). Experimental (`dyn-handler`): the same holds for a top-level `dyn_handler_decl` without a body (`[effect.dyn-handler]`).
- Experimental (`dyn-handler`). `dyn` is a contextual keyword immediately before `handler` (`[kw.contextual]`). Inside `provide { ... }`, `provide_item` accepts `fn`, `handler M { ... }`, `dyn handler M(...) { ... }` and `release block`. Inside a static `handler` member implementation `handler M { ... }`, an `init`, a `release` and an inner handler with fields or with `:` are syntax errors (E1101).
- An enum_decl has at least one variant. Never is the only type with no values.
- When `derive` follows the newline right after a type_decl, enum_decl, or error_decl, that newline is not a terminator, and the derive continues the declaration (as written in the examples in 10.5). Blank lines and comment-only lines in between are skipped (as in the line continuation check in 2.5). Because `derive` is a contextual keyword, it is not part of the lexical line continuation rules in 2.5, and it is handled only at the position of a declaration.

## 17.4 Types `[grammar.type]`

```ebnf
type       = type_ref [ "[" type_arg { "," type_arg } "]" ]
           | upper_name                                       (* type parameter *)
                                                              (* a type parameter with a type name is written as a type_ref and told apart by name resolution *)
           | "Self"
           | "(" ")"                                          (* Unit *)
           | "(" type ")"                                     (* parentheses *)
           | "(" type "," type { "," type } ")"               (* tuple *)
           | "fn" "(" [ type { "," type } ] ")" "->" type
             [ "fails" error_set ] [ "uses" effect_set ]
           | "use" effect_item { "+" effect_item }            (* the type of a capability; 8.2 *)
type_ref   = [ module_path "." ] type_name

type_arg   = type
           | "{" [ effect_item { "," effect_item } ] "}"          (* effect set; {} is the empty set *)
           | error_item "|" error_item { "|" error_item }          (* error set *)

error_set  = "{" "}" | error_item { "|" error_item }
error_item = type_ref | upper_name                            (* an error tag or a set type parameter; they can be mixed *)
effect_set = "{" [ effect_item { "," effect_item } ] "}" | effect_item
effect_item = type_ref [ "[" type_arg { "," type_arg } "]" ] | upper_name   (* an effect (type arguments allowed) or a set type parameter; they can be mixed *)
```

## 17.5 Expressions `[grammar.expr]`

```ebnf
block      = "{" { stmt NL } "}"
stmt       = binding | effect_alias | local_fn | ensure_stmt | scoped_with | expr
binding    = pattern [ ":" type ] "=" expr
effect_alias = lower_name "<-" type_ref [ "[" type_arg { "," type_arg } "]" ]
local_fn   = "fn" lower_name "(" [ params ] ")" [ signature ] block
ensure_stmt = "ensure" ( pattern "=" expr [ "where" expr ] | expr ) "instead" block   (* experimental ensure; [fn.ensure] *)
scoped_with = "scoped" "with" ( with_items | "(" with_items ")" )                     (* experimental scoped-with; [fn.block] *)

expr       = "fail" expr
           | "assert" expr
           | "for" pattern "<-" expr block
           | "break"
           | pipe_expr { ( "escape" | "match" ) "{" { arm NL } "}" }

pipe_expr  = or_expr  { "|>" or_expr }
or_expr    = and_expr { "||" and_expr }
and_expr   = cmp_expr { "&&" cmp_expr }
cmp_expr   = add_expr [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" ) add_expr ]
add_expr   = mul_expr { ( "+" | "-" ) mul_expr }
mul_expr   = unary    { ( "*" | "/" | "%" ) unary }
unary      = ( "!" | "-" ) unary
           | lambda
           | postfix
postfix    = primary { "(" [ args ] ")" | "." lower_name | "." type_name "(" [ args ] ")" | "?" [ type_ref "?" ] | "!" }   (* "." type_name: a handler member, inside an init only; 8.4. "?" and "!": experimental option-error-operators *)

primary    = literal | lower_name | upper_name | type_ref | "self" | "Self"
           | "(" ")"
           | "(" expr ")"
           | "(" expr "," expr { "," expr } ")"
           | "[" [ expr { "," expr } [ "," ".." expr ] ] "]"
           | block | if_expr | with_expr | loop_expr
           | provide_expr                                             (* experimental dyn-handler; [effect.dyn-handler] *)

provide_expr = "provide" "{" { provide_item NL } "}"
provide_item = "fn" lower_name "(" [ pat_param { "," pat_param } ] ")" block
             | "fn" lower_name "by" expr
             | "handler" type_name "{" { handler_item NL } "}"
             | "dyn" "handler" type_name "(" [ pat_param { "," pat_param } ] ")" block
             | "release" block

args       = arg { "," arg } [ "," ".." expr ]
           | ".." expr
arg        = expr | lower_name ":" [ expr ]

if_expr    = "if" expr block [ "else" ( block | if_expr ) ]
arm        = pattern [ "where" expr ] "->" expr
with_expr  = "with" ( with_items | "(" with_items ")" ) block
with_items = with_item { "," with_item }
loop_expr  = "loop" lower_name "(" [ loop_param { "," loop_param } ] ")" [ signature ] block   (* 6.8 *)
loop_param = lower_name ":" [ expr ]
with_item  = [ lower_name "=" ] supply
           | type_ref [ "[" type_arg { "," type_arg } "]" ] "by" source   (* 8.9 *)
source     = supply | cap_path
cap_path   = ( lower_name | "self" ) { "." lower_name }
lambda     = ( "||" | "|" [ lambda_param { "," lambda_param } ] "|" ) expr
lambda_param = pattern [ ":" type ]
```

- The body of a lambda is an `expr`, so it extends as far to the right as possible. A lambda is never followed by anything in the same expression; to call it or apply an operator to it, it is enclosed in parentheses.
- A statement that starts with `fn` followed by a lower_name is a local_fn (6.9). `fn` followed by `(` in an expression is a compile error (E1405).
- Type parameters, attributes, `pub` and `suspend` on a local_fn are a compile error (E1213 for type parameters, E1212 for the rest).
- Each element in the parentheses of a loop_expr is a name followed by `:`. Any other element is a syntax error (E1101): `loop go(0)` and `loop go(i)` cannot be written.
- In a with_expr, at least one with_item is required in both forms (`with () { ... }` is a syntax error, E1101). A trailing comma is allowed in both forms (`[grammar.notation]`), and line breaks inside `with (...)` are removed by rule 2 of `[lex.continuation]`.
- A doc comment can come before a local_fn on its own lines (2.2).
- Inside the parameter list of a lambda, a `|` at bracket depth zero closes the list, and the `error_set` of a function type there has one item. Two or more items are written inside parentheses (`"(" type ")"`).
- `||` in operand position is a lambda without parameters; after an operand it is the operator of `or_expr`.

- When the last statement of a block is an expression, its value is the value of the block. When the last statement is a binding, the value of the block is `()`. The last statement cannot be a local_fn (E1214).
- Whether a statement is a binding or an expression is decided by whether a sequence that reads as a pattern is immediately followed by `=` or `:`.
- Experimental (`ensure`). A statement that starts with `ensure` is an ensure_stmt (`ensure` and `instead` are reserved words, `[kw.reserved]`). It has the pattern form when a sequence that reads as a pattern follows `ensure` and is immediately followed by `=` or `:`, as a binding is told from an expression; otherwise it has the Bool form. A type annotation on its pattern cannot be written: a `:` there is a syntax error (E1101, expected `=`). A left side that does not read as a pattern (`ensure a + b = 1 instead { .. }`) is E1111, as for a binding. A line that starts with `where` does not continue the previous line (`[lex.continuation]`), so a long pattern form is split inside brackets.
- Experimental (`scoped-with`). A statement is a scoped_with when it starts with the lower_name `scoped` directly followed by `with` on the same line. `scoped` is an identifier everywhere else. A scoped_with cannot be the last statement of its block (E1117).
- An effect_alias is a statement (8.2). Whether a statement is an effect_alias is decided by whether a lower_name is immediately followed by `<-`.
- `use E` is a type (`[grammar.type]`), not an expression. Written as an expression, also with `.` or `(` directly after it, it is a compile error (E4410, `[effect.use]`).
- In an argument list, a positional argument cannot follow a named argument.
- Writing the guard of an arm after `if` instead of `where` is a compile error (E1406).
- Experimental (`option-error-operators`). Two `?` MUST NOT be adjacent, whether each is a postfix `?` or a `?` of `?T?` (E1118). Whitespace or a parenthesis separates them: `e?A? ?B?`, `e? ?`, `(e?A?)?B?`.
- In an item `X by S` (`[effect.label]`), X is an effect or a label, and the source S is a supply or a cap_path. A cap_path names a capability: a variable, `self`, or a field reached from one of them. The type arguments on the right of `by` can be written when it names a handler with type parameters (`Hits by Memory[Int](initial: 0)`). An effect with type arguments is still parsed on either side of `by`, and is a compile error (E4109 on the left, E4306 on the right, `[effect.label]`). Parentheses can be written only when it names a handler or opens a handler member (`Source by Files.Open(p)`, `[effect.label]`; experimental `dyn-handler`: also a `dyn handler` or a `dyn handler` member, and not a static `handler` member, `[effect.dyn-handler]`), and which of these have them is decided as for an item of a with (`[effect.with]`). Experimental (`dyn-handler`): in a `dyn handler` or static `handler`, `self` has no fields, so `cap_path` is `lower_name { "." lower_name } | "self"`.
- `Self` as an expression is the value of a handler, and can be written only inside the init of a handler, called with its fields or alone (8.4).
- A trailing `..expr` in an argument list is a record update of a constructor (5.3). Writing it in a function call is a compile error (E2111). Writing an argument after `..` is a compile error (E1104).
- A `..expr` in a list literal can appear only once, at the end. `[x, y, ..rest]` is the list `rest` with `x` and `y` added in front. What follows `..` is not limited to a name and can be any expression (`[x, ..List.tail(xs)]`). `[..rest]` with no elements, and `..` in the middle or more than once (`[..a, ..b]`), cannot be written.

## 17.6 Patterns `[grammar.pattern]`

```ebnf
pattern  = "_"
         | lower_name
         | literal
         | "-" ( int_lit | float_lit )      (* negative number; patterns only (6.5) *)
         | upper_name
         | type_ref [ "(" pat_args ")" ]
         | "(" ")"
         | "(" pattern "," pattern { "," pattern } ")"
         | "[" "]"
         | "[" pattern { "," pattern } [ "," ".." [ lower_name ] ] "]"

pat_args = ".."
         | pat_arg { "," pat_arg } [ "," ".." ]
pat_arg  = pattern | lower_name ":" [ pattern ]
```

## 17.7 Markup `[grammar.markup]`

Experimental (`markup`). In a `.emelx` file, `primary` has the alternative `markup` (`[fn.markup]`).

```ebnf
markup    = "<" lower_name { attribute } "/>"
          | "<" lower_name { attribute } ">" { child } "</" lower_name ">"
          | "<" ">" { child } "</" ">"
attribute = lower_name [ "=" ( string | hole ) ]
child     = text_run | hole | markup
text_run  = text_part { text_part }
text_part = markup_text | "#{" expr "}" | comment_hole
hole      = "{" expr "}"
comment_hole = "{" comment { comment } "}"
```

- A `<` begins markup when a letter, `_` or `>` follows it directly and the token before it cannot end an operand, or is a line break that ends a statement. Otherwise it is the operator of `cmp_expr`.
- `markup_text` is a longest sequence of characters without `<`, `>`, `{`, `}` and `#{`. It includes line breaks. A `>`, a `}` or a `<` that begins no tag among the children is E1501.
- A `comment_hole` has one or more comments (`[lex.comment]`) and no token between its braces. `{}` without a comment is E1102. The hole of an attribute has an expression.
- In a tag, white space and line breaks separate tokens and have no other meaning (rule 2 of `[lex.continuation]`). A comment cannot be written there.
