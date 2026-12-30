//! Hover: types, errors, effects, handlers and what values hold.

use emela_driver::{ParseOnly, Typecheck};
use lsp_types as lsp;

use super::{Client, MAIN, assert_no_errors, range};

/// Hover shows the type and E (spec 9.3).
#[test]
fn hover_shows_types_and_errors() {
    let src = "error NotFound(id: Int)\n\nfn find(id: Int) -> Int fails NotFound {\n  if id > 0 { id } else { fail NotFound(id:) }\n}\n\nfn main() {\n  n = find(1)\n  List.map([n], |x| x)\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    assert_eq!(
        emela_lsp::capabilities().hover_provider,
        Some(lsp::HoverProviderCapability::Simple(true))
    );
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    // A definition's name shows the declared type.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 2, 4)),
        "```emela\nfind: fn(Int) -> Int fails NotFound\n```"
    );
    // Inferred E.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 6, 4)),
        "```emela\nmain: fn() -> List[Int] fails NotFound\n```"
    );
    // A call expression shows its type and E; the range is the expression.
    let hover = client.hover("/app/src/main.emel", 7, 12).unwrap();
    assert_eq!(hover.range, Some(range((7, 6), (7, 13))));
    assert_eq!(text(Some(hover)), "```emela\nInt\nfails NotFound\n```");
    // A local variable.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 7, 2)),
        "```emela\nn: Int\n```"
    );
    // A reference to a generic function shows the generalized type, including the invisible sets
    // of function arguments. Its documentation follows.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 8, 8)),
        "```emela\nmap: ∀ A, B, E(f), R(f). fn(List[A], fn(A) -> B fails E(f) uses { R(f) }) -> List[B] fails E(f) uses { R(f) }\n```\n\n---\n\nApplies `f` to each element."
    );
    // A position with nothing there.
    assert_eq!(client.hover("/app/src/main.emel", 1, 0), None);
    // null for frontends without types.
    client.shutdown();
    let mut client = Client::initialize(&files, Some("/app"), ParseOnly::new);
    assert_eq!(client.hover("/app/src/main.emel", 2, 4), None);
    client.shutdown();
}

/// A label shows its declaration, at the declaration and at references (`[lsp.hover]`). Types keep
/// showing the label itself.
#[test]
fn hover_on_labels() {
    let src = "effect Log {\n  fn log(msg: String) -> ()\n}\n\neffect Debug of Log\n\nfn b() -> () uses { Debug } {\n  with Log by Debug {\n    log <- Log\n    log.log(\"b\")\n  }\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    let decl = "```emela\neffect Debug of Log\n```";
    assert_eq!(text(client.hover("/app/src/main.emel", 4, 8)), decl);
    // In the `uses` clause, and in `with`.
    assert_eq!(text(client.hover("/app/src/main.emel", 6, 20)), decl);
    assert_eq!(text(client.hover("/app/src/main.emel", 7, 15)), decl);
    assert_eq!(
        text(client.hover("/app/src/main.emel", 6, 3)),
        "```emela\nb: fn() -> () uses { Debug }\n```"
    );
    client.shutdown();
}

/// Hover over a negative number pattern (spec 6.5) and the arm around it.
#[test]
fn hover_on_negative_number_pattern() {
    let src = "fn sign(n: Int) -> Int {\n  n match {\n    -1 -> n\n    1 -> 1\n    _ -> 0\n  }\n}\n\nfn main() {\n  sign(-1)\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| {
        hover.map(|h| match h.contents {
            lsp::HoverContents::Markup(m) => (m.value, h.range),
            other => panic!("{other:?}"),
        })
    };
    // On the `-` and on the digits, the same as a positive literal pattern (`1`).
    let positive = text(client.hover("/app/src/main.emel", 3, 4));
    assert_eq!(
        positive,
        Some(("```emela\nInt\n```".to_owned(), Some(range((1, 2), (5, 3)))))
    );
    assert_eq!(text(client.hover("/app/src/main.emel", 2, 4)), positive);
    assert_eq!(text(client.hover("/app/src/main.emel", 2, 5)), positive);
    // The arm's body after the pattern.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 2, 10)),
        Some((
            "```emela\nn: Int\n```".to_owned(),
            Some(range((2, 10), (2, 11)))
        ))
    );
    client.shutdown();
}

#[test]
fn hover_shows_effects() {
    let src = "effect Logger {\n  fn info(msg: String) -> ()\n}\n\nhandler Quiet: Logger {\n  fn info(msg) { () }\n}\n\nfn greet() {\n  with log = Logger {\n    log.info(\"hi\")\n  }\n}\n\nfn main() {\n  with Quiet { greet() }\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    // Inferred R.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 8, 4)),
        "```emela\ngreet: fn() -> () uses { Logger }\n```"
    );
    // The capability of a named item, provided by the caller (`[lsp.hover]`).
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 7)),
        "```emela\nlog: use Logger\ncapabilities: log\n```"
    );
    // An operation call expression shows its type and R.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 10, 18)),
        "```emela\n()\nuses { log }\n```"
    );
    // A call inside `with` shows R; outside it does not.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 15, 21)),
        "```emela\n()\nuses { Logger }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 15, 3)),
        "```emela\n()\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 14, 4)),
        "```emela\nmain: fn() -> ()\n```"
    );
    client.shutdown();
}

/// `[lsp.hover]`, `[effect.external]`: External is shown with its module, in the module that
/// declares the external function and in another.
#[test]
fn hover_shows_external_with_its_module() {
    let log = "@external(js, \"./h.mjs\", \"hostLog\")\npub fn host_log(s: String) -> ()\n\nfn tagged(s: String) { host_log(s) }\n";
    let main = "import Log\n\nfn later() { Log.host_log }\n";
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/log.emel", log),
        ("/app/src/main.emel", main),
    ];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/log.emel", 3, 4)),
        "```emela\ntagged: fn(String) -> () uses { Io, Log.External }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 2, 4)),
        "```emela\nlater: fn() -> fn(String) -> () uses { Io, Log.External }\n```"
    );
    client.shutdown();
}

/// `[lsp.hover]`, `[type.rules]`: the capabilities the type of a value records, as a line
/// `capabilities: ...`: the variables of named items, the handler of an item without a name; and
/// the capabilities in the R of a closure by the same names.
#[test]
fn hover_shows_what_values_hold() {
    let src = "\
effect Db {
  fn query(q: String) -> Int
}

handler PrimaryDb: Db {
  fn query(q) { 1 }
}

handler ReplicaDb: Db {
  fn query(q) { 2 }
}

fn main() {
  with x = PrimaryDb, y = ReplicaDb {
    dbs = [x, y]
    f = || x.query(\"x\")
    n = f()
    ()
  }
  with PrimaryDb {
    with p = Db { () }
  }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 14, 4)),
        "```emela\ndbs: List[use Db]\ncapabilities: x, y\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 15, 4)),
        "```emela\nf: fn() -> Int uses { x }\n```"
    );
    // A value whose type cannot contain a capability records none.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 16, 4)),
        "```emela\nn: Int\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 20, 9)),
        "```emela\np: use Db\ncapabilities: p\n```"
    );
    client.shutdown();
}

/// `[lsp.hover]`: for an item without a name that opens a handler member, the line
/// `capabilities: ...` names the handler member as written without its arguments (`Files.Open`,
/// `fs.Open`, `Audit.Open` through a label), also on the right of `by`.
#[test]
fn hover_names_handler_member_items() {
    let src = "effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

effect Audit of Files

fn files() -> List[use ReadFile] uses { ReadFile } { [] }

fn open_in(fs: use Files) -> Int uses { Files, Audit } {
  a = with Files.Open(\"a\") {
    p = files()
    List.length(p)
  }
  b = with fs.Open(\"b\") {
    q = files()
    List.length(q)
  }
  c = with Audit.Open(\"c\") {
    r = files()
    List.length(r)
  }
  d = with ReadFile by fs.Open(\"d\") {
    s = files()
    List.length(s)
  }
  a + b + c + d
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 14, 4)),
        "```emela
p: List[use ReadFile]
capabilities: Files.Open
```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 18, 4)),
        "```emela
q: List[use ReadFile]
capabilities: fs.Open
```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 22, 4)),
        "```emela
r: List[use ReadFile]
capabilities: Audit.Open
```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 26, 4)),
        "```emela
s: List[use ReadFile]
capabilities: fs.Open
```"
    );
    client.shutdown();
}

/// `[lsp.hover]`, `[effect.use]`: the type of a capability value is shown as written, `use E`, and
/// the capabilities of the parameters in the R of a function by their names.
#[test]
fn hover_shows_capability_types() {
    let src = "\
effect Db {
  fn query(q: String) -> Int
}

fn sync_users(from: use Db, to: use Db) -> Int {
  from.query(\"a\") + to.query(\"b\")
}

fn pick(dbs: List[use Db]) -> Option[use Db] {
  dbs match {
    [db, ..] -> Some(db)
    _ -> None
  }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 4, 4)),
        "```emela\nsync_users: fn(use Db, use Db) -> Int uses { from, to }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 4, 15)),
        "```emela\nfrom: use Db\ncapabilities: from\n```"
    );
    let pick = text(client.hover("/app/src/main.emel", 8, 4));
    assert!(
        pick.starts_with("```emela\npick: fn(List[use Db]) -> Option[use Db]\n"),
        "{pick}"
    );
    client.shutdown();
}

/// Handler members (`[effect.decl]`, `[effect.with]`): a name bound by `with` is the capability
/// of the handler opened, `Files.Open` goes to the member's declaration, and the outline lists
/// handler members and inner handlers.
#[test]
fn handler_members_in_the_editor() {
    let src = "\
effect ReadFile {
  fn read(max: Int) -> Int
}

effect Files {
  handler Open(path: String): ReadFile
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }
}

fn count(path: String) -> Int {
  with f = Files.Open(path) {
    f.read(1)
  }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    let bound = text(client.hover("/app/src/main.emel", 16, 7));
    assert!(bound.starts_with("```emela\nf: use ReadFile"), "{bound}");
    let member = client
        .definition("/app/src/main.emel", 16, 18)
        .expect("a definition");
    assert_eq!(member.range.start, lsp::Position::new(5, 10));
    let symbols = client
        .document_symbols("/app/src/main.emel")
        .expect("symbols");
    let names = |s: &lsp::DocumentSymbol| -> Vec<String> {
        s.children
            .iter()
            .flatten()
            .map(|c| c.name.clone())
            .collect()
    };
    assert_eq!(names(&symbols[1]), ["Open"]);
    assert_eq!(names(&symbols[2]), ["Open"]);
    client.shutdown();
}

/// Suspending operations and handlers that leave Async (spec 8.4, 8.7). Operation types get
/// `suspend`, and handler names show their dependencies.
#[test]
fn hover_shows_suspend_and_async() {
    let src = "effect Clock {\n  suspend fn sleep(ms: Int) -> ()\n}\n\n@external(js, \"setTimeout\")\nsuspend fn set_timeout(ms: Int) -> ()\n\nhandler JsClock: Clock {\n  fn sleep(ms) {\n    set_timeout(ms)\n  }\n}\n\nfn main() {\n  clock <- Clock\n  with JsClock { clock.sleep(1) }\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 1, 14)),
        "```emela\nsleep: suspend fn(Int) -> ()\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 7, 10)),
        "```emela\nhandler JsClock: Clock\nuses { Async }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 15, 26)),
        "```emela\nsuspend fn(Int) -> () uses { Clock }\nuses { Clock }\n```"
    );
    // Async may remain in main's R (spec 8.3).
    assert_eq!(
        text(client.hover("/app/src/main.emel", 13, 4)),
        "```emela\nmain: fn() -> () uses { Async }\n```"
    );
    client.shutdown();
}

/// Stateful handlers and layers (spec 8.4, 8.5). A handler's name shows its fields, the E of
/// `init` and its dependencies; a layer's name shows its handlers in initialization order and
/// the unmet dependencies; `self` shows the handler value's type.
#[test]
fn hover_shows_stateful_handlers_and_layers() {
    let src = "error Down\n\neffect Config {\n  fn url() -> String\n}\n\neffect Users {\n  fn find(id: Int) -> String\n}\n\nfn connect(url: String) -> String fails Down { url }\n\nhandler DbUsers(conn: String): Users {\n  init {\n    config <- Config\n    Self(conn: connect(config.url()))\n  }\n  fn find(id) { self.conn }\n}\n\nlayer App {\n  DbUsers()\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 12, 10)),
        "```emela\nhandler DbUsers(conn: String): Users\ninit fails Down\nuses { Config }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 17, 16)),
        "```emela\nself: DbUsers\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 20, 7)),
        "```emela\nlayer App { DbUsers }\ninit fails Down\nuses { Config }\n```"
    );
    client.shutdown();
}

/// `[lsp.hover]`, `[effect.layer]`: hover on a parameterized layer displays its parameter list,
/// its handler member items without arguments (`Files.Open`, `fs.Scratch`), `init fails E` when
/// any item's init can fail, and `uses { R }` listing capability parameters by name.
#[test]
fn hover_shows_layer_parameters_and_member_items() {
    let src = "\
error OpenErr

effect ReadFile {
  fn read() -> String
}

effect ScratchFile {
  fn name() -> String
}

effect Files {
  handler Open(path: String): ReadFile fails OpenErr
  handler Scratch(): ScratchFile
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read() { self.path }
  }
  handler Scratch(): ScratchFile {
    fn name() { \"scratch\" }
  }
}

layer EmptyParens() {
  MemFiles
}

layer AppFiles(conf: String, fs: use Files) {
  MemFiles
  Files.Open(path: conf)
  fs.Scratch()
}

fn check_caps() -> String fails OpenErr {
  with outer = MemFiles {
    with AppFiles(conf: \"a.toml\", fs: outer) {
      with r = ReadFile { r.read() }
    }
  }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 25, 8)),
        "```emela\nlayer EmptyParens { MemFiles }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 29, 8)),
        "```emela\nlayer AppFiles(conf: String, fs: use Files) { MemFiles, Files.Open, fs.Scratch }\ninit fails OpenErr\nuses { fs }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 38, 11)),
        "```emela\nr: use ReadFile\ncapabilities: r\n```"
    );
    client.shutdown();
}

/// `[effect.handler]`: the hover on a handler shows the parameters of its init, a parameter of
/// init has its type, and a name in
/// the arguments of a `with` item goes to its definition.
#[test]
fn handler_init_arguments() {
    let src = "effect Kv {\n  fn get(key: String) -> String\n}\n\nconst NAME: String = \"KV\"\n\nhandler WorkerKv(binding: String): Kv {\n  init(binding: String, retries: Int) { Self(binding:) }\n  fn get(key) { self.binding }\n}\n\nfn main() {\n  kv <- Kv\n  with WorkerKv(binding: NAME, retries: 1) { kv.get(\"a\") }\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 6, 10)),
        "```emela\nhandler WorkerKv(binding: String): Kv\ninit(binding: String, retries: Int)\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 7, 8)),
        "```emela\nbinding: String\n```"
    );
    let def = client
        .definition("/app/src/main.emel", 13, 26)
        .expect("a definition");
    assert_eq!(def.range, range((4, 6), (4, 10)));
    client.shutdown();
}

/// Effects with type arguments (spec 8.1). The handler name shows `handler H: Cell[Int]`, a
/// capability shows `use Cell[Int]`, and an operation shows its type with the arguments substituted.
#[test]
fn hover_shows_effect_type_args() {
    let src = "effect Cell[S] {\n  fn get() -> S\n}\n\nhandler Zero: Cell[Int] {\n  fn get() { 0 }\n}\n\nfn read() -> Int uses { Cell[Int] } {\n  with cell = Cell[Int] {\n    cell.get()\n  }\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 4, 9)),
        "```emela\nhandler Zero: Cell[Int]\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 8)),
        "```emela\ncell: use Cell[Int]\ncapabilities: cell\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 10, 10)),
        "```emela\nfn() -> Int uses { cell }\n```"
    );
    client.shutdown();
}

/// Handlers with type parameters (`[lsp.hover]`, `[lsp.inlay-hint]`): the declaration shows its
/// type parameters, an item of a `with`, of a layer or the right of `by` shows them substituted
/// with the type arguments of that item, `self` has the handler applied to its type parameters,
/// and type arguments that are not written are shown after the handler's name.
#[test]
fn generic_handlers_in_hover_and_inlay_hints() {
    let src = "effect Cell[S] {
  fn get() -> S
}

effect Hits of Cell[Int]

handler Memory[S](value: S): Cell[S] {
  init(value: S) { Self(value:) }
  fn get() { self.value }
}

layer Both {
  Memory(value: \"a\")
}

fn read() -> Int uses { Cell[Int] } {
  c <- Cell[Int]
  c.get()
}

fn main() {
  with Memory(value: 1) { read() }
  with Memory[Int](value: 2) { read() }
  with Hits by Memory(value: 3) { () }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 6, 9)),
        "```emela\nhandler Memory[S](value: S): Cell[S]\ninit(value: S)\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 8, 14)),
        "```emela\nself: Memory[S]\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 12, 3)),
        "```emela\nhandler Memory[String](value: String): Cell[String]\ninit(value: String)\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 21, 8)),
        "```emela\nhandler Memory[Int](value: Int): Cell[Int]\ninit(value: Int)\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 23, 16)),
        "```emela\nhandler Memory[Int](value: Int): Cell[Int]\ninit(value: Int)\n```"
    );
    let hints: Vec<_> = client
        .inlay_hints(MAIN)
        .unwrap()
        .into_iter()
        .filter(|h| h.2.starts_with('['))
        .collect();
    let hint = |line, col, label: &str| (line, col, label.to_owned(), false);
    assert_eq!(
        hints,
        [
            hint(12, 8, "[String]"),
            hint(21, 13, "[Int]"),
            hint(23, 21, "[Int]"),
        ]
    );
    client.shutdown();
}

/// A handler of several effects is shown with its effects joined by `+`, and a capability of
/// several effects as `use A + B` (`[effect.handler]`, `[effect.use]`).
#[test]
fn hover_of_several_effects() {
    let src = "effect Cell[S] {\n  fn get() -> S\n}\n\neffect Log {\n  fn note(msg: String) -> ()\n}\n\nhandler Both: Log + Cell[Int] {\n  fn get() { 0 }\n  fn note(msg) { () }\n}\n\nfn read(tx: use Cell[Int] + Log) -> Int {\n  tx.note(\"a\")\n  tx.get()\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 8, 9)),
        "```emela\nhandler Both: Log + Cell[Int]\n```"
    );
    assert!(text(client.hover("/app/src/main.emel", 13, 8)).contains("tx: use Cell[Int] + Log"),);
    client.shutdown();
}

/// A uses clause mixing effects and set type parameters (spec 8.3). Inside `with` the listed effect
/// is visible; outside it only the set type parameter remains.
#[test]
fn hover_shows_mixed_effect_sets() {
    let src = "effect Quiet {\n  fn hush() -> ()\n}\n\nhandler Silent: Quiet {\n  fn hush() { () }\n}\n\nfn run[R](f: fn() -> () uses { Quiet, R }) -> () uses { R } {\n  with Silent { f() }\n}\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 8, 4)),
        "```emela\nrun: ∀ R, E(f). fn(fn() -> () fails E(f) uses { Quiet, R }) -> () fails E(f) uses { R }\n```"
    );
    // The call expression's R includes the set type parameter.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 17)),
        "```emela\n()\nfails E(f)\nuses { Quiet, R }\n```"
    );
    // Outside `with`, Quiet is gone.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 3)),
        "```emela\n()\nfails E(f)\nuses { R }\n```"
    );
    client.shutdown();
}

/// Hover on a handler whose init takes capability parameters lists those sets by parameter name in
/// `uses { ... }`, without colliding with the handler's type parameters (`[lsp.hover]`, #1067,
/// #1074). Inside an inner handler, the outer handler's type parameters are shown by name.
#[test]
fn hover_in_handler_init_and_inner_handlers() {
    let src = "effect Files {
  fn size() -> Int
}

effect Log {
  fn info(m: String) -> ()
}

handler Plain(n: Int): Log {
  init(fs: use Files) { Self(n: fs.size()) }
  fn info(m) { () }
}

effect ReadFile {
  fn read() -> Int
}

effect Cell[A] {
  fn get() -> A
}

effect Store[A] {
  handler Open(key: A): ReadFile
}

handler Wrap[A](inner: use ReadFile, key: A): ReadFile {
  init(s: use Store[A], key: A) {
    c <- Cell[A]
    _ = c.get()
    Self(inner: s.Open(key), key:)
  }

  fn read() { self.inner.read() }
}

effect Maker[A] {
  handler Make(key: A): ReadFile
}

handler Gen[A]: Maker[A] {
  handler Make(key: A): ReadFile {
    init(key: A) {
      k = key
      Self(key: k)
    }

    fn read() { 0 }
  }
}

fn use_wrap(store: use Store[Int]) -> Int uses { store, Cell[Int] } {
  with w = Wrap(s: store, key: 1) { w.read() }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    // Non-generic handler: init capability parameter is named `fs`, not `'0`.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 8, 9)),
        "```emela\nhandler Plain(n: Int): Log\ninit(fs: use Files)\nuses { fs }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 8)),
        "```emela\nfs: use Files\ncapabilities: fs\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 40)),
        "```emela\nInt\nuses { fs }\n```"
    );
    // Generic handler: `uses` names both `Cell[A]` (type param `A`) and `s` (init cap param).
    assert_eq!(
        text(client.hover("/app/src/main.emel", 25, 9)),
        "```emela\nhandler Wrap[A](inner: use ReadFile, key: A): ReadFile\ninit(s: use Store[A], key: A)\nuses { Cell[A], s }\n```"
    );
    // On a `with` item: type arguments are substituted, init capability param keeps its name.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 51, 12)),
        "```emela\nhandler Wrap[Int](inner: use ReadFile, key: Int): ReadFile\ninit(s: use Store[Int], key: Int)\nuses { Cell[Int], s }\n```"
    );
    // Inside `Wrap[A]`'s init: `s.Open` shows `A` for the type param and `s` for the cap set.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 29, 19)),
        "```emela\nfn(A) -> use ReadFile uses { s }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 29, 25)),
        "```emela\nkey: A\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 26, 7)),
        "```emela\ns: use Store[A]\ncapabilities: s\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 26, 25)),
        "```emela\nkey: A\n```"
    );
    // Inside an inner handler of `Gen[A]`: `A` is named by the outer handler's type parameter.
    assert_eq!(
        text(client.hover("/app/src/main.emel", 41, 10)),
        "```emela\nkey: A\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 42, 6)),
        "```emela\nk: A\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 42, 11)),
        "```emela\nkey: A\n```"
    );
    client.shutdown();
}

/// Hover on a handler or a layer also shows captures(H) (`[type.rules]`, `[lsp.hover]`): the
/// capabilities that the arguments of the init give, by the parameter of init, although no operation
/// of them is called.
#[test]
fn hover_shows_the_captured_capabilities() {
    let src = "effect Files {
  fn size() -> Int
}

handler Sized(files: use Files): Files {
  init(fs: use Files) { Self(files: fs) }
  fn size() { 0 }
}

layer App(source: use Files) {
  Sized(fs: source)
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(client.hover("/app/src/main.emel", 4, 9)),
        "```emela\nhandler Sized(files: use Files): Files\ninit(fs: use Files)\nuses { fs }\n```"
    );
    assert_eq!(
        text(client.hover("/app/src/main.emel", 9, 7)),
        "```emela\nlayer App(source: use Files) { Sized }\nuses { source }\n```"
    );
    client.shutdown();
}

/// At an item, the capabilities that the type arguments bring are shown by the parameter of init
/// that gives them; a plain argument brings none.
#[test]
fn hover_shows_the_capabilities_captured_through_type_arguments() {
    let src = "effect Files {
  fn size() -> Int
}

effect Cell[A] {
  fn read() -> A
}

handler Keep[A](v: A, files: use Files): Cell[A] {
  init(first: A, fs: use Files) { Self(v: first, files: fs) }
  fn read() { self.v }
}

fn both(a: use Files, b: use Files) {
  with x = Keep(first: a, fs: b) { 0 }
}

fn one(b: use Files) {
  with x = Keep(first: 1, fs: b) { 0 }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let mut uses = |line, column| match client
        .hover("/app/src/main.emel", line, column)
        .map(|h| h.contents)
    {
        Some(lsp::HoverContents::Markup(m)) => m
            .value
            .lines()
            .find(|l| l.starts_with("uses"))
            .map(str::to_string),
        other => panic!("{other:?}"),
    };
    assert_eq!(uses(8, 9).as_deref(), Some("uses { fs }"));
    assert_eq!(uses(14, 12).as_deref(), Some("uses { fs, first }"));
    assert_eq!(uses(18, 12).as_deref(), Some("uses { fs }"));
    client.shutdown();
}

/// A pure fn is shown with `pure` where a suspend fn has `suspend` (`[lsp.hover]`), also one
/// declared with `uses {}` (W5001).
#[test]
fn hover_shows_pure_fn() {
    let src = "@external(js, \"Math.sin\")\npure fn sin(x: Float) -> Float\n\n@external(js, \"Math.cos\")\nfn cos(x: Float) -> Float uses {}\n\n@external(js, \"Math.random\")\nfn random() -> Float\n";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let text = |hover: Option<lsp::Hover>| match hover.map(|h| h.contents) {
        Some(lsp::HoverContents::Markup(m)) => m.value,
        other => panic!("{other:?}"),
    };
    for (at, expected) in [
        ((1, 9), "sin: pure fn(Float) -> Float"),
        ((4, 4), "cos: pure fn(Float) -> Float"),
        ((7, 4), "random: fn() -> Float uses { Io, Main.External }"),
    ] {
        assert_eq!(
            text(client.hover("/app/src/main.emel", at.0, at.1)),
            format!("```emela\n{expected}\n```")
        );
    }
    client.shutdown();
}

/// What a hover shows, without the fence, and its range.
fn shown(hover: Option<lsp::Hover>) -> Option<(String, lsp::Range)> {
    let hover = hover?;
    let lsp::HoverContents::Markup(contents) = hover.contents else {
        panic!("{:?}", hover.contents);
    };
    let text = contents.value.strip_prefix("```emela\n").unwrap();
    // The documentation follows the block.
    let (text, _) = text.split_once("\n```").unwrap();
    Some((text.to_owned(), hover.range.unwrap()))
}

/// The range of `name` in the first line of `src` that contains `line`.
fn name_in(src: &str, line: &str, name: &str) -> lsp::Range {
    let (row, text) = src
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains(line))
        .unwrap_or_else(|| panic!("no line {line}"));
    let start = text.find(line).unwrap() + line.find(name).unwrap();
    range(
        (row as u32, start as u32),
        (row as u32, (start + name.len()) as u32),
    )
}

/// A name that refers to a definition shows the definition wherever it is written, with the range
/// of the name, and not the type of the expression around it (`[lsp.hover]`, issue #1419): in an
/// import, a `fails` clause, a type, a pattern, an item of a `with` or a layer, and an effect
/// alias.
#[test]
fn hover_on_names_that_refer_to_definitions() {
    let shapes = "\
pub type Pt(x: Int)

pub enum Color {
  Red
  Tint(level: Int)
}

pub error Boom(why: String)

pub effect Log {
  fn log(msg: String) -> ()
}

pub handler Quiet(tag: String): Log {
  init(tag: String) { Self(tag:) }
  fn log(msg) { () }
}

pub layer Base { Quiet(tag: \"a\") }

pub fn twice(n: Int) -> Int { n * 2 }

pub const LIMIT = 3
";
    let src = "\
import Shapes.{Base, Boom, Color, LIMIT, Log, Pt, Quiet, Red, Tint, twice}

layer Both { Quiet(tag: \"b\") }

fn level(color: Color) -> Int fails Boom {
  color match {
    Red -> fail Boom(why: \"red\")
    Tint(n) -> twice(n)
  }
}

fn run() -> Int {
  with Quiet(tag: \"c\") {
    log <- Log
    log.log(\"a\")
  }
  with Base() {
    log <- Log
    log.log(\"b\")
  }
  corner: Pt = Pt(x: LIMIT)
  level(Color.Red) escape { Boom(_) -> corner.x }
}
";
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", src),
        ("/app/src/shapes.emel", shapes),
    ];
    assert_no_errors(&files);
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let mut hover = |line: &str, name: &str| {
        let start = name_in(src, line, name).start;
        shown(client.hover("/app/src/main.emel", start.line, start.character))
            .unwrap_or_else(|| panic!("no hover: {name} in {line}"))
    };
    let quiet = "handler Quiet(tag: String): Log\ninit(tag: String)";
    let import = src.lines().next().unwrap();
    for (line, name, expected) in [
        (import, "Base", "layer Base { Quiet }"),
        (import, "Boom", "Boom: fn(String) -> Boom"),
        (import, "Color", "enum Color"),
        (import, "LIMIT", "LIMIT: Int"),
        (import, "Log", "effect Log"),
        (import, "Pt", "type Pt"),
        (import, "Quiet", quiet),
        (import, "Red", "Red: Color"),
        (import, "Tint", "Tint: fn(Int) -> Color"),
        (import, "twice", "twice: fn(Int) -> Int"),
        ("Both { Quiet", "Quiet", quiet),
        ("-> Int fails Boom", "Int", "type Int"),
        ("fails Boom", "Boom", "Boom: fn(String) -> Boom"),
        ("Red ->", "Red", "Red: Color"),
        ("Tint(n)", "Tint", "Tint: fn(Int) -> Color"),
        ("with Quiet", "Quiet", quiet),
        ("<- Log", "Log", "effect Log"),
        ("with Base", "Base", "layer Base { Quiet }"),
        ("corner: Pt", "Pt", "type Pt"),
        ("Color.Red", "Color", "enum Color"),
        ("Boom(_)", "Boom", "Boom: fn(String) -> Boom"),
    ] {
        let named = name_in(src, line, name);
        assert_eq!(
            hover(line, name),
            (expected.to_owned(), named),
            "{name} in {line}"
        );
    }
    // `Color.Red` as a whole is an expression that names the variant.
    let whole = name_in(src, "Color.Red", "Color.Red");
    assert_eq!(hover("Color.Red", "Red"), ("Red: Color".to_owned(), whole));
    client.shutdown();
}

/// A name with the name of its module before it is shown as it is without (`[lsp.hover]`), at the
/// last name of the path: the type arguments of an item are substituted, and a built-in handler
/// with the name of its effect is the handler where the item opens it (`[module.resolution]`).
#[test]
fn hover_on_names_after_a_module() {
    let lib = "\
pub effect Cell[S] {
  fn get() -> S
}

pub handler Memory[S](value: S): Cell[S] {
  init(value: S) { Self(value:) }
  fn get() { self.value }
}

pub enum Color {
  Red
}
";
    let src = "\
import Lib
import Std.Semaphore.{Semaphore}
import Std.State

effect Hits of Lib.Cell[Int]

effect Total of State.State[Int]

pub layer Kept { Lib.Memory(value: \"a\") }

fn one(color: Lib.Color) -> Int {
  color match { Lib.Red -> 1 }
}

fn main() {
  with cell = Lib.Memory(value: 1) { cell.get() }
  hits <- Hits
  with Hits by Lib.Memory(value: 2) { hits.get() }
  with total = State.State(3) { total.get() }
  total2 <- Total
  with Total by State.State(4) { total2.get() }
  with line = Semaphore(permits: 5) { line.available() }
  [Lib.Red].map(|Lib.Red| 1)
  one(Lib.Red)
}
";
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/main.emel", src),
        ("/app/src/lib.emel", lib),
    ];
    assert_no_errors(&files);
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let memory =
        |ty: &str| format!("handler Memory[{ty}](value: {ty}): Cell[{ty}]\ninit(value: {ty})");
    let state = "handler State[Int]: State[Int]\ninit(initial: Int)".to_owned();
    for (line, name, expected) in [
        ("Kept { Lib.Memory", "Memory", memory("String")),
        ("color: Lib.Color", "Color", "enum Color".to_owned()),
        ("{ Lib.Red ->", "Red", "Red: Color".to_owned()),
        ("cell = Lib.Memory", "Memory", memory("Int")),
        ("by Lib.Memory", "Memory", memory("Int")),
        ("State.State(3)", ".State", state.clone()),
        ("State.State(4)", ".State", state),
        (
            "= Semaphore(",
            "Semaphore",
            "handler Semaphore: Semaphore\ninit(permits: Int)".to_owned(),
        ),
        ("|Lib.Red|", "Red", "Red: Color".to_owned()),
    ] {
        // `.State` is the second `State` of `State.State`.
        let mut named = name_in(src, line, name);
        named.start.character += name.starts_with('.') as u32;
        for character in [named.start.character, named.end.character - 1] {
            let hover = client.hover("/app/src/main.emel", named.start.line, character);
            assert_eq!(
                shown(hover),
                Some((expected.clone(), named)),
                "{name} in {line}"
            );
        }
    }
    // The name of the module is not that of the handler.
    let at = name_in(src, "cell = Lib.Memory", "Lib").start;
    let hover = client.hover("/app/src/main.emel", at.line, at.character);
    assert_eq!(shown(hover).unwrap().0, "Int");
    client.shutdown();
}

/// A name of a type parameter is that of the definition around it (`[type.inference]`), also in the
/// type arguments of an item (`[effect.with]`), in the default function of a trait and in the
/// functions of an impl, where the handler and the trait name others.
#[test]
fn hover_names_the_type_parameters_around() {
    let src = "\
effect Two[K, V] {
  fn first() -> K
  fn second() -> V
}

effect Db {
  fn query(q: String) -> Int
}

handler Kept[K, V](k: K, v: V): Two[K, V] {
  init(k: K, v: V) { Self(k:, v:) }
  fn first() { self.k }
  fn second() { self.v }
}

fn swapped[X, Y](x: X, y: Y) -> (Y, X) {
  with t = Kept(k: y, v: x) { (t.first(), t.second()) }
}

handler Asks[S](val: S, db: use Db): Two[S, Int] {
  init(val: S, db: use Db) {
    with t = Kept(k: [val], v: db) { t.second().query(\"a\") }
    Self(val:, db:)
  }
  fn first() { self.val }
  fn second() {
    with t = Kept(k: self.db, v: self.val) { t.first().query(\"b\") }
  }
}

trait Shows {
  fn shows(self) -> String
  fn twice(self) -> String {
    both = (self, self)
    (one, _) = both
    one.shows()
  }
}

type Box[A](val: A)

impl Box[A: Shows]: Shows {
  fn shows(self) {
    inner = self.val
    inner.shows()
  }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    assert_no_errors(&files);
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    for (line, name, expected) in [
        (
            "Kept(k: y",
            "Kept",
            "handler Kept[Y, X](k: Y, v: X): Two[Y, X]\ninit(k: Y, v: X)",
        ),
        (
            "Kept(k: [val]",
            "Kept",
            "handler Kept[List[S], use Db](k: List[S], v: use Db): Two[List[S], use Db]\n\
             init(k: List[S], v: use Db)\nuses { v }",
        ),
        (
            "Kept(k: self.db",
            "Kept",
            "handler Kept[use Db, S](k: use Db, v: S): Two[use Db, S]\n\
             init(k: use Db, v: S)\nuses { k }",
        ),
        ("both = (", "both", "both: (Self, Self)"),
        ("(one, _)", "one", "one: Self"),
        ("shows(self) {", "self", "self: Box[A]"),
        ("inner = ", "inner", "inner: A"),
        ("= self.val", "self", "self: Box[A]"),
    ] {
        let named = name_in(src, line, name);
        let hover = client.hover(
            "/app/src/main.emel",
            named.start.line,
            named.start.character,
        );
        assert_eq!(shown(hover), Some((expected.to_owned(), named)), "{line}");
    }
    client.shutdown();
}

/// What a `for` is lowered to is not written (`[fn.loop]`): its word and the places between its
/// parts show the `for`, and the names of its right side have their own type and documentation.
#[test]
fn hover_in_a_for() {
    let src = "\
import Std.Generator.{Yield}

## Some numbers.
fn numbers(out: use Yield[Int, ()]) -> () { out.yield(1) }

fn from(start: Int) -> fn(use Yield[Int, ()]) -> () {
  |to| to.yield(start)
}

fn main() {
  for n <- numbers { if n > 3 { break } }
  for n <- from(2) { _ = dbg(n) }
  for n <- |to| {
    one = 1
    to.yield(one)
  } { _ = dbg(n) }
}
";
    let files = [("/app/Pome.toml", ""), ("/app/src/main.emel", src)];
    assert_no_errors(&files);
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let first = "for n <- numbers { if n > 3 { break } }";
    for (line, name, expected, of) in [
        (first, "for", "()", first),
        (first, "n ", "n: Int", "n"),
        (first, "<-", "()", first),
        (
            first,
            "numbers",
            "numbers: fn(use Yield[Int, ()]) -> () uses { out }",
            "numbers",
        ),
        (
            "from(2)",
            "(",
            "fn(use Yield[Int, ()]) -> ()\ncapabilities: any",
            "from(2)",
        ),
        ("one = 1", "one", "one: Int", "one"),
        ("yield(one)", "one", "one: Int", "one"),
    ] {
        let at = name_in(src, line, name).start;
        let hover = client.hover("/app/src/main.emel", at.line, at.character);
        let of = name_in(src, line, of);
        assert_eq!(shown(hover), Some((expected.to_owned(), of)), "{name}");
    }
    let at = name_in(src, first, "numbers").start;
    let hover = client.hover("/app/src/main.emel", at.line, at.character);
    let lsp::HoverContents::Markup(contents) = hover.unwrap().contents else {
        panic!()
    };
    assert!(
        contents.value.ends_with("---\n\nSome numbers."),
        "{}",
        contents.value
    );
    client.shutdown();
}

/// After an effect and a module of one name, `with` offers the handler members of the effect and the
/// handlers of the module (`[lsp.completion]`).
#[test]
fn members_of_an_effect_and_a_module_of_one_name() {
    let src = "import Store\n\neffect Reader {\n  fn read() -> Int\n}\n\neffect Store {\n  handler Open(n: Int): Reader\n}\n\nfn main() {\n  with Store.Live { () }\n}\n";
    let store = "pub effect Quiet {\n  fn hush() -> ()\n}\n\npub handler Live: Quiet {\n  fn hush() { () }\n}\n";
    let main = "/app/src/main.emel";
    let files = [
        ("/app/Pome.toml", ""),
        ("/app/src/store.emel", store),
        (main, src),
    ];
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    client.open(main, 1, src);
    client.change(main, 2, &src.replace("Store.Live", "Store."));
    let column = "  with Store.".len() as u32;
    let items = client.complete(main, 11, column).unwrap();
    let labels = super::labels(&items);
    for name in ["Open", "Live"] {
        assert!(labels.contains(&name), "{name}: {labels:?}");
    }
}

/// Experimental `dyn-handler` (`[lsp.hover]`, `[lsp.symbol]`, `[lsp.completion]`): the name of a
/// `dyn handler` shows its parameters, effects and E, written or inferred, the outline has what
/// its `provide` implements, and the members are offered where an item can open one.
#[test]
fn dyn_handlers_in_the_editor() {
    let src = r#"error Boom

effect Reader {
  fn read(max: Int) -> Int
}

effect Logger {
  fn info(msg: String) -> ()
}

effect Files {
  handler Fixed: Reader
  dyn handler Open(path: String) -> Reader fails Boom
}

pub dyn handler MemFiles[S](extra: S, size: Int) -> Files {
  base = if size < 0 { fail Boom } else { size }
  log <- Logger
  log.info("open")
  provide {
    handler Fixed {
      fn read(max) { max + base }
    }
    dyn handler Open(path) {
      provide {
        fn read(max) { max + path.length() }
        release { () }
      }
    }
  }
}

fn count(fs: use Files) -> Int fails Boom {
  with r = fs.Open("a") {
    r.read(1)
  }
}
"#;
    let manifest = "[experimental]\ndyn-handler = true\n";
    let files = [("/app/Pome.toml", manifest), ("/app/src/main.emel", src)];
    let main = "/app/src/main.emel";
    let mut client = Client::initialize(&files, Some("/app"), Typecheck::default);
    let at = |text: &str, offset: usize| {
        let before = &text[..offset];
        let line = before.matches('\n').count() as u32;
        let column = before.rsplit('\n').next().unwrap().len() as u32;
        (line, column)
    };
    for (needle, expected) in [
        (
            "MemFiles[S]",
            "dyn handler MemFiles[S](extra: S, size: Int) -> Files fails Boom\nuses { Logger }",
        ),
        ("Open(path) {", "dyn handler Open(path: String) -> Reader"),
        ("Fixed {", "handler Fixed: Reader"),
        ("path) {", "path: String"),
    ] {
        let (line, column) = at(src, src.find(needle).unwrap());
        let shown = shown(client.hover(main, line, column)).map(|(text, _)| text);
        assert_eq!(shown.as_deref(), Some(expected), "{needle}");
    }

    let symbols = client.document_symbols(main).expect("symbols");
    let names = |s: &lsp::DocumentSymbol| -> Vec<String> {
        s.children
            .iter()
            .flatten()
            .map(|c| c.name.clone())
            .collect()
    };
    let handler = symbols.iter().find(|s| s.name == "MemFiles").unwrap();
    assert_eq!(names(handler), ["Fixed", "Open"]);
    assert_eq!(names(&handler.children.as_ref().unwrap()[1]), ["read"]);

    client.open(main, 1, src);
    let item = r#"with r = fs.Open("a")"#;
    for (version, (old, new, offered)) in [
        (item, "with r = fs.~", &["Fixed", "Open"][..]),
        (item, "with Files.~", &["Fixed", "Open"]),
        (item, "with Reader by fs.~", &["Fixed", "Open"]),
        (
            "fn count",
            "layer L { Files.~ }\n\nfn count",
            &["Fixed", "Open"],
        ),
        ("r.read(1)", "fs.~", &[]),
    ]
    .into_iter()
    .enumerate()
    {
        let text = src.replacen(old, new, 1);
        let (line, column) = at(&text, text.find('~').unwrap());
        client.change(main, version as i32 + 2, &text.replace('~', ""));
        let items = client.complete(main, line, column).unwrap();
        assert_eq!(super::labels(&items), offered, "{new}");
    }
    // `provide` is a word of the body of a `dyn handler`, and only effects follow `->`.
    for (version, (old, new, has, has_not)) in [
        ("  provide {", "  ~\n  provide {", "provide", "Fixed"),
        ("r.read(1)", "~", "r", "provide"),
        (") -> Files {", ") -> ~ {", "Files", "Int"),
        ("handler Fixed: Reader", "handler Fixed: ~", "Reader", "Int"),
    ]
    .into_iter()
    .enumerate()
    {
        let text = src.replacen(old, new, 1);
        let (line, column) = at(&text, text.find('~').unwrap());
        client.change(main, version as i32 + 10, &text.replace('~', ""));
        let items = client.complete(main, line, column).unwrap();
        let labels = super::labels(&items);
        assert!(labels.contains(&has), "{new}: {labels:?}");
        assert!(!labels.contains(&has_not), "{new}: {labels:?}");
    }
    client.shutdown();
}
