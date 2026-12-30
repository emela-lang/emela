/**
 * @file Tree-sitter grammar for Emela
 * @license Apache-2.0
 *
 * Follows `spec/grammar.md` ([grammar]). Where the specification decides something in the
 * lexer (line continuation, [lex.continuation]), the external scanner in `src/scanner.c`
 * decides it the same way.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PREC = {
  pipe: 1,
  or: 2,
  and: 3,
  compare: 4,
  add: 5,
  multiply: 6,
  unary: 7,
  postfix: 8,
};

// The reserved words of [kw.reserved] that have syntax, with those of the experimental features:
// the grammar does not know which features are enabled. `as` and the other words of [kw.future]
// have none, so the grammar has no token for them. `Self` is not here: see `typeName`. `provide`
// of the feature `dyn-handler`, which is a name without it, is read as both (`provide_expression`,
// `_name`), and so is `scoped`, which is a keyword only before `with` (`scoped_with_statement`).
const RESERVED = [
  'fn', 'type', 'enum', 'error', 'const', 'trait', 'impl', 'effect', 'handler', 'layer', 'import',
  'pub', 'opaque', 'suspend',
  'if', 'else', 'match', 'where', 'fail', 'escape', 'use', 'with', 'assert', 'loop',
  'self', 'for', 'break', 'ensure', 'instead',
];

module.exports = grammar({
  name: 'emela',

  externals: $ => [
    // A newline that ends a statement, a declaration or an item ([lex.continuation]).
    $._newline,
    $._string_content,
    $._multiline_string_content,
    '#{',
    // Never produced. They are valid only where a newline followed by the old clause `use`
    // (E1404, read as a uses clause), or by `derive` ([grammar.decl]), continues the line, and
    // tell the scanner so. Rule 4 (`fails` and `uses`) needs no state.
    $._signature_continues,
    $._derive_continues,
    // A run of text among the children of markup ([grammar.markup]).
    $.markup_text,
    // Never produced. It comes after `Self` where a type name is written (`typeName`).
    $.unreserved_type_name,
    // Valid in every state only during error recovery.
    $._error_sentinel,
  ],

  extras: $ => [/[ \t\r\n]/, $.comment],

  word: $ => $.identifier,

  reserved: {
    global: _ => RESERVED,
  },

  conflicts: $ => [
    // `import A.B.{...}`: the token after `.` tells whether the path goes on.
    [$.module_path],
    // `if provide { ... }`: a condition, unless a block of items follows.
    [$.provide_expression, $._name],
  ],

  supertypes: $ => [$._expression, $._pattern, $._type, $._declaration],

  rules: {
    source_file: $ => optional(seq(
      $._top_level_item,
      repeat(seq($._newline, $._top_level_item)),
      optional($._newline),
    )),

    _top_level_item: $ => choice($.import, $._declaration),

    comment: _ => token(/#[^\r\n]*/),

    // Names ([lex.name]).

    identifier: _ => /[a-z_][A-Za-z0-9_]*/,
    type_identifier: _ => /[A-Z][A-Z0-9]*[a-z][A-Za-z0-9]*/,
    constant_identifier: _ => /[A-Z][A-Z0-9_]*/,

    // `type_name` of the specification, without a field and in each field that has one. They are
    // rules, because the parser inserts a missing token only at the end of one.
    _type_name: $ => typeName($),
    _type_name_as_name: $ => typeName($, 'name'),
    _type_name_as_module: $ => typeName($, 'module'),
    _type_name_as_member: $ => typeName($, 'member'),
    _type_name_as_field: $ => typeName($, 'field'),

    // Modules and declarations ([grammar.decl]).

    import: $ => seq(
      'import',
      field('module', $.module_path),
      optional(seq('.', $.import_list)),
    ),

    module_path: $ => seq(
      $._type_name,
      repeat(seq('.', $._type_name)),
    ),

    import_list: $ => seq(
      '{',
      commaSep(choice($.identifier, $._type_name, $.constant_identifier)),
      '}',
    ),

    _declaration: $ => choice(
      $.function_declaration,
      $.type_declaration,
      $.enum_declaration,
      $.error_declaration,
      $.const_declaration,
      $.effect_declaration,
      $.handler_declaration,
      $.layer_declaration,
      $.trait_declaration,
      $.impl_declaration,
    ),

    annotation: $ => seq(
      '@',
      field('name', $.identifier),
      optional(seq('(', commaSep($.annotation_argument), ')')),
    ),

    annotation_argument: $ => choice(
      $.identifier,
      $._literal,
      seq(field('name', $.identifier), ':', field('value', $._literal)),
      $.annotation_path,
    ),

    // `@entry(Http.serve)`: the qualified name of a function.
    annotation_path: $ => seq(
      repeat1(seq($._type_name_as_module, '.')),
      field('name', $.identifier),
    ),

    _modifiers: $ => seq(
      repeat1(choice(field('annotation', $.annotation), $.visibility)),
    ),

    visibility: _ => seq('pub', optional('opaque')),

    // `pure` is a keyword only here ([kw.contextual]). Only an external function can have it, and
    // not with `suspend` (E5005 in the compiler).
    function_declaration: $ => seq(
      optional($._modifiers),
      optional('pure'),
      $._function_head,
      optional(field('body', $.block)),
    ),

    _function_head: $ => seq(
      optional('suspend'),
      'fn',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq(optional($._signature_continues), '->', field('return_type', $._type))),
      optional(seq(optional($._signature_continues), $.fails_clause)),
      optional(seq(optional($._signature_continues), $.uses_clause)),
    ),

    parameters: $ => seq('(', commaSep($.parameter), ')'),

    // A function of an impl or a handler, whose parameters are patterns with optional types
    // ([fn.decl], [trait.impl], [effect.handler]).
    _implementation_function: $ => seq(
      optional('suspend'),
      'fn',
      field('name', $.identifier),
      choice(
        seq(
          field('parameters', alias($._pattern_parameters, $.parameters)),
          optional(field('body', $.block)),
        ),
        // `by` is a keyword here ([kw.contextual]).
        seq('by', field('delegate', $._expression)),
      ),
    ),

    _pattern_parameters: $ => seq('(', commaSep($.pattern_parameter), ')'),

    // `impl_param = "self" | pat_param` ([grammar.decl]): no type after `self`.
    pattern_parameter: $ => choice(
      field('pattern', $.self),
      seq(
        field('pattern', $._pattern),
        optional(seq(':', field('type', $._type))),
      ),
    ),

    parameter: $ => choice(
      $.self,
      seq(
        field('name', $.identifier),
        optional(seq(':', field('type', $._type))),
        // Experimental `default-arguments` ([fn.args]).
        optional(seq('=', field('default', $._expression))),
      ),
    ),

    type_parameters: $ => seq('[', commaSep1($.type_parameter), ']'),

    type_parameter: $ => seq(
      choice(field('name', $.constant_identifier), $._type_name_as_name),
      optional(seq(':', $._bounds)),
    ),

    _bounds: $ => seq($.type_reference, repeat(seq('+', $.type_reference))),

    type_declaration: $ => seq(
      optional($._modifiers),
      'type',
      $._type_name_as_name,
      optional(field('type_parameters', $.type_parameters)),
      optional(field('fields', $.field_list)),
      optional($.bound_clause),
      optional($._derive),
    ),

    enum_declaration: $ => seq(
      optional($._modifiers),
      'enum',
      $._type_name_as_name,
      optional(field('type_parameters', $.type_parameters)),
      optional($.bound_clause),
      field('body', $.variant_list),
      optional($._derive),
    ),

    variant_list: $ => seq(
      '{',
      optional(seq(
        $.variant,
        repeat(seq(choice(',', $._newline), $.variant)),
        optional(choice(',', $._newline)),
      )),
      '}',
    ),

    variant: $ => seq(
      repeat($.annotation),
      $._type_name_as_name,
      optional(field('fields', choice($.field_list, $.tuple_field_list))),
    ),

    tuple_field_list: $ => seq('(', commaSep1($._type), ')'),

    error_declaration: $ => seq(
      optional($._modifiers),
      'error',
      $._type_name_as_name,
      optional(field('fields', $.field_list)),
      optional($._derive),
    ),

    field_list: $ => seq('(', commaSep($.field), ')'),

    field: $ => seq(
      repeat($.annotation),
      field('name', $.identifier),
      ':',
      field('type', $._type),
    ),

    // A capability-bound type (9.4).
    bound_clause: $ => seq(
      'uses',
      field('effect', choice($.type_reference, $.generic_type)),
    ),

    _derive: $ => seq(optional($._derive_continues), $.derive_clause),

    derive_clause: $ => seq('derive', commaSep1($.type_reference)),

    const_declaration: $ => seq(
      optional($._modifiers),
      'const',
      field('name', $.constant_identifier),
      optional(seq(':', field('type', $._type))),
      '=',
      field('value', $._expression),
    ),

    effect_declaration: $ => seq(
      optional($._modifiers),
      'effect',
      $._type_name_as_name,
      choice(
        seq(
          optional(field('type_parameters', $.type_parameters)),
          field('body', alias($._operation_list, $.declaration_list)),
        ),
        $.effect_label,
      ),
    ),

    // A label (8.9).
    effect_label: $ => seq(
      'of',
      field('effect', $.type_reference),
      optional(field('type_arguments', $.type_arguments)),
    ),

    _operation_list: $ => itemList($, choice($.operation, $.handler_member)),

    operation: $ => seq(repeat($.annotation), $._function_head),

    // A handler member of an effect ([effect.decl]).
    // Experimental `dyn-handler` ([effect.dyn-handler]): one without parameters, and `dyn handler`,
    // whose effects follow `->`. `dyn` is a keyword only before `handler` ([kw.contextual]).
    handler_member: $ => seq(
      repeat($.annotation),
      optional('suspend'),
      choice(
        seq(
          'handler',
          $._type_name_as_name,
          optional(field('parameters', $.parameters)),
          ':',
        ),
        seq(
          'dyn',
          'handler',
          $._type_name_as_name,
          field('parameters', $.parameters),
          '->',
        ),
      ),
      $._handler_effects,
      optional(seq(optional($._signature_continues), $.fails_clause)),
    ),

    // The effects of a handler, joined by `+` (`[grammar.decl]`).
    _handler_effects: $ => sep1Plus(seq(
      field('effect', $.type_reference),
      optional(field('type_arguments', $.type_arguments)),
    )),

    handler_declaration: $ => seq(
      optional($._modifiers),
      choice($._plain_handler, $._dyn_handler),
    ),

    _plain_handler: $ => seq(
      'handler',
      $._type_name_as_name,
      optional(field('type_parameters', $.type_parameters)),
      optional(field('fields', $.field_list)),
      ':',
      $._handler_effects,
      // A built-in (`@intrinsic`) handler has no body ([grammar.decl]).
      optional(field('body', alias($._handler_item_list, $.declaration_list))),
    ),

    // `dyn handler Tagged(name: String) -> Logger fails E { ... }` ([effect.dyn-handler]).
    _dyn_handler: $ => seq(
      'dyn',
      'handler',
      $._type_name_as_name,
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      '->',
      $._handler_effects,
      optional(seq(optional($._signature_continues), $.fails_clause)),
      // A built-in (`@intrinsic`) one has no body.
      optional(field('body', $.block)),
    ),

    // The implementation of a handler member. That of a `handler M: E` has no effects, and that of
    // a `dyn handler` the names of its parameters only ([effect.dyn-handler]).
    _inner_handler: $ => choice(
      $._plain_handler,
      seq(
        'handler',
        $._type_name_as_name,
        field('body', alias($._handler_item_list, $.declaration_list)),
      ),
      seq(
        optional('suspend'),
        'dyn',
        'handler',
        $._type_name_as_name,
        field('parameters', alias($._pattern_parameters, $.parameters)),
        field('body', $.block),
      ),
    ),

    _handler_item_list: $ => itemList($, choice(
      $.handler_init,
      $.handler_release,
      alias($._implementation_function, $.function_declaration),
      // An inner handler, which implements a handler member ([effect.handler]).
      alias($._inner_handler, $.handler_declaration),
    )),

    handler_init: $ => seq(
      'init',
      optional(field('parameters', $.parameters)),
      // An init without a block only declares the parameters of a built-in handler.
      optional(field('body', $.block)),
    ),

    handler_release: $ => seq('release', field('body', $.block)),

    layer_declaration: $ => seq(
      optional($._modifiers),
      'layer',
      $._type_name_as_name,
      optional(field('parameters', $.parameters)),
      field('body', $.supply_list),
    ),

    supply_list: $ => seq(
      '{',
      optional(seq(
        choice($.supply, $.member_supply),
        repeat(seq(choice(',', $._newline), choice($.supply, $.member_supply))),
        optional(choice(',', $._newline)),
      )),
      '}',
    ),

    supply: $ => seq(
      field('handler', $.type_reference),
      optional(field('type_arguments', $.type_arguments)),
      optional(field('arguments', $.arguments)),
    ),

    // A handler member of a capability ([effect.with]).
    member_supply: $ => seq(
      field('capability', $.identifier),
      '.',
      $._type_name_as_member,
      field('arguments', $.arguments),
    ),

    trait_declaration: $ => seq(
      optional($._modifiers),
      'trait',
      $._type_name_as_name,
      optional(seq(':', $._bounds)),
      field('body', alias($._method_list, $.declaration_list)),
    ),

    impl_declaration: $ => seq(
      'impl',
      field('type', $.type_reference),
      optional(field('type_parameters', $.type_parameters)),
      ':',
      field('trait', $.type_reference),
      field('body', alias($._implementation_list, $.declaration_list)),
    ),

    _method_list: $ => itemList($, $.function_declaration),

    _implementation_list: $ => itemList($, alias($._implementation_function, $.function_declaration)),

    // Types ([grammar.type]).

    _type: $ => choice(
      $.type_reference,
      $.generic_type,
      $.type_variable,
      $.self_type,
      $.unit_type,
      $.parenthesized_type,
      $.tuple_type,
      $.function_type,
      $.capability_type,
    ),

    type_reference: $ => prec.right(seq(
      repeat(seq($._type_name_as_module, '.')),
      $._type_name_as_name,
    )),

    generic_type: $ => seq(
      field('type', $.type_reference),
      field('type_arguments', $.type_arguments),
    ),

    type_arguments: $ => seq('[', commaSep1($._type_argument), ']'),

    _type_argument: $ => choice($._type, $.effect_set, $.error_set),

    type_variable: $ => $.constant_identifier,

    self_type: _ => 'Self',

    unit_type: _ => seq('(', ')'),

    parenthesized_type: $ => seq('(', $._type, ')'),

    tuple_type: $ => seq('(', $._type, repeat1(seq(',', $._type)), optional(','), ')'),

    function_type: $ => prec.right(seq(
      'fn',
      field('parameters', alias($._parameter_types, $.parameter_types)),
      '->',
      field('return_type', $._type),
      optional($.fails_clause),
      optional($.uses_clause),
    )),

    _parameter_types: $ => seq('(', commaSep($._type), ')'),

    // The type of a capability, `use Db` `use State[Int]` ([effect.use]).
    // `use E1 + ... + En` (`[grammar.type]`).
    capability_type: $ => seq('use', sep1Plus(field('effect', $._effect_item))),

    fails_clause: $ => seq('fails', $._error_set),

    // The old clause `use` (E1404) is read as a uses clause too, as the compiler does.
    uses_clause: $ => seq(choice('uses', 'use'), $._effect_set),

    _error_set: $ => choice(
      alias(seq('{', '}'), $.error_set),
      $._error_item,
      $.error_set,
    ),

    error_set: $ => seq($._error_item, repeat1(seq('|', $._error_item))),

    _error_item: $ => choice($.type_reference, $.type_variable),

    _effect_set: $ => choice($.effect_set, $._effect_item),

    effect_set: $ => seq('{', commaSep($._effect_item), '}'),

    _effect_item: $ => choice($.type_reference, $.generic_type, $.type_variable),

    // Expressions ([grammar.expr]).

    block: $ => seq(
      '{',
      optional(seq(
        $._statement,
        repeat(seq($._newline, $._statement)),
        optional($._newline),
      )),
      '}',
    ),

    _statement: $ => choice(
      $.binding,
      $.effect_alias,
      $.local_function,
      $.ensure_statement,
      $.scoped_with_statement,
      $._expression,
    ),

    // An `identifier` where a statement or an expression may start. The grammar does not know
    // which features are enabled, and without the feature `dyn-handler` `provide` is a name.
    // `scoped` is a name except before `with` on the same line ([kw.contextual]).
    _name: $ => choice(
      $.identifier,
      alias('provide', $.identifier),
      alias('scoped', $.identifier),
    ),

    // `provide { fn now() { at }⏎ release { () } }` (Experimental `dyn-handler`,
    // [effect.dyn-handler]).
    provide_expression: $ => seq(
      'provide',
      field('body', alias($._handler_item_list, $.declaration_list)),
    ),

    // `ensure c instead { ... }` and `ensure P = v where g instead { ... }` (Experimental
    // `ensure`, [fn.ensure]). The left side of `=` is read as in a binding.
    ensure_statement: $ => seq(
      'ensure',
      choice(
        field('condition', $._expression),
        seq(
          field('pattern', $._expression),
          '=',
          field('value', $._expression),
          optional(seq('where', field('guard', $._expression))),
        ),
      ),
      'instead',
      field('alternative', $.block),
    ),

    // `scoped with hits = State(0), ConsoleLogger` (Experimental `scoped-with`, [fn.block]): a with
    // whose body is the statements after it in its block.
    scoped_with_statement: $ => seq('scoped', $._with_head),

    // `log <- Logger` ([effect.use]). `<-` is one token ([grammar.lex]).
    effect_alias: $ => seq(
      field('name', $._name),
      '<-',
      field('effect', $.type_reference),
      optional(field('type_arguments', $.type_arguments)),
    ),

    // `fn name(x: Int) -> T { ... }` as a statement of a block ([fn.local]). Type parameters,
    // attributes, `pub` and `suspend` are E1212 and E1213 in the compiler; the head of a top-level fn is
    // read here so that they still highlight.
    local_function: $ => seq(
      optional($._modifiers),
      $._function_head,
      field('body', $.block),
    ),

    // The left side is read as an expression and checked as a pattern later, as the compiler
    // does.
    binding: $ => seq(
      field('pattern', $._expression),
      optional(seq(':', field('type', $._type))),
      '=',
      field('value', $._expression),
    ),

    _expression: $ => choice(
      $.fail_expression,
      $.assert_expression,
      $.match_expression,
      $.escape_expression,
      $.binary_expression,
      $.unary_expression,
      $.call_expression,
      $.field_expression,
      $.divert_expression,
      $.rejoin_expression,
      $.lambda,
      $._primary_expression,
    ),

    fail_expression: $ => prec.right(-1, seq('fail', $._expression)),

    assert_expression: $ => prec.right(-1, seq('assert', $._expression)),

    match_expression: $ => prec.left(0, seq(
      field('value', $._expression),
      'match',
      field('body', $.match_arms),
    )),

    escape_expression: $ => prec.left(0, seq(
      field('value', $._expression),
      'escape',
      field('body', $.match_arms),
    )),

    match_arms: $ => seq(
      '{',
      optional(seq(
        $.match_arm,
        repeat(seq($._newline, $.match_arm)),
        optional($._newline),
      )),
      '}',
    ),

    match_arm: $ => seq(
      field('pattern', $._pattern),
      // A guard written after `if` (E1406) is read as a guard too, as the compiler does.
      optional(seq(choice('where', 'if'), field('guard', $._expression))),
      '->',
      field('value', $._expression),
    ),

    binary_expression: $ => {
      const table = [
        [PREC.pipe, '|>'],
        [PREC.or, '||'],
        [PREC.and, '&&'],
        [PREC.compare, choice('==', '!=', '<', '<=', '>', '>=')],
        [PREC.add, choice('+', '-')],
        [PREC.multiply, choice('*', '/', '%')],
      ];
      return choice(...table.map(([p, operator]) => prec.left(/** @type {number} */ (p), seq(
        field('left', $._expression),
        field('operator', operator),
        field('right', $._expression),
      ))));
    },

    unary_expression: $ => prec(PREC.unary, seq(
      field('operator', choice('!', '-')),
      field('operand', $._expression),
    )),

    call_expression: $ => prec(PREC.postfix, seq(
      field('function', $._expression),
      field('arguments', $.arguments),
    )),

    field_expression: $ => prec(PREC.postfix, seq(
      field('value', $._expression),
      '.',
      choice(field('field', $.identifier), $._type_name_as_field),
    )),

    // Postfix `!` and `?` / `?T?` (Experimental `option-error-operators`, [grammar.expr]). A line
    // break never precedes them: the scanner does not continue a line that starts with `!` or `?`
    // ([lex.continuation]).
    divert_expression: $ => prec(PREC.postfix, seq(
      field('value', $._expression),
      field('operator', '!'),
    )),

    rejoin_expression: $ => prec.right(PREC.postfix, seq(
      field('value', $._expression),
      field('operator', '?'),
      optional(seq(
        field('error', choice($.type_reference, $.constant_identifier)),
        '?',
      )),
    )),

    arguments: $ => seq(
      '(',
      commaSep(choice($._expression, $.named_argument, $.spread)),
      ')',
    ),

    named_argument: $ => seq(
      field('name', $._name),
      ':',
      optional(field('value', $._expression)),
    ),

    spread: $ => prec.right(seq('..', optional($._expression))),

    _primary_expression: $ => choice(
      $._literal,
      $._name,
      $.constant_identifier,
      $.type_identifier,
      // `Self(n:)` in the init of a handler ([grammar.expr]).
      alias('Self', $.type_identifier),
      $.self,
      $.wildcard,
      $.unit,
      $.parenthesized_expression,
      $.tuple_expression,
      $.list_expression,
      $.block,
      $.if_expression,
      $.with_expression,
      $.provide_expression,
      $.loop_expression,
      $.for_expression,
      $.break_expression,
      $.markup_element,
    ),

    self: _ => 'self',

    wildcard: _ => '_',

    unit: _ => seq('(', ')'),

    parenthesized_expression: $ => seq('(', $._expression, ')'),

    tuple_expression: $ => seq(
      '(',
      $._expression,
      repeat1(seq(',', $._expression)),
      optional(','),
      ')',
    ),

    list_expression: $ => seq('[', commaSep(choice($._expression, $.spread)), ']'),

    if_expression: $ => prec.right(seq(
      'if',
      field('condition', $._expression),
      field('consequence', $.block),
      optional(seq('else', field('alternative', choice($.block, $.if_expression)))),
    )),

    // The item list may be enclosed in parentheses, where line breaks continue the list
    // ([effect.with]). A trailing comma is allowed in both forms.
    with_expression: $ => seq($._with_head, field('body', $.block)),

    _with_head: $ => seq(
      'with',
      choice(commaSep1($.with_item), seq('(', commaSep1($.with_item), ')')),
    ),

    // `loop go(i: 0, acc:) -> T { ... }` ([fn.loop]). The parentheses hold named arguments: the
    // parameters with their initial values.
    loop_expression: $ => seq(
      'loop',
      field('name', $.identifier),
      field('parameters', $.loop_parameters),
      optional(seq('->', field('return_type', $._type))),
      optional($.fails_clause),
      optional($.uses_clause),
      field('body', $.block),
    ),

    // `for x <- items(url) { ... }` ([fn.loop]).
    for_expression: $ => seq(
      'for',
      field('pattern', $._pattern),
      '<-',
      field('value', $._expression),
      field('body', $.block),
    ),

    break_expression: _ => 'break',

    loop_parameters: $ => seq('(', commaSep($.named_argument), ')'),

    // `src = Files.Open(path)`, `f = fs.Open(path)` ([effect.with]), or an effect or a label with
    // its source, `Source by Files.Open(path)`, `Source by fs.Open(path)`, `Log by self.log`
    // ([effect.label]).
    with_item: $ => choice(
      seq(
        optional(seq(field('name', $.identifier), '=')),
        choice($.supply, $.member_supply),
      ),
      seq(
        field('effect', $.type_reference),
        optional(field('type_arguments', $.type_arguments)),
        'by',
        field('source', choice($.supply, $.member_supply, $._capability_path)),
      ),
    ),

    // A capability: a variable, `self`, or a path of fields that starts with one.
    _capability_path: $ => choice(
      $.identifier,
      $.self,
      alias($.capability_field, $.field_expression),
    ),

    capability_field: $ => seq(
      field('value', choice($.identifier, $.self, alias($.capability_field, $.field_expression))),
      '.',
      field('field', $.identifier),
    ),

    // `|x| e`, `|a, b| e` and `|| e` ([grammar.expr]). The body is an expression and takes
    // everything to its right, so the lambda binds looser than every operator.
    lambda: $ => prec.right(-1, seq(
      field('parameters', $.lambda_parameters),
      field('body', $._expression),
    )),

    lambda_parameters: $ => choice(
      '||',
      seq('|', commaSep($.lambda_parameter), '|'),
    ),

    lambda_parameter: $ => seq(
      field('pattern', choice($.self, $._pattern)),
      optional(seq(':', field('type', $._lambda_parameter_type))),
    ),

    // Inside the parameter list of a lambda, a `|` outside brackets closes the list, so the error
    // set of a function type there has one item; more are written inside parentheses
    // ([grammar.expr]). Inside brackets the types are the usual ones.
    _lambda_parameter_type: $ => choice(
      $.type_reference,
      $.generic_type,
      $.type_variable,
      $.self_type,
      $.unit_type,
      $.parenthesized_type,
      $.tuple_type,
      $.capability_type,
      alias($._lambda_function_type, $.function_type),
    ),

    _lambda_function_type: $ => prec.right(seq(
      'fn',
      field('parameters', alias($._parameter_types, $.parameter_types)),
      '->',
      field('return_type', $._lambda_parameter_type),
      optional(alias($._lambda_fails_clause, $.fails_clause)),
      optional($.uses_clause),
    )),

    _lambda_fails_clause: $ => seq(
      'fails',
      choice(alias(seq('{', '}'), $.error_set), $._error_item),
    ),

    // Literals ([grammar.lex]).

    _literal: $ => choice($.integer, $.float, $.string),

    integer: _ => token(choice(
      /0x[0-9a-fA-F][0-9a-fA-F_]*/,
      /0b[01][01_]*/,
      /[0-9][0-9_]*/,
    )),

    float: _ => token(/[0-9][0-9_]*\.[0-9][0-9_]*([eE][+-]?[0-9][0-9_]*)?/),

    string: $ => choice(
      seq(
        '"',
        repeat(choice(
          alias($._string_content, $.string_content),
          $.escape_sequence,
          $.interpolation,
        )),
        '"',
      ),
      seq(
        '"""',
        repeat(choice(
          alias($._multiline_string_content, $.string_content),
          $.escape_sequence,
          $.interpolation,
        )),
        '"""',
      ),
    ),

    escape_sequence: _ => token.immediate(/\\(u\{[0-9a-fA-F]*\}|[^\r\n])/),

    interpolation: $ => seq('#{', $._expression, '}'),

    // Markup of `.emelx` files (Experimental `markup`, [grammar.markup]). A `<` where an operand
    // starts can only begin markup, so it needs no feature or file name to tell it from the
    // operator. That the closing tag has the name of the opening one (E1502) is not checked.
    markup_element: $ => choice(
      $.self_closing_tag,
      seq($.opening_tag, repeat($._markup_child), $.closing_tag),
    ),

    // Without a name, `<>` is the opening tag of a fragment.
    opening_tag: $ => seq(
      '<',
      choice(
        seq(
          field('name', alias($._markup_name_immediate, $.tag_name)),
          repeat($.attribute),
          '>',
        ),
        token.immediate('>'),
      ),
    ),

    self_closing_tag: $ => seq(
      '<',
      field('name', alias($._markup_name_immediate, $.tag_name)),
      repeat($.attribute),
      '/>',
    ),

    closing_tag: $ => seq(
      '</',
      optional(field('name', alias($._markup_name, $.tag_name))),
      '>',
    ),

    attribute: $ => seq(
      field('name', alias($._markup_name, $.attribute_name)),
      optional(seq('=', field('value', choice($.string, $.markup_hole)))),
    ),

    // The names that the compiler's lexer reads. Those that are not lower names, and reserved
    // words, are E1503 there.
    _markup_name_immediate: _ => token.immediate(/[A-Za-z_][A-Za-z0-9_-]*/),
    _markup_name: _ => /[A-Za-z_][A-Za-z0-9_-]*/,

    _markup_child: $ => choice(
      $.markup_text,
      $.interpolation,
      $.markup_hole,
      $.markup_element,
    ),

    // `{expr}`, or `{` comments `}` among the children.
    markup_hole: $ => seq('{', optional($._expression), '}'),

    // Patterns ([grammar.pattern]).

    _pattern: $ => choice(
      $.wildcard,
      $.identifier,
      $._literal,
      $.negative_literal,
      $.constant_identifier,
      $.type_reference,
      $.variant_pattern,
      alias($.unit, $.unit_pattern),
      $.tuple_pattern,
      $.list_pattern,
    ),

    negative_literal: $ => seq('-', choice($.integer, $.float)),

    variant_pattern: $ => seq(
      field('variant', $.type_reference),
      '(',
      commaSep(choice($._pattern, $.field_pattern, $.rest_pattern)),
      ')',
    ),

    field_pattern: $ => seq(
      field('name', $.identifier),
      ':',
      optional(field('pattern', $._pattern)),
    ),

    rest_pattern: $ => seq('..', optional($.identifier)),

    tuple_pattern: $ => seq(
      '(',
      $._pattern,
      repeat1(seq(',', $._pattern)),
      optional(','),
      ')',
    ),

    list_pattern: $ => seq('[', commaSep(choice($._pattern, $.rest_pattern)), ']'),
  },
});

/**
 * Items of a declaration body, one per line: `"{" { item NL } "}"`.
 *
 * @param {GrammarSymbols<string>} $
 * @param {RuleOrLiteral} item
 */
function itemList($, item) {
  return seq(
    '{',
    optional(seq(
      item,
      repeat(seq($._newline, item)),
      optional($._newline),
    )),
    '}',
  );
}

/**
 * @param {RuleOrLiteral} rule
 */
function commaSep1(rule) {
  return seq(rule, repeat(seq(',', rule)), optional(','));
}

/**
 * @param {RuleOrLiteral} rule
 */
function commaSep(rule) {
  return optional(commaSep1(rule));
}

/**
 * One or more `rule`, joined by `+`.
 *
 * @param {RuleOrLiteral} rule
 */
function sep1Plus(rule) {
  return seq(rule, repeat(seq('+', rule)));
}

/**
 * `type_name` of the specification: a type name other than the reserved word `Self`
 * ([kw.reserved]), in the field `name` if it is given.
 *
 * `reserved` covers only the tokens that `word` matches, and the lexer reads `Self` as a
 * `type_identifier` in a state without a token for it. So `Self` is a token wherever a type name
 * is, and nothing can follow it there: the parser inserts the missing token, which is an error
 * (`(MISSING unreserved_type_name)`), and goes on. That token is a visible node, because
 * `tree-sitter parse` does not report a hidden one that is missing. `Self` as a value is in
 * `_primary_expression`, and as a type it is `self_type`.
 *
 * @param {GrammarSymbols<string>} $
 * @param {string} [name]
 */
function typeName($, name) {
  const named = (/** @type {RuleOrLiteral} */ rule) => name ? field(name, rule) : rule;
  return choice(
    named($.type_identifier),
    seq(named(alias('Self', $.type_identifier)), $.unreserved_type_name),
  );
}
