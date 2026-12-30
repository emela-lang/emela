; Capture names follow nvim-treesitter. A later pattern overrides an earlier one, so general
; patterns come first. `editors/zed/sync-queries.sh` derives the Zed copy from this file.

; Names

(identifier) @variable

(constant_identifier) @constant

; A type name in an expression is a constructor (`None`, `NotFound(id:)`); in a type it is a
; type (below).
(_
  (type_identifier) @constructor)

((type_identifier) @boolean
  (#any-of? @boolean "True" "False"))

(type_reference
  name: (type_identifier) @type)

(type_reference
  module: (type_identifier) @module)

(type_variable
  (constant_identifier) @type)

(type_parameter
  name: (_) @type)

(self_type) @type.builtin

(self) @variable.builtin

(wildcard) @variable.builtin

; `List.map`, `Http.Client.get`: the type names on the left of `.` are modules.
(field_expression
  value: (type_identifier) @module)

(field_expression
  value: (field_expression
    field: (type_identifier) @module))

(module_path
  (type_identifier) @module)

(import_list
  (type_identifier) @type)

(import_list
  (identifier) @function)

; Declarations

(type_declaration
  name: (type_identifier) @type.definition)

(enum_declaration
  name: (type_identifier) @type.definition)

(error_declaration
  name: (type_identifier) @type.definition)

(effect_declaration
  name: (type_identifier) @type.definition)

(handler_declaration
  name: (type_identifier) @type.definition)

(handler_member
  name: (type_identifier) @type.definition)

(with_item
  name: (identifier) @variable)

(member_supply
  member: (type_identifier) @type)

(layer_declaration
  name: (type_identifier) @type.definition)

(trait_declaration
  name: (type_identifier) @type.definition)

(variant
  name: (type_identifier) @constructor)

(const_declaration
  name: (constant_identifier) @constant)

(function_declaration
  name: (identifier) @function)

(local_function
  name: (identifier) @function)

(loop_expression
  name: (identifier) @function)

(loop_parameters
  (named_argument
    name: (identifier) @variable.parameter))

(operation
  name: (identifier) @function)

(parameter
  name: (identifier) @variable.parameter)

(lambda_parameter
  pattern: (identifier) @variable.parameter)

(pattern_parameter
  pattern: (identifier) @variable.parameter)

(field
  name: (identifier) @variable.member)

; Expressions

(field_expression
  field: (identifier) @variable.member)

(named_argument
  name: (identifier) @variable.member)

(field_pattern
  name: (identifier) @variable.member)

(call_expression
  function: (identifier) @function.call)

(call_expression
  function: (field_expression
    field: (identifier) @function.method.call))

(call_expression
  function: (type_identifier) @constructor)

(call_expression
  function: (field_expression
    field: (type_identifier) @constructor))

; `xs |> List.reverse`, `x |> dbg`
(binary_expression
  operator: "|>"
  right: (identifier) @function.call)

(binary_expression
  operator: "|>"
  right: (field_expression
    field: (identifier) @function.method.call))

(variant_pattern
  variant: (type_reference
    name: (type_identifier) @constructor))

(match_arm
  pattern: (type_reference
    name: (type_identifier) @constructor))

(annotation
  "@" @attribute
  name: (identifier) @attribute)

(annotation_path
  module: (type_identifier) @module
  name: (identifier) @function)

; Literals

(integer) @number

(float) @number.float

(negative_literal
  "-" @number)

(string) @string

(escape_sequence) @string.escape

(comment) @comment @spell

((comment) @comment.documentation
  (#match? @comment.documentation "^##"))

; Keywords

"fn" @keyword.function

[
  "type"
  "enum"
  "error"
  "trait"
  "effect"
  "handler"
  "layer"
] @keyword.type

[
  "const"
  "impl"
  "use"
  "scoped"
  "with"
  "assert"
  "fails"
  "uses"
  "derive"
  "of"
  "by"
  "init"
  "release"
  "provide"
] @keyword

[
  "pub"
  "opaque"
  "suspend"
  "pure"
  "dyn"
] @keyword.modifier

"import" @keyword.import

"loop" @keyword.repeat
"for" @keyword.repeat
(break_expression) @keyword.repeat

[
  "if"
  "else"
  "match"
  "where"
  "ensure"
  "instead"
] @keyword.conditional

[
  "fail"
  "escape"
] @keyword.exception

; Operators and punctuation

[
  "|>"
  "||"
  "&&"
  "=="
  "!="
  "<"
  "<="
  "<-"
  ">"
  ">="
  "+"
  "-"
  "*"
  "/"
  "%"
  "!"
  "?"
  "="
  "->"
  "|"
  ".."
] @operator

[
  "."
  ","
  ":"
] @punctuation.delimiter

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

; The bars around the parameters of a lambda (`|x|`, `||`) are brackets, not operators.
(lambda_parameters
  [
    "|"
    "||"
  ] @punctuation.bracket)

(interpolation
  [
    "#{"
    "}"
  ] @punctuation.special)

; Markup of `.emelx` files

(tag_name) @tag

(attribute_name) @tag.attribute

(opening_tag
  [
    "<"
    ">"
  ] @tag.delimiter)

(self_closing_tag
  [
    "<"
    "/>"
  ] @tag.delimiter)

(closing_tag
  [
    "</"
    ">"
  ] @tag.delimiter)

(markup_hole
  [
    "{"
    "}"
  ] @punctuation.special)
