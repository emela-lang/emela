//! Functions that return the parts of their value (`emela_lir::opt::multi_return`).
//!
//! Each test lowers a program, runs the heap pipeline, and reads the dump of a function. The
//! verifier checks the results of every call and the balance of the references. What the programs
//! print is checked on every target by `multi_return.emel` of the C corpus.

use crate::support;

use emela_core::{Module as CoreModule, Roots, TypeId, monomorphize_from};
use emela_lir::opt::{LirRules, Options, Stats, multi_return};
use emela_lir::{
    Callee, Const, DropKind, FnBuilder, FnId, Module, OnFail, Stage, Term, Value, dump_function,
    from_core, to_heap_with_options, verify,
};
use support::try_lower_with_opt;

/// The Heap IR of the program, verified, with results of at most `max_words` words.
fn heap(src: &str, max_words: usize) -> (Module, Stats) {
    let m = try_lower_with_opt(
        &[("main.emel", src)],
        Roots::Exported,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        false,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let roots: Vec<_> = m
        .functions
        .iter()
        .filter(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .collect();
    let (mono, _) = monomorphize_from(&m, &roots);
    let mut lir = from_core(mono).unwrap_or_else(|errors| panic!("{errors:?}"));
    let rules = LirRules {
        multi_return_words: max_words,
        ..LirRules::default()
    };
    let stats = to_heap_with_options(&mut lir, true, Options { rules });
    verify(&lir).unwrap_or_else(|errors| panic!("{errors:?}\n{}", emela_lir::dump(&lir)));
    (lir, stats)
}

/// The dump of the function whose name starts with `name`.
fn function(m: &Module, name: &str) -> String {
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name.starts_with(name))
        .unwrap_or_else(|| panic!("no function {name}"));
    dump_function(m, f)
}

/// Whether the function makes a cell.
fn makes(text: &str) -> bool {
    text.contains("= make ") || text.contains("= tuple(")
}

const FIND: &str = "\
enum Tree[V] {
  Leaf
  Node(left: Tree[V], key: Int, value: V, right: Tree[V])
}

fn find[V](t: Tree[V], k: Int) -> Option[V] {
  t match {
    Leaf -> None
    Node(left:, key:, value:, right:) -> if k < key {
      find(left, k)
    } else if key < k {
      find(right, k)
    } else {
      Some(value)
    }
  }
}
";

#[test]
fn a_search_returns_whether_it_found_a_value() {
    let src = format!(
        "{FIND}
fn size(t: Tree[String], k: Int) -> Int {{
  find(t, k) match {{
    Some(s) -> s.byte_size()
    None -> 0
  }}
}}

fn main() {{
  dbg(size(Leaf, 1))
  ()
}}
"
    );
    let (m, stats) = heap(&src, 2);
    let find = function(&m, "find");
    assert!(find.contains("-> [i32, ref]"), "{find}");
    assert!(find.contains("return false, \"\""), "{find}");
    assert!(!makes(&find), "{find}");
    let size = function(&m, "size");
    assert!(!size.contains("switch") && !makes(&size), "{size}");
    assert_eq!((stats.multi_returns, stats.multi_return_boxes), (1, 0));
    // The absent string has no count to give back.
    let released = |kind| {
        let (_, f) = (m.functions.iter())
            .find(|(_, f)| f.name.starts_with("size"))
            .unwrap();
        f.drop_kinds.values().filter(|&&k| k == kind).count()
    };
    assert_eq!(released(DropKind::Static), 1, "{size}");

    let (m, stats) = heap(&src, 0);
    assert!(makes(&function(&m, "find")));
    assert_eq!(stats.multi_returns, 0);
}

/// `field_reads` moves the reads of a record to where it is defined. The parts of an absent value
/// are not a record, so the reads of the pair stay in the arm.
#[test]
fn the_parts_of_an_absent_value_are_not_read() {
    let (m, _) = heap(
        &format!(
            "{FIND}
fn keep(xs: List[Int]) -> Int {{ List.length(xs) }}

fn both(t: Tree[(String, List[Int])], k: Int) -> Int {{
  found = find(t, k)
  a = found match {{
    Some((s, xs)) -> keep(xs) + s.byte_size()
    None -> 0
  }}
  b = found match {{
    Some((s, xs)) -> keep(xs) + s.byte_size()
    None -> 1
  }}
  a + b
}}

fn main() {{
  dbg(both(Leaf, 1))
  ()
}}
"
        ),
        2,
    );
    let text = function(&m, "both");
    let (before, _) = text.split_once("if found").expect("a test of the result");
    assert!(before.contains("= call find"), "{text}");
    assert!(!before.contains("tuple_get"), "{text}");
}

const PARSER: &str = "\
error Bad(at: Int)

fn digit(xs: List[Int]) -> (Int, List[Int]) fails Bad {
  xs match {
    [x, ..rest] where 0 < x -> (x, rest)
    _ -> fail Bad(at: List.length(xs))
  }
}
";

#[test]
fn a_function_that_fails_returns_a_value_and_a_state() {
    let (m, stats) = heap(
        &format!(
            "{PARSER}
fn sum(xs: List[Int]) -> (Int, List[Int]) fails Bad {{
  (a, rest) = digit(xs)
  (b, left) = digit(rest)
  (a + b, left)
}}

fn first(xs: List[Int]) -> Int fails Bad {{
  (a, _) = sum(xs)
  a
}}

fn main() {{
  dbg(first([1, 2]) escape {{ Bad(at:) -> at }})
  ()
}}
"
        ),
        2,
    );
    for name in ["digit", "sum"] {
        let text = function(&m, name);
        assert!(text.contains("-> [i32, ref]"), "{text}");
        assert!(!text.contains("= tuple("), "{text}");
    }
    // The rest of the list is a result that nothing reads: `first` releases it.
    let first = function(&m, "first");
    assert!(first.contains("drop t%"), "{first}");
    assert_eq!(stats.multi_returns, 2);
}

#[test]
fn functions_that_return_each_others_results() {
    let (m, stats) = heap(
        "\
fn even(n: Int, s: String) -> Option[String] {
  if n == 0 { Some(s) } else { odd(n - 1, s) }
}

fn odd(n: Int, s: String) -> Option[String] {
  if n == 0 { None } else { even(n - 1, s) }
}

fn main() {
  s = even(3, \"a\") match {
    Some(s) -> s
    None -> \"none\"
  }
  dbg(s)
  ()
}
",
        2,
    );
    assert!(!makes(&function(&m, "even")) && !makes(&function(&m, "odd")));
    assert_eq!(stats.multi_returns, 2);
}

#[test]
fn the_exits_of_a_loop_return() {
    let (m, _) = heap(
        "\
fn split(xs: List[Int], n: Int, front: List[Int]) -> (List[Int], List[Int]) {
  xs match {
    [x, ..rest] where 0 < n -> split(rest, n - 1, [x, ..front])
    _ -> (front, xs)
  }
}

fn main() {
  (a, b) = split([1, 2, 3], 1, [])
  dbg(List.length(a) - List.length(b))
  ()
}
",
        2,
    );
    let text = function(&m, "split");
    assert!(text.contains("loop") && !makes(&text), "{text}");
}

#[test]
fn a_value_over_the_limit_keeps_its_cell() {
    let src = "\
type Span(from: Int, to: Int, text: String)

fn span(n: Int) -> Span {
  if n < 0 { span(n + 1) } else { Span(from: n, to: n + 1, text: \"span\") }
}

fn main() {
  s = span(3)
  dbg(s.to + s.text.byte_size())
  ()
}
";
    for (limit, results) in [(2, 0), (3, 1)] {
        let (m, stats) = heap(src, limit);
        assert_eq!(stats.multi_returns, results);
        assert_eq!(makes(&function(&m, "span")), results == 0);
    }
}

/// One call reads the parts; the others need the value, in a list and in a closure.
#[test]
fn a_caller_that_needs_the_value_makes_it() {
    let (m, stats) = heap(
        "\
fn half(n: Int) -> Option[Int] {
  if n % 2 == 0 { Some(n / 2) } else { None }
}

fn total(xs: List[Option[Int]]) -> Int { List.length(xs) }

fn apply(f: fn(Int) -> Int) -> Int { f(1) }

fn main() {
  n = half(4) match {
    Some(n) -> n
    None -> 0
  }
  o = half(6)
  dbg(n + total([half(5)]) + apply(|m| o.or(m)))
  ()
}
",
        2,
    );
    assert!(!makes(&function(&m, "half")));
    assert_eq!((stats.multi_returns, stats.multi_return_boxes), (1, 2));
}

#[test]
fn a_function_that_waits_calls_one_with_results() {
    let (m, _) = heap(
        "\
import Std.Clock.{Clock, SystemClock}

fn cut(xs: List[Int], n: Int) -> (Int, List[Int]) {
  xs match {
    [x, ..rest] where x < n -> cut(rest, n)
    _ -> (n, xs)
  }
}

fn wait(xs: List[Int]) -> Int {
  clock <- Clock
  (n, rest) = cut(xs, 2)
  clock.sleep(1)
  n + List.length(rest)
}

fn main() {
  with SystemClock {
    dbg(wait([1, 2, 3]))
  }
  ()
}
",
        2,
    );
    assert!(function(&m, "cut").contains("-> [i32, ref]"));
    let wait = function(&m, "wait");
    assert!(wait.contains("on_suspend") && !makes(&wait), "{wait}");
}

/// `or_all` returns from the block of the call and from the arm of its failure.
#[test]
fn a_call_and_an_arm_of_its_failure_return() {
    let (m, _) = heap(
        &format!(
            "{PARSER}
fn or_all(xs: List[Int]) -> (Int, List[Int]) {{
  digit(xs) escape {{ Bad(at:) -> (at, xs) }}
}}

fn main() {{
  (a, rest) = or_all([1, 2])
  dbg(a + List.length(rest))
  ()
}}
"
        ),
        2,
    );
    for name in ["digit", "or_all"] {
        let text = function(&m, name);
        assert!(text.contains("-> [i32, ref]"), "{text}");
        assert!(!text.contains("= tuple("), "{text}");
    }
}

/// A failure that goes to the block gives it a value that no `return` can take apart.
#[test]
fn a_block_that_a_failure_gives_a_value_keeps_its_cell() {
    for joins in [false, true] {
        let mut m = Module::new(CoreModule::new());
        m.stage = Stage::ClosuresConverted;
        let pair = m.core.types.tuple(vec![TypeId::INT, TypeId::STRING]);
        let mut b = FnBuilder::new(&m.core, "make");
        b.set_ret(pair).set_fails();
        let parts = vec![Const::Int(1).into(), Const::String("a".into()).into()];
        let made = b.assign("p", pair, Value::Tuple(parts));
        b.term(Term::Return(vec![made.into()]));
        let make = b.finish();
        let make = m.add(make);

        let mut b = FnBuilder::new(&m.core, "give");
        b.set_ret(pair).set_fails();
        let given = b.var("t", pair);
        b.block(Some(given), "l", |b, label| {
            let on_fail = if joins {
                OnFail::Break(label)
            } else {
                OnFail::Propagate
            };
            let made = b.assign("p", pair, call(make, Some(on_fail)));
            b.term(Term::Yield(Some(made.into())));
        });
        b.term(Term::Return(vec![given.into()]));
        let give = b.finish();
        let give = m.add(give);

        let mut b = FnBuilder::new(&m.core, "read");
        b.set_ret(TypeId::INT).set_fails();
        let p = b.assign("p", pair, call(give, Some(OnFail::Propagate)));
        let n = b.assign("n", TypeId::INT, Value::TupleGet { base: p, index: 0 });
        b.term(Term::Return(vec![n.into()]));
        let read = b.finish();
        m.add(read);

        let stats = multi_return::run(&mut m, 2);
        verify(&m).unwrap_or_else(|errors| panic!("{errors:?}"));
        assert_eq!(stats.multi_returns, if joins { 0 } else { 2 });
    }
}

fn call(function: FnId, on_fail: Option<OnFail>) -> Value {
    Value::Call {
        callee: Callee::Direct(function),
        args: vec![],
        suspends: false,
        on_fail,
    }
}

/// The value leaves the `protect` as its result, after the release.
#[test]
fn a_value_that_leaves_a_protect_keeps_its_cell() {
    let (m, stats) = heap(
        "\
effect Name {
  fn name() -> String
}

handler Tag: Name {
  init { Self }
  fn name() { \"tag\" }
  release { () }
}

fn named(n: Int) -> (Int, String) {
  with Tag() {
    name <- Name
    (n, name.name())
  }
}

fn main() {
  (n, s) = named(1)
  dbg(n + s.byte_size())
  ()
}
",
        2,
    );
    assert_eq!(stats.multi_returns, 0);
    assert!(makes(&function(&m, "named")));
}

/// A part that a backend holds by value counts the words of its scalars.
#[test]
fn a_part_held_by_value_counts_its_words() {
    let src = "\
type Point(x: Int, y: Int)

fn mark(n: Int) -> (Point, String) {
  if n < 0 { mark(n + 1) } else { (Point(x: n, y: n), \"mark\") }
}

fn main() {
  (p, s) = mark(3)
  dbg(p.x + p.y + s.byte_size())
  ()
}
";
    for (limit, results) in [(2, 0), (3, 1)] {
        let (m, stats) = heap(src, limit);
        assert_eq!(stats.multi_returns, results);
        assert_eq!(function(&m, "mark").contains("= tuple("), results == 0);
    }
}

/// A type that contains itself has no finite layout by value.
#[test]
fn a_part_of_a_type_that_contains_itself() {
    let (_, stats) = heap(
        "\
type Knot(next: Knot)

fn pull(k: Knot, n: Int) -> (Knot, String) {
  if n < 0 { pull(k.next, n + 1) } else { (k, \"end\") }
}

fn size(k: Knot) -> Int {
  (_, s) = pull(k, -2)
  s.byte_size()
}

fn main() {
  ks: List[Knot] = []
  ks match {
    [k, ..] -> dbg(size(k))
    [] -> dbg(0)
  }
  ()
}
",
        2,
    );
    assert_eq!(stats.multi_returns, 1);
}

/// `step` writes the new state into the cell of the old one, which its caller cannot do.
#[test]
fn a_state_that_is_rebuilt_keeps_its_cell() {
    let (m, stats) = heap(
        "\
type State(names: List[String], steps: Int)

fn step(s: State, name: String) -> State {
  State(names: [name, ..s.names], steps: s.steps + 1)
}

fn run(s: State, n: Int) -> Int {
  if n == 0 { s.steps } else { run(step(s, \"a\"), n - 1) }
}

fn main() {
  one = step(State(names: [], steps: 0), \"b\")
  dbg(run(State(names: [], steps: 0), 3) + one.steps)
  ()
}
",
        2,
    );
    assert_eq!(stats.multi_returns, 0);
    let step = function(&m, "step");
    assert!(step.contains(" in cell"), "{step}");
}

/// A type that a backend holds by value or that may hold a finalizer, a constant, a closure.
#[test]
fn functions_left_alone() {
    let (m, stats) = heap(
        "\
type Point(x: Int, y: Int)

const PAIR = (1, \"a\")

fn by_value(n: Int) -> Point {
  if n < 0 { by_value(0 - n) } else { Point(x: n, y: n) }
}

fn maybe_by_value(n: Int) -> Option[Point] {
  if n < 0 { None } else { Some(Point(x: n, y: n)) }
}

fn with_a_function(n: Int) -> (Int, fn(Int) -> Int) {
  if n < 0 { with_a_function(0 - n) } else { (n, |m| m + n) }
}

fn main() {
  a = by_value(1).x
  b = maybe_by_value(1) match {
    Some(p) -> p.x
    None -> 0
  }
  (n, f) = with_a_function(1)
  (c, _) = PAIR
  c = List.length(List.filter_map([c], |n| if n < 0 { None } else { Some(n) }))
  dbg(a + b + c + f(n))
  ()
}
",
        4,
    );
    let rewritten: Vec<&str> = m
        .functions
        .iter()
        .filter(|(_, f)| f.results.is_some())
        .map(|(_, f)| f.name.as_str())
        .collect();
    assert_eq!(rewritten, Vec::<&str>::new(), "{stats:?}");
}
