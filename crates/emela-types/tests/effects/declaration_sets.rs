//! Sets as type arguments of declarations.

use super::render_effects;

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
    body = (use Db).query(req.path)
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
    (use Clock).sleep(1)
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
    (use Db).query("x")
    ()
  })
  b = Ticker(tick: || (use Clock).sleep(1))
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
    (use Log).info(req.path)
    if req.path == "/" { fail Timeout }
    body = (use Db).query(req.path)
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
    (use Log).info("wrap")
    h.run(req)
  })
}

fn misplaced(a: Handler[{ Db }, Db], b: Handler[NotFound, NotFound | Timeout], c: List[{}], d: Handler[NotFound | Db, {}]) { () }
"#
    ));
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
    render(Element(tag: "p", children: [|| Text(|| (use Db).query("x"))]))
  }
}

fn boxed() -> Boxed[Int] {
  Boxed(value: 1, next: None)
}
"#
    ));
}

/// A set variable of an inferred definition's type with lower bounds and no upper bound stays
/// open: the definition gets a set type parameter for the rest (`ticking`), so a caller can add
/// to it (`both(ticking())`). One that flows into a closed set, directly (`direct`) or through
/// another set variable (`through`), takes the least solution.
#[test]
fn an_inferred_set_stays_open() {
    insta::assert_snapshot!(render_effects(
        r#"
error NotFound

effect Tick {
  fn tick() -> ()
}

effect Tock {
  fn tock() -> ()
}

type Box[R](run: fn() -> () fails {} uses { R })

type Failing[E](run: fn() -> () fails E uses {})

fn wrap[R](f: fn() -> () fails {} uses { R }) -> Box[R] {
  Box(run: f)
}

fn ticking() {
  wrap(|| (use Tick).tick())
}

fn failing() {
  Failing(run: || fail NotFound)
}

fn both[R](b: Box[{ Tock, R }]) -> () uses { Tock, R } {
  b.run()
}

fn twice() {
  both(ticking())
}

fn only_tick(b: Box[{ Tick }]) -> () uses { Tick } {
  b.run()
}

fn direct() {
  b = ticking()
  only_tick(b)
  b
}

fn takes(f: fn() -> () fails {} uses { Tick }) -> () {
  ()
}

fn through() {
  b = wrap(|| (use Tick).tick())
  takes(|| b.run())
  b
}
"#
    ));
}
