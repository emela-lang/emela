# Blood friction: emela/types (body: lambdas, methods, operators, args, refs, patterns, calls)

What got in the way while porting `body/{lambdas,methods,operators,args,refs,patterns,calls}.rs`
on Blood v0.0.19.

## A `Copy` value taken from a `for` element still counts as a borrow of the vector

```blood
pub fn assign<T: Copy>(move args: Vec<(Option<Label>, T)>) -> Vec<T> {
    let out: Vec<T> = []
    for arg in args {
        out.push(arg.1)     // view_escapes: `out` keeps `arg`, a `for` element borrowed from `args`
    }
    out
}
```

`T: Copy` does not make `arg.1` a copy for the ownership checker. Workaround
(`BodyInfer.assign_args`): `for arg in move args`, which consumes the vector, so the element is
owned.

## `.None => .None` needs an annotated binding

```blood
let callee = match callee_name {
    .Some(n) => Option.Some(n.clone())
    .None => .None          // unsupported_type: .None has no expected type here
}
```

The first arm names the enum, but the second arm is not inferred from it. Workaround: annotate
the binding (`let callee: Option<str> = match ..`), after which both arms can be `.Some`/`.None`.

## An enum literal passed to a borrowing parameter moves its payload

```blood
let name = s.program.def(def).name.clone()
let assigned = s.assign_args(.Some(name), ..)    // callee_name: Option<str>, a borrow
s.diags.push(.. ctor: name.clone() ..)           // use_after_move: `name` moved here
```

The parameter only borrows, but building `.Some(name)` moves `name` into the temporary.
Workaround (`BodyInfer.bind_ctor_pat`): `.Some(name.clone())`.

## A closure that takes `&mut Self` becomes a free function

The Rust `instance_sets` has a local closure `place(inferred, kind, this: &mut Self)`. A closure
cannot be bound to a local, so it is the private free function `refs_place(mut s, ..)`; the
same for the two `ty.visit` closures of `infer_lambda`, which became `lambdas_has_quant`.
