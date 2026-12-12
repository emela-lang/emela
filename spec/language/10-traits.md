# 10. Traits and deriving `[trait]`

A trait is a constraint on types, and a mechanism for checking which functions are available for a type. Behavior that changes with the environment is written with effects, not traits.

## 10.1 trait `[trait.decl]`

```emel
trait Describe {
  fn describe(self) -> String
}

trait Priority: Eq { # requires Eq
  fn compare_priority(self, other: Self) -> Ordering

  fn higher(self, other: Self) -> Self { # default implementation
    Priority.compare_priority(self, other) match {
      Less -> other
      _    -> self
    }
  }
}

trait Decode {
  fn decode(json: Json) -> Self fails DecodeError
}
```

- `self` is the first parameter, and its type is `Self` (the implementing type). Only trait and impl functions can take `self` as a parameter. A `self` parameter of any other function, `self` in an expression that is neither in a function that takes `self` nor in a handler outside its init, and `Self` as a type outside a trait or impl are compile errors (E2108). `Self` as a value is written only to construct the handler value in the init of a handler (`Self` or `Self(...)`, `[effect.handler]`). Elsewhere in a handler it is a compile error (E4005), and outside a handler, including in a trait or impl, it is E2108.
- A trait function whose return type is omitted returns `()`.
- A function can also be written without `self`. The expected return type determines which type's implementation is used.
- A function with a body is a default implementation and can be omitted in an impl.
- A type parameter that a trait function declares itself follows the rule of `[fn.decl]` for type parameters that do not appear in the type (W3002). The warning is reported at the trait declaration, not at the impls.
- `trait A: B` requires that every type implementing A also implements B. B is called a supertrait of A.
- Writing `impl Type: A` checks at that point that an implementation of `Type: B` exists (E3302 if not). For an impl with type parameters, the bounds that the impl of B requires MUST be derivable from the bounds of the impl of A (10.3). `impl Pair[A: Eq, B: Eq]: Eq` for `impl Pair[A: Ord, B: Ord]: Ord` is accepted, because `A: Eq` can be derived from `A: Ord`. When they cannot be derived, E3302 is reported at the head of the impl of A (for `impl Pair[A: Ord, B]: Ord` with `impl Pair[A: Eq, B: Eq]: Eq`, ``type `B` does not implement `Eq` ``).
- A declaration that returns to itself by following supertraits (`trait A: B` and `trait B: A`) is a compile error (E3304). The diagnostic is reported once per cycle, at the name of the trait in the cycle that is defined first, and lists the cycle starting from that trait.

## 10.2 impl `[trait.impl]`

```emel
impl User: Show {
  fn show(self) { "User(#{self.name})" }
}

impl Pair[A: Eq, B: Eq]: Eq {
  fn eq(self, other) { Eq.eq(self.first, other.first) && Eq.eq(self.second, other.second) }
}
```

- An impl is written `impl Type: Trait`. The colon means that the type on the left satisfies the trait on the right (the same as `[A: Ord]`, `trait Ord: Eq` and `handler H: E` (8.4)).
- An impl of a type with type parameters writes the bounds on the type parameters in its head (`impl Map[K: Eq, V: Eq]: Eq`). Inside the impl, the functions of a trait can be used only on values of type parameters that have that bound (E3302 if the bound is not written).
- The head can contain only the name of the type and a list of distinct type parameters. `impl List[Int]: Show` and `impl Pair[A, A]: Eq` cannot be written (E3303). A duplicate type parameter in the head, and a type parameter with the same name as an existing type (the Int in `impl List[Int]: Show`), are E3303, not E2103 or W2101, and the diagnostic points at the whole head. So for one pair of a type and a trait there is only one impl regardless of type arguments, and impls never overlap.
- Writing `impl Show for User` or `impl[A: Eq] Box[A]: Eq` is a compile error (E1402), which shows the forms `impl User: Show` and `impl Box[A: Eq]: Eq`. The diagnostic points from `impl` to the end of the head (before the `{` of the body). The bounds of the leading type parameters are shown moved onto the type parameters of the same name after the type. If the type has no list of type parameters, the leading list is attached as it is (`impl[A: Eq] Box: Eq` is shown as `impl Box[A: Eq]: Eq`). The implementation continues checking with the rewritten head.
- Parameter and return types are determined by the trait declaration. The return type is not written. A parameter other than `self` is a pattern, as a parameter of an anonymous function is (6.1), and its type can be written after it. A written type MUST be the type that the declaration gives (E3001). The labels of named arguments in a call are the parameter names of the trait declaration, not those of the impl. The number of parameters MUST be the same as in the declaration (E3101); an fn written with `by` (below) has none. Writing an fn with the same name twice in an impl is a compile error (E2103). Inside an impl fn, the type parameters of the impl head can be written, but the type parameters of the trait function itself cannot.
- Every trait method without a default implementation MUST be implemented. If any is missing, it is a compile error (E3301) that lists all the missing methods.
- The primary location of E3301 is the head of the impl (from `impl` to the end of the trait name, as in `impl User: Show`). It does not include the `{` of the body or the whitespace before it. The language server's quickfix (`[lsp.code-action]`) appears when the cursor is in this location.
- For one pair of a type and a trait, there is only one implementation in the whole program (a second one is E3305).
- An impl can be written only in the module that defines the type or in the module that defines the trait (E3306).
- If you own neither, wrap the type in your own type. A type with one field has no run-time cost.

```emel
type MyDate(inner: ThirdParty.Date)

impl MyDate: Encode { ... }
```

```emel
impl MyFloat: Ord {
  fn compare by compare_my_float
}

impl Wrapper: Service {
  fn query by self.inner.query
}
```

- An fn of an impl MAY be written `fn name by e`, without parameters and a body: it delegates to e. Let p1, ..., pn be the parameters of the trait function (p1 is `self` when it takes `self`). `fn name by e` is the fn whose body is one call with e as the callee. The call takes one of three forms, decided by e:
  - A method reference: e is `recv.f`, recv is not a capability value, and the method call `recv.f(...)` finds a function by (2) or (3) of the method lookup (`[type.rules]`; more than one candidate is E3110, as for the call). The body is `recv.f(q1, ..., qk)`, where q1, ..., qk are p1, ..., pn without `self`.
  - An operation: e is `x.op`, where x is a capability value (`[effect.use]`). The body is the operation call `x.op(p1, ..., pn)`.
  - A function value: any other e, including a field of function type (found by (1) of the method lookup). The body is `(e)(p1, ..., pn)`.
- A method reference and a function value do not overlap: outside `by`, `recv.f` where f is found by (2) or (3) is E3106 and makes no function value.
- e is evaluated each time the fn is called. A method reference and an operation do not make a function value.
- In e, `self` can be used only inside the recv of a method reference, when the trait function takes `self`. Anywhere else in e it is a compile error (E2108). An operation and a function value receive `self` as their first argument: `fn run by self.callback` would read as `self.callback(self, ...)`.
- The body of a method reference or of an operation is checked as that call: a wrong number of arguments is E3101, and a type mismatch is E3001 (`fn compare by self.inner.compare` for `fn compare(self, other: Self)` passes `other: Self` where the type of `self.inner` is expected). For a function value, e is checked with the expected type `fn(P1, ..., Pn) -> T fails E uses R` of the trait function, with `Self` replaced by the type of the impl. The parameter and result types of e MUST be those types, and its E and R only need to be contained in E and R (`[type.rules]`). A function value with another number of parameters, including one without parameters, is a type mismatch (E3001).
- The E and the R of the call and of the evaluation of e are those of the fn, and MUST be within the range of the trait declaration (`[trait.effects]`).

## 10.3 Calls and bounds `[trait.call]`

```emel
Show.show(user)
user |> Show.show

fn largest[A: Ord](xs: List[A]) -> Option[A] { ... }
```

- A trait function is called in the form `Trait.function(value)`. A function that takes `self` can also be called as `value.function()` when the trait is visible by name in the calling module (`[type.rules]`).
- A bound is written `[A: Ord]`. Multiple bounds are written `[A: Ord + Show]`. Supertraits are also written `trait A: B + C`.
- Where a definition with a bounded type parameter is referred to, the compiler checks that the instantiated type satisfies the bound. If not, E3302 is reported at the reference. The same applies when the definition is referred to as a value, not called.
- A bound includes its supertraits. Inside a function with `[A: Ord]`, `==` can be used on values of `A`. There is no need to also write `[A: Ord + Eq]`.
- `==` and `!=` use the implementation of Eq, comparisons use Ord (except on Float, whose comparisons are built-in operators, `[trait.builtin]`), and string interpolation and inspect use Show. If the type does not satisfy the trait, it is E3302. The diagnostic points at the operator expression for `==` and comparisons, and at the embedded value for interpolation. Function types do not satisfy Eq, so `==` on function values is also a compile error. dbg, the display of an assert failure, and the display of an error that reaches main do not require Show (10.6).
- A function that has no Self in its parameters and has Self only in its return type (`Parse.parse(s)`) selects the impl from the result type. The result type MAY be inferred from how the result is used in the function (Int for `Parse.parse(s) + 1`). If it is not determined within the function, it is a compile error (E3307) that asks for a type annotation (`n: Int = Parse.parse(s)`). No default type is chosen. The diagnostic is reported at the reference. When the result of an fn without a written return type is `Parse.parse(text)` as it is, Self is not generalized to a type parameter and it is also E3307 (an unbounded type parameter cannot select an impl). The same applies when it is only referred to as a value (`f = Parse.parse`).

## 10.4 Errors and effects of trait functions `[trait.effects]`

- Trait functions are pure by default.
- If the declaration has `fails E` or `uses { R }`, implementations can have errors and effects within that range. An implementation cannot go beyond the declared range.
- So the E and R of a function that uses `[A: Decode]` are determined by the trait declaration alone.

## 10.5 derive `[trait.derive]`

```emel
type User(id: Int, name: String, email: Email)
  derive Eq, Show
```

- The compiler generates the implementations of the traits listed in derive from the structure of the type. What it generates are ordinary impls.
- Each field goes through the implementation for that field's own type. If Email has a hand-written Show, it is used.
- Having both a derive and a hand-written impl for the same pair of type and trait is a compile error (E3305). The diagnostic points at the trait name written in derive. Listing the same trait twice in derive is also a compile error (E3305).
- A derived Ord orders variants by their order of declaration, smaller first, and compares the fields of the same variant from first to last.
- A derived Encode of a type writes an object of its fields, by key, each through `Encode.to_field`. A field for which `to_field` returns None is left out. A derived Encode of an enum writes `Std.Dynamic.variant(name, contents)`: an object for named contents, written as the fields of a type are, Items with one element for each positional field, through `Encode.to_dynamic`, and no value for a variant without contents.
- A derived Decode of a type reads each field, in declaration order: if the object has the key, with `Decode.from_dynamic` of its value, and otherwise with `Decode.from_absent`. A failure has the key in front of its path. A derived Decode of an enum reads the variant from `Std.Dynamic.tag(value)` and its contents from `"value"` in the form of the variant: named contents as the fields of a type, and a positional field `i` with `Std.Dynamic.index(i, Decode.from_dynamic)`, after `Std.Dynamic.items(value, n)` has checked that the contents hold exactly as many items as the variant has fields. Keys that name no field of a type or of named contents are ignored. A tag that names no variant fails with `DecodeError(expected: "one of A, B", actual: the tag, path: [Key("tag")])`, listing the variants in declaration order. `from_dynamic` stops at the first failure. A derived Decode also defines `from_dynamic_all`, which reads every field in the same way with `Std.Dynamic.field_all` and `Std.Dynamic.index_all` and `Decode.from_dynamic_all`, and fails with `DecodeErrors` holding every failure in declaration order, each with its path. It constructs the value only when no field failed. A value that is not Fields, for a type with fields or for the named contents of a variant, fails once with `DecodeError(expected: "fields", ...)` instead of once per field.
- A derived Shaped of a type or an enum is `Std.Shape.visit(name, visiting, build)`, where build makes a Record of its fields (or Variants of its variants), each field through `Shaped.shape_in` with the visiting it is given. The name of a type with type parameters is `Std.Shape.generic_name(name, shapes)`, with the shapes of its type arguments in order. The name is the name of the type without its module, so two types of the same name in different modules have the same name in their shapes: one met while the other is being read is `Ref(name)`, the same as a type met again inside itself. Give such types distinct names, or write the impl of one by hand with a distinct name.
- In all three, the key of a field is the argument of its `@key` attribute if it has one, and its name otherwise; the tag of a variant is the argument of its `@tag` attribute if it has one, and its name otherwise. The names in `Field` and `Variant` of a derived Shaped are these keys and tags.
- A derived ObjectKey of an enum whose variants all have no contents writes the tag of the variant as the key and reads a key by the tags; a key that is no tag fails with `DecodeError(expected: "one of A, B", actual: the key, path: [])`. A derived ObjectKey of a type with exactly one field delegates `to_key` and `from_key` to the ObjectKey of that field. Deriving ObjectKey for any other type is a compile error (E3311).
- Decode and ObjectKey cannot be derived for an opaque type (E3308): a derived Decode or ObjectKey constructs the value without the functions of its module that check it. Encode and Shaped can be derived for an opaque type, and show its contents, as Show does. None of Encode, Decode, ObjectKey and Shaped can be derived for an `@external type` without fields (E3308): its values are host objects, with no fields to write, read or describe (12.3).
- If the type of a field does not satisfy the trait, the trait cannot be derived (E3302). The diagnostic points at the trait name written in derive, and failures for the same type are combined into one. Ord cannot be derived for a type with a Float field, so if an order is needed, define it with a hand-written impl (10.6).
- Types other than primitive types, tuples, List and Option satisfy none of Eq, Ord and Show unless a derive or an impl is written. Nothing is derived implicitly.
- derive can be written on an opaque type. A derived Show shows the contents, so if you do not want to show them, use a hand-written impl (for a value of a type that does not satisfy Show, only dbg shows the contents. 10.6).
- Eq, Ord and Show of the Prelude, Encode, Decode and ObjectKey of `Std.Dynamic`, and Shaped of `Std.Shape` can be derived, and the compiler owns the derivation rules. Writing any other trait in derive is a compile error (E3302), including a user trait with one of these names.
- Deriving for a type with type parameters generates an impl that puts the same bound on every type parameter (`enum Tree[A] { ... } derive Eq` is `impl Tree[A: Eq]: Eq`). The bound is added even if the type parameter does not appear in any field.
- Supertraits are not derived implicitly. `derive Ord` needs a derive or an impl of Eq (E3302).
- If an implementation derived for a non-`pub` type is not required anywhere in the program, W3301 is reported. Requirements are `==`, comparisons, interpolation, passing to a function with a bound, and comparing and displaying fields when deriving for another type. inspect also requires Show. The display of dbg and assert (10.6) does not require it, so it is not counted. For a `pub` type, other modules can use it, so the warning is not reported. Being required as a supertrait counts as a requirement (the Eq in `derive Eq, Ord` is not warned about even if Ord is not used, because removing it makes Ord E3302). A derivation that goes through itself when checking its own fields (a recursive type) is not counted. The warning points at the trait name written in derive. The warning is not reported for the derived Show of an error either, because it can be used to display an error that reaches main or a test (14.3).
- Experimental (`named-error-sets`). A named error set F (7.1) MAY derive the traits that a type MAY derive, with its items in the place of the types of fields: each item MUST satisfy the trait through its own implementation, derived or hand-written, whether it is an error or a named error set (E3302). Except for Show, a derived implementation for F follows the rules for an enum whose variants are the items of F in the order written, each with the name of the item and one positional field that holds the value: a value of the error for an error item, and a value of G for a named error set item G. No two items share a member (7.1), so the item a value goes through is decided by its member. For `error DbFailure = Transient | QueryFailed`, where `error Transient = Timeout | Closed`, the variants are `Transient(Transient)` and `QueryFailed(QueryFailed)`: a derived Ord orders the items in that order and then compares with the Ord of the item, a derived Encode writes `Std.Dynamic.variant("Transient", ...)` with the value, through the Encode of Transient, as the one positional item, a derived Decode reads it back, a derived Shaped has the name of F and Variants with `PositionalFields`, and ObjectKey cannot be derived (E3311, a variant has contents). The compiler does not declare this enum, and a program cannot refer to it; it could not be declared in the module of its items either, whose names it repeats (E2103). Only its rules of derivation apply.
- Experimental (`named-error-sets`). A derived Show of a named error set shows the value with the Show of the item it goes through, without the name of F, as the other derived traits go through the item. When every item that is a named error set derives Show, a value is shown as its member shows it (`Timeout(ms: 1)`). Under the rules for the enum above, an error item would be shown with its name twice (`Timeout(Timeout(ms: 1))`), because the name of the variant is the name of the error. A derived Encode writes the name of the item so that Decode can tell which item to read back, and nothing reads back the result of Show.
- Experimental (`named-error-sets`). `opaque` and `@external` do not apply to a named error set, so E3308 does not arise. E3305 and W3301 apply to it as to a type. The exception of W3301 for the derived Show of an error does not apply: what reaches main or a test is a member, not a value of F, so a derived Show of F is used only where the program uses it.

The derivations that the compiler owns come in three kinds. Letting trait authors write derivation rules is for a later version (18.1 #3). Writing an item that starts with `derive` in the body of a trait is a compile error (E1203).

| Kind of derivation | Shape | Derivable traits |
|---|---|---|
| Fold | Takes one value and combines the results for each field | Show, Encode, Shaped (over the types of the fields), `to_key` of ObjectKey |
| Comparison | Takes two values and compares them field by field | Eq, Ord |
| Construction | Builds a value from the results generated for each field | Decode, `from_key` of ObjectKey |

The syntax of derivation rules is expected to take the following form, but it is not settled (chapter 18).

```emel
trait Encode {
  fn encode(self) -> Json

  derive fold {
    record(name, fields) { Json.object(fields) }
    variant(name, tag, payload) {
      Json.object([("tag", Json.string(tag)), ("value", payload)])
    }
  }
}
```

## 10.6 Built-in traits `[trait.builtin]`

| Trait | Purpose | User impl |
|---|---|---|
| Eq | `==` `!=` | Allowed |
| Ord | `<` `<=` `>` `>=` | Allowed |
| Show | String interpolation | Allowed |
| Immediate | The effects do not suspend (9.5) | Not allowed (determined automatically) |
| Capability | The type is a capability type `use E` (8.2) | Not allowed (determined automatically) |

- Capability has no functions. It is satisfied only by `use E`, where E is an effect or a label, with its type arguments. A type that contains a capability type (`List[use Db]`, `(use Db, Int)`) and a function type do not satisfy it.
- Capability is satisfied by capability types, not by capability-bound types (9.4). `[C: Capability]` is decided at each call with the set of the capability passed.
- Capability can be put only on an ordinary type parameter. Putting it on an error set or effect set type parameter is a compile error (E4408).
- An impl of Capability or Immediate is a compile error (E3312).

The compiler owns the declarations of Eq, Ord and Show. Written in source form, they are as follows. `==` and `!=` call `eq`, `<`, `<=`, `>` and `>=` call `compare`, and interpolation calls `show`.

```emel
trait Eq {
  fn eq(self, other: Self) -> Bool
}

trait Ord: Eq {
  fn compare(self, other: Self) -> Ordering
}

trait Show {
  fn show(self) -> String
}
```

Function types do not satisfy Eq, Ord or Show.

Ord's `compare` is a total order, and it returns `Equal` only when `==` is True. Float cannot keep this promise, so it does not satisfy Ord.

- Float's `<` `<=` `>` `>=` are built-in operators that do not go through Ord, and they follow IEEE 754 comparison (every comparison with `NaN` is False). Comparisons on Int, Int64, UInt8, UInt, UInt64, String and Bool give the same results as their Ord implementations.
- Comparisons inside generic functions go through Ord. Float cannot be passed to a type parameter with `[A: Ord]`, so the same `<` never gives different answers inside and outside a generic function.
- When a total order on Float is needed, pass `Float.compare` as a function (`List.sort_by(xs, Float.compare)`). It makes `NaN` the largest, and treats two `NaN`s, and `0.0` and `-0.0`, as Equal.

The traits of primitive types, tuples, List and Option are as follows.

- Int, Int64, UInt8, UInt, UInt64, String and Bool satisfy Eq, Ord and Show. Float satisfies Eq and Show, and does not satisfy Ord.
- Tuples, List and Option satisfy a trait when their element types satisfy it (Eq of `List[A]` requires `A: Eq`). Ord compares lexicographically.
- Experimental (`option-error-operators`). `Result[A, E]` satisfies `Eq`, `Ord`, or `Show` when both `A` and `E` do (`[api.result]`).
- The compiler owns the implementations for primitive types and tuples. The implementations for List and Option are written as impls in the core source (`impl List[A: Eq]: Eq`).
- Comparing and displaying a type that consists only of derived implementations MAY be executed by a process that walks the structure of the value instead of calling the generated impls. The result is the same.
- Bool's Show is `True` / `False` (the constructor names).
- The digits of Float's Show are the shortest sequence of decimal digits d₁d₂…dₖ that reads back into binary64 as the original value. If several candidates have the same length, the one closest to the original value is chosen. Writing the value as 0.d₁d₂…dₖ × 10ⁿ, decimal-point notation is used when -6 < n ≤ 21, and exponent notation is used otherwise (d₁.d₂…dₖ followed by `e` and the signed n − 1, with no decimal point when k is 1). Finite integral values get `.0` (`1.0`). Other values take forms such as `1e+21`, `-2.5e-8`, `Infinity` and `NaN`. WASM produces the same strings.
- The Show of Int64, UInt8, UInt and UInt64 is the decimal digits with no suffix.
- String's Ord is the lexicographic order of Unicode code points (not the order of the encoding. 16.2).
- Float's Eq follows IEEE 754 comparison. `NaN` is not equal even to itself, and `0.0 == -0.0`.
- Float's `-0.0` is displayed as `0.0`.

A derived Show represents a value in the form that constructs it in source (`Circle(radius: 1.0)`, `Rect(1.0, 2.0)`, `Empty`, `(1, "a")`, `[1, 2, 3]`, `()`).

- Only a top-level String is embedded without quotes in string interpolation. A String inside a list or a constructor, and a String in inspect, are enclosed in `"`.
- When enclosed, it escapes with `\"`, `\\`, `\n`, `\t`, `\r`, and `\#` before `#{`. Other control characters (U+0000 to U+001F, U+007F) are written as `\u{...}`.

A value can be displayed only when its type satisfies Show. The debug display `inspect[A: Show](value: A) -> String` (Prelude, 15.1) also requires Show and returns the result of that implementation, except that a String is enclosed in `"` even at the top level. Generic test support (such as counterexamples of property checks) also requires `[A: Show]` when it shows values.

dbg (15.1) is the only exception: it does not require Show and shows a value of any type.

- A type that satisfies Show is displayed the same as with inspect.
- A type that does not satisfy Show is represented in the same constructing form as a derived Show. Where an inner value's type satisfies Show, that part uses the Show implementation. The contents of opaque types are also shown.
- Experimental (`named-error-sets`). A value of a named error set that does not satisfy Show is shown as its member value is shown (7.1), as a derived Show of a named error set shows it (10.5), and as an error that reaches main is shown.
- A function value is shown as `<fn>`.
- A value of an `@external type` is shown as `<external Name>`, where `Name` is the name of the type, on every target. Its contents belong to the host and are not shown. A Semaphore and a Queue, which the runtime holds, are shown as `<semaphore>` and `<queue>` (11.9, 11.10).
- This constructing form is only written to standard error, and a program has no way to receive it as a string. Strings shown to users are made with interpolation and Show.

## 10.7 What traits do not have `[trait.not]`

There are no associated types, traits over higher-kinded types, run-time dynamic dispatch, traits corresponding to operators, or user-defined automatically determined traits.
