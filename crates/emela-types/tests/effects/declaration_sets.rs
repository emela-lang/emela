//! Sets as type arguments of declarations.

use super::render_effects;
use crate::common::render_bodies;

/// Declaration type parameters used in fails and uses (`type Handler[E, R]` in spec 9.2). The kind
/// of a type parameter is decided by where it is used. A type argument position takes one tag of
/// the right kind or a set type parameter. Constructor calls infer E and R from the field
/// functions, and calling a field function puts its E and R on the caller.
#[test]
fn declaration_sets() {
    insta::assert_snapshot!(render_effects(
        r#"
type Request(path: String)
type Response(body: String)

error NotFound
error Timeout

effect Db {
  fn query(q: String) -> String
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

type Handler[E, R](run: fn(Request) -> Response fails E uses { R })

enum Step[E] {
  Done,
  Next(fn() -> Int fails E),
}

type Server[E](inner: Handler[E, Db])

type Ticker[R: Immediate](tick: fn() -> () uses { R })

handler MemDb: Db {
  fn query(q) { q }
}

fn db_handler() {
  Handler(run: |req| {
    db <- Db
    body = db.query(req.path)
    Response(body:)
  })
}

fn failing() -> Handler[NotFound, Db] {
  Handler(run: |req| fail NotFound)
}

fn serve[E, R](h: Handler[E, R], req: Request) -> Response fails E uses { R } {
  h.run(req)
}

fn served() -> Response {
  with MemDb {
    serve(failing(), Request(path: "/")) escape {
      NotFound -> Response(body: "404")
    }
  }
}

fn inferred(req: Request) {
  serve(db_handler(), req)
}

fn too_much() -> Handler[NotFound, Db] {
  Handler(run: |req| {
    clock <- Clock
    clock.sleep(1)
    fail Timeout
  })
}

fn bad_args(a: Handler[Int, Db], b: Handler[NotFound, NotFound], c: List[Db]) { () }

fn steps(s: Step[Timeout]) -> Int fails Timeout {
  s match {
    Done -> 0
    Next(f) -> f()
  }
}

fn server(s: Server[NotFound], req: Request) -> Response fails NotFound uses { Db } {
  s.inner.run(req)
}

fn tickers() {
  a = Ticker(tick: || {
    db <- Db
    db.query("x")
    ()
  })
  clock <- Clock
  b = Ticker(tick: || clock.sleep(1))
}
"#
    ));
}

/// Two set type parameters in one set of a type (`Node[{ M, R }]`): an element that either could
/// take goes to one that can. `mixed` puts `Clock` into `M`, since `R` has to be `Immediate`;
/// `section` gives `container` the `M` of the children only; the `M` of `widen` is decided by its
/// argument, also through a binding, so the rest is its `R`.
#[test]
fn an_element_goes_to_the_set_parameter_that_can_take_it() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Screen {
  fn draw(text: String) -> ()
}

effect Clock {
  suspend fn wait() -> ()
}

type Node[M](mount: fn() -> () fails {} uses { M })

fn label[R: Immediate, M](text: fn() -> String fails {} uses { R }) -> Node[{ Screen, R, M }] {
  Node(mount: || {
    screen <- Screen
    screen.draw(text())
  })
}

fn ticking() -> Node[{ Screen, Clock }] {
  Node(mount: || {
    clock <- Clock
    clock.wait()
  })
}

fn mixed() -> List[Node[{ Screen, Clock }]] {
  [ticking(), label(|| "a")]
}

fn container[M, R: Immediate](
  title: fn() -> String fails {} uses { R },
  children: List[fn() -> Node[M] fails {} uses { R }],
) -> Node[{ Screen, M, R }] {
  Node(mount: || {
    screen <- Screen
    screen.draw(title())
    children.each(|child| {
      node = child()
      (node.mount)()
    })
  })
}

fn section[M, R: Immediate](
  title: fn() -> String fails {} uses { R },
  children: List[fn() -> Node[M] fails {} uses { R }],
) -> Node[{ Screen, M, R }] {
  container(|| "section #{title()}", children)
}

fn widen[M, R](node: Node[M]) -> Node[{ M, R }] {
  Node(mount: || (node.mount)())
}

fn widened[M, R](node: Node[M]) -> Node[{ M, R }] {
  same = widen(node)
  same
}
"#
    ));
}

/// What a set type parameter gets of another set is compared without what is written out next to
/// it: `split` takes `Late` itself, so only `Missing` has to fit, and it goes to `E`, since the
/// result type says that `F` is empty.
#[test]
fn an_element_written_out_does_not_have_to_fit_a_set_parameter() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Missing

error Late

type Try[E](run: fn() -> Int fails E uses {})

type Split[F, E](first: Try[F], second: Try[E])

fn same[E](run: fn() -> Int fails E uses {}) -> Try[E] {
  Try(run: run)
}

fn split[F, E](t: Try[Late | F | E]) -> Split[F, E] {
  Split(first: Try(run: || 1), second: Try(run: || 2))
}

fn bounded(t: Try[Late | Missing]) -> Int {
  1
}

fn parts(late: Bool) -> Split[{}, Missing] {
  t = same(|| if late { fail Late } else { fail Missing })
  _ = bounded(t)
  split(t)
}
"#
    ));
}

/// Of set type parameters with a constraint, those that have to be `Pure` come after those that have
/// to be `Immediate`, in either order of declaration: `Log` goes into `R`. `Clock` may suspend, so
/// neither can take it (E4302).
#[test]
fn a_pure_set_parameter_takes_an_element_last() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Log {
  fn info(text: String) -> ()
}

effect Clock {
  suspend fn wait() -> ()
}

type Node[M](mount: fn() -> () fails {} uses { M })

fn pure_first[Q: Pure, R: Immediate](node: Node[{ Q, R }]) -> () {
  ()
}

fn pure_last[R: Immediate, Q: Pure](node: Node[{ Q, R }]) -> () {
  ()
}

fn unconstrained[Q: Pure, R: Immediate, M](node: Node[{ Q, R, M }]) -> () {
  ()
}

fn logs(node: Node[Log]) -> () {
  pure_first(node)
  pure_last(node)
}

fn waits(node: Node[Clock]) -> () {
  unconstrained(node)
}

fn neither(node: Node[Clock]) -> () {
  pure_first(node)
}
"#
    ));
}

/// What no set type parameter can take is still an error: `Clock` with only an `Immediate` one
/// (E4302), and an effect that the result type does not have (E4301).
#[test]
fn an_element_that_no_set_parameter_can_take() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Clock {
  suspend fn wait() -> ()
}

effect Log {
  fn info(text: String) -> ()
}

type Node[M](mount: fn() -> () fails {} uses { M })

fn quiet[Q: Immediate, R: Immediate](
  f: fn() -> () fails {} uses { Q },
  g: fn() -> () fails {} uses { R },
) -> Node[{ Q, R }] {
  Node(mount: || {
    f()
    g()
  })
}

fn waits() -> Node[Clock] {
  quiet(|| (), || {
    clock <- Clock
    clock.wait()
  })
}

fn widen[M, R](node: Node[M]) -> Node[{ M, R }] {
  Node(mount: || (node.mount)())
}

fn narrowed(node: Node[{ Clock, Log }]) -> Node[Clock] {
  widen(node)
}
"#
    ));
}

/// Sets written in type argument positions (spec 9.2). Error sets are joined with `|`; effect sets
/// are wrapped in braces. An empty `{}` fits either position. A set in a non-set type argument
/// position is E3008.
#[test]
fn declaration_set_args() {
    insta::assert_snapshot!(render_effects(
        r#"
type Request(path: String)
type Response(body: String)

error NotFound
error Timeout

effect Db {
  fn query(q: String) -> String
}

effect Log {
  fn info(msg: String) -> ()
}

type Handler[E, R](run: fn(Request) -> Response fails E uses { R })

fn both() -> Handler[NotFound | Timeout, { Db, Log }] {
  Handler(run: |req| {
    log <- Log
    log.info(req.path)
    if req.path == "/" { fail Timeout }
    db <- Db
    body = db.query(req.path)
    if body == "" { fail NotFound }
    Response(body:)
  })
}

fn pure() -> Handler[{}, {}] {
  Handler(run: |req| Response(body: req.path))
}

fn too_much() -> Handler[{}, {}] {
  Handler(run: |req| fail NotFound)
}

fn wrap[E, R](h: Handler[E, R]) -> Handler[E | Timeout, { R, Log }] {
  Handler(run: |req| {
    log <- Log
    log.info("wrap")
    h.run(req)
  })
}

fn misplaced(a: Handler[{ Db }, Db], b: Handler[NotFound, NotFound | Timeout], c: List[{}], d: Handler[NotFound | Db, {}]) { () }
"#
    ));
}

/// The kind of a type parameter does not depend on the order of the declarations: `Tree` uses `R`,
/// and `Kids` only passes it on. `Loose` is passed only to itself, so it is an ordinary type.
#[test]
fn declarations_pass_a_set_to_each_other_in_any_order() {
    let tree = "type Tree[R](run: fn() -> () fails {} uses { R }, kids: Kids[R])\n";
    let kids = "type Kids[R](items: List[Tree[R]])\n";
    let more = "type Top[R](all: Rest[R], n: Int)\ntype Rest[R](kids: Option[Kids[R]])\n";
    let loose = "type Loose[A](next: Option[Loose[A]])\n";
    let uses = r#"
effect Tick {
  fn tick() -> ()
}

fn tree(top: Top[Tick], kids: Kids[{ Tick }], loose: Loose[Int]) -> Tree[Tick] {
  tick <- Tick
  Tree(run: || tick.tick(), kids:)
}
"#;
    let shown = render_bodies(&[tree, kids, more, loose, uses].concat());
    assert!(!shown.contains("NotSupported"), "{shown}");
    insta::assert_snapshot!(shown);
    for order in [
        [kids, tree, more, loose],
        [more, kids, loose, tree],
        [loose, more, tree, kids],
    ] {
        assert_eq!(render_bodies(&format!("{}{uses}", order.concat())), shown);
    }
}

/// A declaration may pass its set type parameter to itself: the kinds of the declarations start
/// from the guess that such an argument is neither a type nor a set, and are decided by the uses
/// elsewhere (`R` in `uses { R }`), so a tree whose nodes hold functions with effects can be
/// written. A parameter written as a value type stays an ordinary type.
#[test]
fn a_declaration_passes_its_set_to_itself() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Db {
  fn query(q: String) -> String
}

handler MemDb: Db {
  fn query(q) { q }
}

enum Node[R] {
  Text(fn() -> String fails {} uses { R })
  Element(tag: String, children: List[fn() -> Node[R] fails {} uses { R }])
}

type Boxed[A](value: A, next: Option[Boxed[A]])

fn render[R](node: Node[R]) -> String uses { R } {
  node match {
    Text(f) -> f()
    Element(tag, children) -> {
      inner = List.map(children, |c| render(c()))
      "<#{tag}>#{List.join(inner, "")}</#{tag}>"
    }
  }
}

fn page() -> String {
  with MemDb {
    db <- Db
    render(Element(tag: "p", children: [|| Text(|| db.query("x"))]))
  }
}

fn boxed() -> Boxed[Int] {
  Boxed(value: 1, next: None)
}
"#
    ));
}
