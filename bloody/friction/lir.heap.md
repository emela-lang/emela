# Blood friction: emela/lir, heap group

What got in the way while porting `crates/emela-lir/src/heap/` (to be folded into `lir.md`).
Each entry has a minimal example and the workaround used. Newest last.

## A parameter shadows the function of the same name

```blood
pub fn visit(f: Function, seq: SeqId, visit: (Option<view Stmt>, Term) -> ()) {
    visit(f, body, visit)        // argument_arity_mismatch: the closure parameter is called
}
```

Rust writes `self::visit` for the recursive call. Workaround: the fully qualified name,
`emela.lir.heap.defects.visit(f, body, visit)`.

## A rest pattern is refused in a positional variant

```blood
match t {
    .Return(_) | .Fail(_) | .Unwind | .Defect(..) => ...   // syntax_error: name every field
}
```

Workaround: `.Defect(_, _)`.

## `test` cannot name a local

`let test = x.let_(..)` is a syntax error (`test` is a keyword; `r#test` names it). Workaround:
another name (`check`).

## A trailing closure in an `if` condition

`if !flags[i] && callees[i].any { g => flags[g] } { .. }` is refused; the closure must be in
parentheses: `callees[i].any({ g => flags[g] })`.

## No `Vec.split_off`, and `Vec.insert` fails

`stack.split_off(i)` (Rust) is `let saved = stack.slice(i, stack.len())` followed by
`stack.truncate(i)`. `Vec.insert(0, x)` declares `fails { NotFound }`, so prepending the
`dup`s of `insert_rc` builds a new vector instead (allocating the statements in the same order as
the Rust code, so the numbering does not change).
