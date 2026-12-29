//! `[lsp.rename]`: the edits of a renaming give a program that still checks.

use std::path::Path;

use emela_driver::{Analysis, Frontend, Input, MemoryFiles, RenameError, TypedProgram, check};
use line_index::TextSize;

type Typecheck = emela_driver::Typecheck;

const MAIN: &str = "/app/src/main.emel";

fn checked(main: &str) -> (Analysis, TypedProgram) {
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, main)]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (analysis, program) = check(&fs, &input, &mut Typecheck::default());
    assert!(!analysis.has_errors(), "{main}\n{:?}", analysis.diagnostics);
    (analysis, program.unwrap())
}

/// `marked` has a `$` before each place where one name can be renamed. The renaming to `new_name`
/// gives the same program from all of them: the new name is at every `$`, and `shorthands` are
/// replaced. A shorthand `x:` whose label is the name, and whose variable is not, has no `$`: a
/// renaming that starts there is that of the variable.
fn renames(marked: &str, new_name: &str, shorthands: &[(&str, &str)]) {
    let source = marked.replace('$', "");
    let name: String = marked[marked.find('$').unwrap() + 1..]
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .collect();
    let mut expected = marked.replace(&format!("${name}"), new_name);
    for (from, to) in shorthands {
        assert_eq!(expected.matches(from).count(), 1, "{from} in {expected}");
        expected = expected.replace(from, to);
    }
    let (analysis, program) = checked(&source);
    checked(&expected);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    for (before, (at, _)) in marked.match_indices('$').enumerate() {
        let offset = TextSize::try_from(at - before).unwrap();
        let edits = Typecheck::rename(&program, &analysis, file, offset, new_name).unwrap();
        let mut text = source.clone();
        for (target, new_text) in edits.iter().rev() {
            assert_eq!(target.file, file);
            text.replace_range(std::ops::Range::<usize>::from(target.range), new_text);
        }
        assert_eq!(text, expected, "from the `$` number {before} of {marked}");
    }
}

/// The shorthand `x:` of a variable is written with its label, wherever an argument or a field
/// pattern can be.
#[test]
fn a_shorthand_keeps_its_label() {
    renames(
        "type Pt(x: Int, y: Int)

fn sum(p: Pt) -> Int {
  Pt($x:, y:) = p
  Pt($x:, ..p).x + $x + y
}

fn main() {
  _ = dbg(sum(Pt(x: 1, y: 2)))
}
",
        "k",
        &[("(k:, y:)", "(x: k, y:)"), ("(k:, ..p)", "(x: k, ..p)")],
    );
    renames(
        "effect Log {
  fn log(msg: String) -> ()
}

effect Audit of Log

handler Tagged(tag: String): Log {
  init(tag: String) { Self(tag:) }
  fn log(msg) { _ = dbg(self.tag) }
}

fn main() {
  $tag = \"a\"
  with Tagged($tag:), Audit by Tagged($tag # The name of the log.
    :) {
    log <- Log
    audit <- Audit
    log.log($tag)
    audit.log($tag)
  }
}
",
        "name",
        &[
            ("with Tagged(name:)", "with Tagged(tag: name)"),
            (
                "by Tagged(name # The name of the log.\n    :)",
                "by Tagged(tag # The name of the log.\n    : name)",
            ),
        ],
    );
}

/// `[fn.args]`: the label of an argument is the name of the parameter, whatever is called. The
/// names that an impl and a handler give the parameters are their own.
#[test]
fn a_parameter_is_renamed_with_its_labels() {
    // A function, also as a method.
    renames(
        "type Box(n: Int)

fn scale(b: Box, $by: Int) -> Int { b.n * $by }

fn main() {
  by = 3
  b = Box(n: 1)
  _ = dbg([scale(b, by:), scale($by: 1, b:), b.scale($by: by), b |> scale($by: 4)])
}
",
        "k",
        &[("scale(b, by:)", "scale(b, k: by)")],
    );
    // A function of a trait.
    renames(
        "type Box(n: Int)

trait Grow {
  fn grow(self, $by: Int) -> Int
  fn twice(self, by: Int) -> Int { self.grow($by: self.grow(by:)) }
}

impl Box: Grow {
  fn grow(self, by) { self.n + by }
}

fn main() {
  b = Box(n: 1)
  _ = dbg([b.grow($by: 1), Grow.grow(b, $by: 2), b.twice(by: 3)])
}
",
        "k",
        &[("grow(by:)", "grow(k: by)")],
    );
    // An operation of an effect.
    renames(
        "effect Step {
  fn step($by: Int) -> Int
}

handler Double: Step {
  fn step(by) { by * 2 }
}

fn main() {
  by = 3
  with Double {
    step <- Step
    _ = dbg([step.step(by:), step.step($by: 2)])
  }
}
",
        "k",
        &[("step(by:)", "step(k: by)")],
    );
    // A local fn. In its body, `by:` is the label and the variable: both are renamed.
    renames(
        "fn main() {
  fn local($by: Int, times: Int) -> Int {
    if times == 0 { 0 } else { $by + local($by:, times: times - 1) }
  }
  by = 3
  _ = dbg([local(by:, times: 1), local($by: 1, times: 2)])
}
",
        "k",
        &[("local(by:, times: 1)", "local(k: by, times: 1)")],
    );
    // The init of a handler, and a layer.
    let handler = "effect Log {
  fn log(msg: String) -> ()
}

effect Audit of Log

handler Tagged(tag: String): Log {
  init(%tag: String) { Self(%tag:) }
  fn log(msg) { _ = dbg(self.tag) }
}

layer Live(@tag: String) {
  Tagged(@tag:)
}

fn main() {
  tag = \"a\"
  with Tagged(tag:), Audit by Tagged(%tag: \"b\") {
    log <- Log
    audit <- Audit
    log.log(\"c\")
    audit.log(\"d\")
  }
  with Live(tag:) {
    log <- Log
    log.log(\"e\")
  }
}
";
    renames(
        &handler.replace('@', "").replace('%', "$"),
        "k",
        &[
            ("Self(k:)", "Self(tag: k)"),
            ("  Tagged(tag:)\n", "  Tagged(k: tag)\n"),
            ("with Tagged(tag:)", "with Tagged(k: tag)"),
        ],
    );
    renames(
        &handler.replace('%', "").replace('@', "$"),
        "k",
        &[
            ("  Tagged(k:)\n", "  Tagged(tag: k)\n"),
            ("with Live(tag:)", "with Live(k: tag)"),
        ],
    );
}

/// `[fn.loop]`: the shorthand of a loop expression is the variable outside, which gives the
/// initial value, and the parameter, whose name the labels of the calls in the body are.
#[test]
fn the_shorthand_of_a_loop_is_two_names() {
    renames(
        "fn count(n: Int) -> Int {
  loop go(n:, $acc: 0) {
    if n > 0 { go(n: n - 1, $acc:) } else { loop add($acc:) { if acc > 9 { acc } else { add(acc: acc + 1) } } }
  }
}

fn main() { _ = dbg(count(3)) }
",
        "k",
        &[("add(k:)", "add(acc: k)")],
    );
    let text = "fn count(@n: Int) -> Int {
  loop go(@n:, acc: 0) {
    if %n == 0 { acc } else { go(acc: acc + %n, %n: %n - 1) }
  }
}

fn main() { _ = dbg(count(@n: 3)) }
";
    renames(
        &text.replace('%', "").replace('@', "$"),
        "k",
        &[("go(k:, acc: 0)", "go(n: k, acc: 0)")],
    );
    renames(
        &text.replace('@', "").replace('%', "$"),
        "k",
        &[("go(n:, acc: 0)", "go(k: n, acc: 0)")],
    );
}

/// `[effect.handler]`: a handler member is renamed with the handlers that implement it and the
/// places that open it, also through a capability. The init of such a handler has the same
/// parameter names (E4011).
#[test]
fn a_handler_member_is_renamed_where_it_is_opened() {
    let text = "effect Reader {
  fn read() -> String
}

effect Files {
  handler @Open(%path: String): Reader
}

handler Mem: Files {
  handler @Open(path: String): Reader {
    init(%path: String) { Self(%path:) }
    fn read() { self.path }
  }
}

handler Twice(one: use Reader, other: use Reader): Reader {
  init(files: use Files, path: String) {
    Self(one: files.@Open(path:), other: files.@Open(%path: \"b\"))
  }
  fn read() { self.one.read() }
}

fn main() {
  path = \"a\"
  with files = Mem {
    with files.@Open(path:), Twice(files, path: \"c\") {
      reader <- Reader
      _ = dbg(reader.read())
    }
  }
  with Mem {
    with reader = Files.@Open(%path: \"d\") { _ = dbg(reader.read()) }
  }
}
";
    renames(&text.replace('%', "").replace('@', "$"), "Load", &[]);
    renames(
        &text.replace('@', "").replace('%', "$"),
        "at",
        &[
            ("Self(at:)", "Self(path: at)"),
            ("one: files.Open(path:)", "one: files.Open(at: path)"),
            ("with files.Open(path:)", "with files.Open(at: path)"),
        ],
    );
}

/// The name that is renamed is the one at the position, and not the range around it: a pattern in
/// place of a parameter, or the source of a `for`.
#[test]
fn the_name_at_the_position_is_renamed() {
    renames(
        "import Std.Generator.{Yield}

fn both(out: use Yield[Int, ()], $n: Int) -> () {
  out.yield($n)
}

fn main() {
  _ = dbg([(1, 2)].fold(0, |acc, (_, n)| acc + n))
  n = 1
  for x <- |out| both(out, n:) { _ = dbg(x) }
}
",
        "k",
        &[("both(out, n:)", "both(out, k: n)")],
    );
}

/// The `self` of a handler is not renamed, as that of an impl is not.
#[test]
fn self_is_not_renamed() {
    let text = "effect Log {
  fn log(msg: String) -> ()
}

handler Tagged(tag: String): Log {
  init(tag: String) { Self(tag:) }
  release { _ = dbg(self.tag) }
  fn log(msg) { _ = dbg(self.tag) }
}

type Box(n: Int)

impl Box: Eq {
  fn eq(self, other) { self.n == other.n }
}

fn main() {
  with Tagged(\"a\") {
    log <- Log
    log.log(\"b\")
  }
}
";
    let (analysis, program) = checked(text);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    for (at, _) in text.match_indices("self") {
        let at = TextSize::try_from(at).unwrap();
        assert_eq!(
            Typecheck::prepare_rename(&program, &analysis, file, at),
            None
        );
        for new_name in ["me", "Me"] {
            assert_eq!(
                Typecheck::rename(&program, &analysis, file, at, new_name),
                Err(RenameError::NotRenamable)
            );
        }
    }
}

/// An init is renamed along with its handler member, whichever of them the renaming starts from.
/// It is refused if a use of the parameter would come to read a variable that the init binds, or
/// a use of a function the parameter: the names would match again, so that no error shows it.
#[test]
fn an_init_keeps_what_it_reads() {
    let main = |init: &str| {
        format!(
            "effect Reader {{
  fn read() -> String
}}

effect Files {{
  handler Open($path: String): Reader
}}

fn key() -> String {{ \"key\" }}

handler Plain: Files {{
  handler Open(path: String): Reader {{
    init($path: String) {{ Self(path: $path) }}
    fn read() {{ self.path }}
  }}
}}

handler Mem: Files {{
  handler Open(path: String): Reader {{
    init($path: String) {{
      {init}
    }}
    fn read() {{ self.path }}
  }}
}}

fn open(files: use Files) -> String {{
  with reader = files.Open($path: \"a\") {{ reader.read() }}
}}

fn main() {{
  with files = Mem {{ _ = dbg(open(files)) }}
  with files = Plain {{ _ = dbg(open(files)) }}
}}
"
        )
    };
    for init in [
        "key = \"b\"
      Self(path: \"#{key}#{$path}\")",
        "key = \"b\"
      Self($path:)",
        "both = |key: String| \"#{key}#{$path}\"
      Self(path: both(\"b\"))",
        "Some(\"b\") match {
        None -> Self(path: $path)
        Some(key) -> Self(path: \"#{key}#{$path}\")
      }",
        "Self(path: \"#{key()}#{$path}\")",
        // The init does not use the parameter.
        "Self(path: key())",
    ] {
        let marked = main(init);
        let (analysis, program) = checked(&marked.replace('$', ""));
        let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
        for (before, (at, _)) in marked.match_indices('$').enumerate() {
            let offset = TextSize::try_from(at - before).unwrap();
            let rename = |name: &str| Typecheck::rename(&program, &analysis, file, offset, name);
            assert_eq!(
                rename("key").unwrap_err().to_string(),
                "`key` already means something else in the init of `Open` in `Mem`",
                "from the `$` number {before} of {marked}"
            );
            assert!(rename("other").is_ok());
        }
    }
    for init in [
        "key = \"#{$path}b\"
      Self(path: key)",
        "twice = |key: String| \"#{key}#{key}\"
      Self(path: twice($path))",
    ] {
        renames(&main(init), "key", &[]);
    }
    // Another variable of the init is not renamed anywhere else.
    let local = main(
        "before = key()
      $text = path
      Self(path: \"#{before}#{$text}\")",
    );
    renames(&local.replace("$path", "path"), "key", &[]);
}

/// A label that names no parameter is not a name, and the word of a shorthand without its variable
/// cannot be renamed: it would be the name of the parameter, which is another one.
#[test]
fn labels_without_a_parameter_are_not_renamed() {
    let text = "type Box(n: Int)

fn scale(box: Box, by: Int) -> Int { box.n * by }

fn size(width: Int) -> Int { width }

fn main() {
  obj = Box(1)
  _ = dbg(obj.scale(box: 2))
  _ = dbg(obj.scale(by: 2))
  _ = dbg(size(width:))
}
";
    let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, text)]);
    let input = Input::resolve(&fs, Path::new("/app")).unwrap();
    let (analysis, program) = check(&fs, &input, &mut Typecheck::default());
    let program = program.unwrap();
    let codes: Vec<_> = analysis.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [Some("E2101"), Some("E3103")]);
    let file = analysis.sources.file_id(Path::new(MAIN)).unwrap();
    let rename = |needle: &str, new_name: &str| {
        let offset = TextSize::try_from(text.find(needle).unwrap()).unwrap();
        let edits = Typecheck::rename(&program, &analysis, file, offset, new_name)?;
        let mut renamed = text.to_owned();
        for (target, new_text) in edits.iter().rev() {
            renamed.replace_range(std::ops::Range::<usize>::from(target.range), new_text);
        }
        Ok(renamed)
    };
    for needle in ["box: 2", "width:)"] {
        assert_eq!(rename(needle, "other"), Err(RenameError::NotRenamable));
    }
    assert_eq!(
        rename("box: Box", "b").unwrap(),
        text.replace("(box: Box", "(b: Box").replace("box.n", "b.n")
    );
    assert_eq!(
        rename("width: Int", "wide").unwrap(),
        text.replace("width: Int) -> Int { width }", "wide: Int) -> Int { wide }")
            .replace("size(width:)", "size(wide: width)")
    );
    assert_eq!(rename("by: 2", "to").unwrap().matches("to").count(), 3);
}

/// The labels of a function are renamed in the other modules of the project too.
#[test]
fn labels_in_other_modules_are_renamed() {
    let main = "import Shapes.{area}

fn main() {
  width = 2
  _ = dbg(area(width:, height: 3))
  _ = dbg(Shapes.area(width: 1, height: 3))
}
";
    let shapes = "pub fn area(width: Int, height: Int) -> Int { width * height }\n";
    let other = "/app/src/shapes.emel";
    let checked = |main: &str, shapes: &str| {
        let fs = MemoryFiles::new([("/app/Pome.toml", ""), (MAIN, main), (other, shapes)]);
        let input = Input::resolve(&fs, Path::new("/app")).unwrap();
        let (analysis, program) = check(&fs, &input, &mut Typecheck::default());
        assert!(!analysis.has_errors(), "{:?}", analysis.diagnostics);
        (analysis, program.unwrap())
    };
    let (analysis, program) = checked(main, shapes);
    for (path, needle) in [(MAIN, "width: 1"), (other, "width *")] {
        let file = analysis.sources.file_id(Path::new(path)).unwrap();
        let text = if path == MAIN { main } else { shapes };
        let offset = TextSize::try_from(text.find(needle).unwrap()).unwrap();
        let edits = Typecheck::rename(&program, &analysis, file, offset, "wide").unwrap();
        let mut texts = [main.to_owned(), shapes.to_owned()];
        for (target, new_text) in edits.iter().rev() {
            let at = usize::from(analysis.sources[target.file].path() == Path::new(other));
            texts[at].replace_range(std::ops::Range::<usize>::from(target.range), new_text);
        }
        assert_eq!(
            texts[0],
            main.replace("area(width:,", "area(wide: width,")
                .replace("width: 1", "wide: 1")
        );
        assert_eq!(texts[1], shapes.replace("width", "wide"));
        checked(&texts[0], &texts[1]);
    }
}
