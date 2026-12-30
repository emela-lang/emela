//! Emits JS text from the Core IR.
//!
//! Expressions are emitted in two ways: `value` (returns a JS expression and may emit preceding
//! statements) and `stmt` (emits statements that pass the value to a destination). Expressions
//! that need statements (`let`, `match`, loops, ...) are assigned to a temporary and then used as
//! an expression. Emitting statements first would move the evaluation of arguments to their left
//! after them, so those left arguments are bound to temporaries first to keep left-to-right
//! evaluation order.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use emela_core::*;

use crate::{Options, RUNTIME_FILE, RuntimeMode, inline_runtime};

mod assert;
mod builtins;
mod effects;
mod equality;
mod errors;
mod fiber;
mod floats;
mod reached;
mod suspend;

use errors::FailTarget;
use reached::Reached;

/// The most elements of a list expression that are written as cells, one inside the other. The
/// runtime makes the cells of a longer one in a loop, since a JS engine parses nested literals
/// recursively.
const MAX_CELLS: usize = 8;

#[derive(Clone)]
enum Dest {
    Return,
    Assign(String),
}

/// Which owned arrays of the innermost loop may be written in place right now.
enum InPlace {
    None,
    /// Any owned array: used while emitting `Recur` arguments (each non-target argument is
    /// read-only for its array).
    All,
    /// Only the owned array with this copy flag: used while emitting the value of a `let` that
    /// binds one of its holders, so an exit-path `Array.set` of another owned array still copies.
    Flag(String),
}

struct LoopCtx {
    label: String,
    cells: Vec<String>,
    /// The locals that hold an array the loop owns once it has copied it (see [`linear_arrays`]),
    /// with the JS flag that says whether it has.
    owned: HashMap<Local, String>,
    /// Which owned arrays may be written in place in the expression currently being emitted.
    in_place: InPlace,
}

pub(crate) struct Emitter<'m> {
    m: &'m Module,
    reached: Reached,
    out: String,
    indent: usize,
    next_tmp: u32,
    next_label: u32,
    next_lifted: u32,
    /// Per-function numbering of IR locals, so changes in other functions do not shift names.
    local_ids: HashMap<Local, u32>,
    used: BTreeSet<&'static str>,
    loops: Vec<LoopCtx>,
    /// The Float variables, of the loops of the function being emitted, that are held as numbers
    /// (see [`floats`]).
    held_as_numbers: BTreeSet<Local>,
    /// Enums whose show functions are to be emitted. Emitted ones stay (up to `shows_done`).
    shows: Vec<EnumId>,
    shows_done: usize,
    /// The number of type parameters of the enum show function being emitted; `None` outside one.
    show_params: Option<usize>,
    /// Failure targets, innermost escape last. Empty means the function's caller (`return`).
    fail_targets: Vec<FailTarget>,
    /// Imports of external function modules (module, name, JS local name), in emission order.
    imports: Vec<(String, String, String)>,
    /// Whether the function being emitted (top level or lambda) is a generator (may suspend,
    /// `[target.impl-hint]`).
    generator: bool,
    /// Whether the generator being emitted uses its `$y` ([`Emitter::maybe`]).
    asks: bool,
    /// The name of the top-level function being emitted, and the generators of its lambdas, which
    /// follow it (`suspending_lambda`).
    function: String,
    lifted: Vec<String>,
    /// JS names of the top-level functions, by `FnId` index ([`function_names`]).
    fn_names: Vec<String>,
    /// All top-level JS names emitted for functions and unit variants, used by
    /// [`effects::global_ref`] to avoid shadowing bare global references.
    top_level_names: HashSet<String>,
    /// Hoisted frozen constant objects (`const $cN = Object.freeze(...);`), keyed by JS source.
    static_objs: HashMap<String, String>,
    /// Declarations of hoisted constant objects, in dependency order.
    static_decls: Vec<String>,
}

/// `launch` ends the output with `$launch(import.meta.main, import.meta.url, main)` (`[target.js.module]`).
pub(crate) fn emit_module(
    m: &Module,
    opts: &Options,
    extra_exports: &[FnId],
    launch: bool,
) -> String {
    let exported = |id: FnId, f: &Function| f.exported || extra_exports.contains(&id);
    let (fn_names, top_level_names) = function_names(m);
    // What the host and the runtime call. An external function is here too, called or not: its
    // import loads the module of the host.
    let roots = m
        .functions
        .iter()
        .filter(|&(id, f)| {
            exported(id, f)
                || f.external.is_some()
                || f.host_exports.iter().any(|x| x.target == "js")
        })
        .map(|(id, _)| id)
        .chain(m.scheduler.iter().flat_map(Scheduler::functions));
    let mut e = Emitter {
        m,
        reached: Reached::from(m, roots),
        out: String::new(),
        indent: 0,
        next_tmp: 0,
        next_label: 0,
        next_lifted: 0,
        local_ids: HashMap::new(),
        used: BTreeSet::new(),
        loops: Vec::new(),
        held_as_numbers: BTreeSet::new(),
        shows: Vec::new(),
        shows_done: 0,
        show_params: None,
        fail_targets: Vec::new(),
        imports: Vec::new(),
        generator: false,
        asks: false,
        function: String::new(),
        lifted: Vec::new(),
        fn_names,
        top_level_names,
        static_objs: HashMap::new(),
        static_decls: Vec::new(),
    };

    // An error value carries a descriptor in `$tag` that identifies the error at run time.
    e.error_descriptors();

    // Variants without fields share a single value.
    let mut any = false;
    for (id, def) in m.enums.iter() {
        if m.option == Some(id) {
            // Prelude's Option None is the same value the runtime returns.
            assert!(
                def.variants.len() == 2 && def.variants[OPTION_NONE].fields.is_empty(),
                "invalid IR: Prelude's Option has the wrong shape"
            );
        }
        for (k, v) in def.variants.iter().enumerate() {
            if !v.fields.is_empty() || !e.reached.ctor(id, k) {
                continue;
            }
            let value = if m.option == Some(id) {
                e.rt("$None").to_owned()
            } else {
                format!("Object.freeze({{ $tag: {} }})", e.tag(id, k))
            };
            e.line(&format!(
                "const {} = {value};",
                unit_variant_name(&def.name, &v.name)
            ));
            any = true;
        }
    }
    if any {
        e.line("");
    }
    let static_insert_pos = e.out.len();

    for (id, f) in m.functions.iter() {
        if !e.reached.function(id) {
            continue;
        }
        e.reset_fn_ids();
        if let Some(ext) = &f.external {
            e.external_fn(id, f, ext);
            e.line("");
            continue;
        }
        let name = e.fn_js(id).to_owned();
        if f.constant {
            // The function returns the remembered value and evaluates the body (`X$init`) only on the
            // first call (`[data.const]`).
            let constant = e.rt("$constant");
            e.line(&format!(
                "const {name}$cell = {{ state: 0, value: undefined }};"
            ));
            e.line(&format!("function {name}() {{"));
            e.line(&format!(
                "  return {constant}({name}$cell, {}, {name}$init);",
                js_string(source_name(&f.name))
            ));
            e.line("}");
            e.line("");
        }
        let params: Vec<String> = f.params.iter().map(|&p| e.local(p)).collect();
        e.line(&format!(
            "{} {}{}({}) {{",
            function_keyword(f.suspends),
            name,
            if f.constant { "$init" } else { "" },
            params.join(", ")
        ));
        e.indent += 1;
        e.generator = f.suspends;
        e.held_as_numbers.clear();
        floats::held_as_numbers(m, &f.body, &mut e.held_as_numbers);
        e.function = name;
        let start = e.out.len();
        e.stmt(&f.body, &Dest::Return);
        if std::mem::take(&mut e.asks) {
            e.out.insert_str(start, "  let $y;\n");
        }
        e.generator = false;
        e.indent -= 1;
        e.line("}");
        e.line("");
        for generator in std::mem::take(&mut e.lifted) {
            e.line(&generator);
            e.line("");
        }
    }

    // The runtime calls the scheduler written in Emela.
    if let Some(scheduler) = &m.scheduler {
        let connect = e.rt("$scheduler");
        let functions: Vec<String> = Scheduler::NAMES
            .iter()
            .zip(scheduler.functions())
            .map(|(name, f)| format!("{name}: {}", e.fn_js(f)))
            .collect();
        e.line(&format!("{connect}({{ {} }});", functions.join(", ")));
        e.line("");
    }

    // A show function may need another enum's show function, so emit until none are left.
    while e.shows_done < e.shows.len() {
        let id = e.shows[e.shows_done];
        e.shows_done += 1;
        e.reset_fn_ids();
        e.show_enum_fn(id);
        e.line("");
    }

    // The functions the host calls (`[target.js.module]`): named exports and the properties of the
    // default export.
    let mut host_named: Vec<(String, String)> = Vec::new();
    let mut host_default: Vec<(String, String)> = Vec::new();
    for (id, f) in m.functions.iter() {
        let js_exports: Vec<_> = f.host_exports.iter().filter(|x| x.target == "js").collect();
        if js_exports.is_empty() {
            continue;
        }
        let wrapper = format!("{}$host", e.fn_js(id));
        // The `fetch` that `@entry(Http.serve)` makes answers before its launch ends.
        let serve = m.http_service
            && js_exports
                .iter()
                .any(|x| x.interface.as_deref() == Some("default") && x.name == "fetch");
        e.reset_fn_ids();
        e.host_export_fn(id, f, &wrapper, serve);
        e.line("");
        for x in js_exports {
            match x.interface {
                None => host_named.push((wrapper.clone(), x.name.clone())),
                Some(_) => host_default.push((wrapper.clone(), x.name.clone())),
            }
        }
    }

    // The functions the runtime's launcher and the test runner call (`main`, the test functions).
    let mut exports: Vec<String> = m
        .functions
        .iter()
        // The entry's `main` is the launcher's export even when it has host exports of its own
        // (`@export(js, "run") fn main`); otherwise `emela run` would have nothing to call. The
        // IR keeps the entry module's names, and among the roots only the entry's `main` is named
        // `main`, so the name identifies it.
        .filter(|&(id, f)| {
            exported(id, f) && (f.host_exports.is_empty() || (f.exported && f.name == "main"))
        })
        .map(|(id, f)| {
            let js = e.fn_js(id).to_owned();
            if js == f.name {
                js
            } else if is_identifier_name(&f.name) {
                format!("{js} as {}", f.name)
            } else {
                // Functions of other modules (`Util.in_util`) cannot be written as identifiers,
                // so they are exported under string names (ES2022).
                format!("{js} as {}", js_string(&f.name))
            }
        })
        .collect();
    // When a suspending function is exported, also export the driver that steps generators that
    // call it. The entry module and the test runner use it, since they do not load the runtime.
    if m.functions
        .iter()
        .any(|(id, f)| exported(id, f) && f.suspends)
    {
        exports.push(e.rt("$start").to_owned());
    }
    exports.extend(host_named.iter().map(|(js, name)| {
        if is_identifier_name(name) && name != "default" {
            format!("{js} as {name}")
        } else {
            format!("{js} as {}", js_string(name))
        }
    }));
    if !exports.is_empty() {
        e.line(&format!("export {{ {} }};", exports.join(", ")));
    }
    if !host_default.is_empty() {
        let props: Vec<String> = host_default
            .iter()
            .map(|(js, name)| format!("{}: {js}", js_string(name)))
            .collect();
        e.line(&format!("export default {{ {} }};", props.join(", ")));
    }

    // An HTTP service is started through `serve.mjs`, even when its entry has a `main`.
    let main = m
        .functions
        .iter()
        .find(|(_, f)| f.exported && f.name == "main")
        .map(|(id, _)| id);
    if let Some(main) = main.filter(|_| launch && !m.http_service) {
        let main = e.fn_js(main).to_owned();
        let launch = e.rt("$launch");
        e.line("");
        e.line(&format!(
            "{launch}(import.meta.main, import.meta.url, {main});"
        ));
    }

    if !e.static_decls.is_empty() {
        let mut block = String::new();
        for decl in &e.static_decls {
            block.push_str(decl);
            block.push('\n');
        }
        block.push('\n');
        e.out.insert_str(static_insert_pos, &block);
    }

    let mut head = String::from("// Generated by Emela.\n");
    match &opts.runtime {
        RuntimeMode::Import(spec) => {
            if !e.used.is_empty() {
                let names: Vec<&str> = e.used.iter().copied().collect();
                let spec = spec.as_deref().unwrap_or(RUNTIME_FILE);
                let _ = writeln!(
                    head,
                    "import {{ {} }} from {};",
                    names.join(", "),
                    js_string(&format!("./{spec}"))
                );
            }
        }
        RuntimeMode::Inline => {
            head.push_str(&inline_runtime());
            head.push_str("// Generated code starts here.\n");
        }
    }
    for (module, name, local) in &e.imports {
        let imported = if is_identifier_name(name) {
            name.clone()
        } else {
            js_string(name)
        };
        let _ = writeln!(
            head,
            "import {{ {imported} as {local} }} from {};",
            js_string(&effects::module_specifier(module))
        );
    }
    head.push('\n');
    head + &e.out
}

impl Emitter<'_> {
    fn line(&mut self, s: &str) {
        if s.is_empty() {
            self.out.push('\n');
            return;
        }
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    /// The JS name of a top-level function.
    fn fn_js(&self, f: FnId) -> &str {
        let name = &self.fn_names[f.into_raw().into_u32() as usize];
        debug_assert!(self.reached.function(f), "{name} is not declared");
        name
    }

    fn rt(&mut self, name: &'static str) -> &'static str {
        self.used.insert(name);
        name
    }

    fn intern_static_js(&mut self, expr: String) -> String {
        if let Some(name) = self.static_objs.get(&expr) {
            return name.clone();
        }
        let name = format!("$c{}", self.static_decls.len());
        self.static_decls
            .push(format!("const {name} = Object.freeze({expr});"));
        self.static_objs.insert(expr, name.clone());
        name
    }

    /// If `e` is a compile-time constant expression made of literals, unit variants, and
    /// non-error constructors/tuples/lists, hoists any compound objects as top-level frozen
    /// constants (`$cN`) and returns the JS reference expression.
    fn try_static_js(&mut self, e: &Expr) -> Option<String> {
        match e {
            Expr::Lit(lit) => Some(lit_js(lit)),
            Expr::Ctor { ctor, args, .. } => {
                let def = &self.m.enums[ctor.enum_id];
                if def.error {
                    return None;
                }
                let variant = &def.variants[ctor.variant];
                if variant.fields.is_empty() {
                    return Some(unit_variant_name(&def.name, &variant.name));
                }
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.try_static_js(a)?);
                }
                let mut s = format!("{{ $tag: {}", self.tag(ctor.enum_id, ctor.variant));
                for (i, v) in vals.iter().enumerate() {
                    let _ = write!(s, ", {}: {v}", field_key(&variant.fields, i));
                }
                s.push_str(" }");
                Some(self.intern_static_js(s))
            }
            Expr::Tuple(items) => {
                let mut vals = Vec::with_capacity(items.len());
                for a in items {
                    vals.push(self.try_static_js(a)?);
                }
                Some(self.intern_static_js(format!("[{}]", vals.join(", "))))
            }
            Expr::List { elems, tail, .. } => {
                if elems.is_empty() && tail.is_none() {
                    return Some("null".to_owned());
                }
                if elems.len() > MAX_CELLS {
                    return None;
                }
                let mut acc = match tail {
                    None => "null".to_owned(),
                    Some(t) => self.try_static_js(t)?,
                };
                let mut vals = Vec::with_capacity(elems.len());
                for a in elems {
                    vals.push(self.try_static_js(a)?);
                }
                for h in vals.into_iter().rev() {
                    acc = self.intern_static_js(format!("{{ h: {h}, t: {acc} }}"));
                }
                Some(acc)
            }
            _ => None,
        }
    }

    fn reset_fn_ids(&mut self) {
        self.next_tmp = 0;
        self.next_label = 0;
        self.next_lifted = 0;
        self.local_ids.clear();
    }

    fn tmp(&mut self) -> String {
        let t = format!("$t{}", self.next_tmp);
        self.next_tmp += 1;
        t
    }

    fn label(&mut self, prefix: &str) -> String {
        let l = format!("${prefix}{}", self.next_label);
        self.next_label += 1;
        l
    }

    fn local(&mut self, l: Local) -> String {
        let hint: String = self.m.locals[l]
            .hint
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let next = self.local_ids.len() as u32;
        let id = *self.local_ids.entry(l).or_insert(next);
        format!("{hint}${id}")
    }

    fn emit_dest(&mut self, dest: &Dest, v: &str) {
        match dest {
            Dest::Return => self.line(&format!("return {v};")),
            Dest::Assign(t) => self.line(&format!("{t} = {v};")),
        }
    }

    /// Evaluates `es` left to right.
    fn values_in_order(&mut self, es: &[&Expr]) -> Vec<String> {
        let last_complex = es.iter().rposition(|e| !is_simple(e));
        let mut vs = Vec::with_capacity(es.len());
        for (i, e) in es.iter().enumerate() {
            let v = self.value(e);
            if last_complex.is_some_and(|k| i < k) && !is_atom(e) {
                let t = self.tmp();
                self.line(&format!("const {t} = {v};"));
                vs.push(t);
            } else {
                vs.push(v);
            }
        }
        vs
    }

    /// Binds an expression that needs statements to a temporary and returns its name.
    fn via_tmp(&mut self, e: &Expr) -> String {
        let t = self.tmp();
        self.line(&format!("let {t};"));
        self.stmt(e, &Dest::Assign(t.clone()));
        t
    }

    fn value(&mut self, e: &Expr) -> String {
        match e {
            Expr::Lit(lit) => lit_js(lit),
            Expr::Var(l) => self.local(*l),
            Expr::Fn { f, .. } => self.fn_js(*f).to_owned(),
            Expr::Let { var, value, body } => {
                self.let_(*var, value);
                self.value(body)
            }
            Expr::Call {
                callee,
                args,
                fails,
                suspends,
            } => {
                let call = self.call(callee, args, *suspends);
                if *fails { self.checked(call) } else { call }
            }
            Expr::Builtin { op, ty_args, args } => {
                let info = op.info();
                assert_eq!(
                    args.len(),
                    info.params.len(),
                    "wrong number of arguments to {op:?}"
                );
                assert_eq!(
                    ty_args.len(),
                    info.ty_params as usize,
                    "wrong number of type arguments to {op:?}"
                );
                if *op == Builtin::ArrayFromList
                    && let [
                        Expr::List {
                            elems, tail: None, ..
                        },
                    ] = args.as_slice()
                {
                    let es: Vec<&Expr> = elems.iter().collect();
                    let vs = self.values_in_order(&es);
                    return format!("[{}]", vs.join(", "));
                }
                let es: Vec<&Expr> = args.iter().collect();
                let mut vs = self.values_in_order(&es);
                if let Builtin::Dbg | Builtin::Inspect = op {
                    vs.push(self.show_fn(&ty_args[0]));
                }
                match op {
                    Builtin::IntBitAnd | Builtin::UInt8BitAnd => {
                        return format!("({} & {})", vs[0], vs[1]);
                    }
                    Builtin::IntBitOr | Builtin::UInt8BitOr => {
                        return format!("({} | {})", vs[0], vs[1]);
                    }
                    Builtin::IntBitXor | Builtin::UInt8BitXor => {
                        return format!("({} ^ {})", vs[0], vs[1]);
                    }
                    Builtin::IntBitNot => {
                        return format!("(~{})", vs[0]);
                    }
                    Builtin::IntShiftLeft => {
                        if let [_, Expr::Lit(Lit::Int(k))] = args.as_slice()
                            && (0..32).contains(k)
                        {
                            return format!("({} << {k})", vs[0]);
                        }
                    }
                    Builtin::IntShiftRight => {
                        if let [_, Expr::Lit(Lit::Int(k))] = args.as_slice()
                            && (0..32).contains(k)
                        {
                            return format!("({} >> {k})", vs[0]);
                        }
                    }
                    Builtin::IntShiftRightUnsigned => {
                        if let [_, Expr::Lit(Lit::Int(k))] = args.as_slice()
                            && (0..32).contains(k)
                        {
                            return format!("(({} >>> {k}) | 0)", vs[0]);
                        }
                    }
                    Builtin::ArraySize | Builtin::BytesSize => {
                        return format!("{}.length", vs[0]);
                    }
                    Builtin::ArrayLoadUnchecked => {
                        return format!("{}[{}]", vs[0], vs[1]);
                    }
                    _ => {}
                }
                // `Array.set` of an array the innermost loop owns, where it may write in place: the
                // first one copies it (and the loop owns the copy), every later one writes into it.
                // One of the result of another always writes into it: the inner one has run.
                let nested = matches!(args.first(), Some(Expr::Builtin { .. }));
                let owned = match written_array(e) {
                    Some(v) => self.loops.last().and_then(|l| {
                        let flag = l.owned.get(&v)?;
                        let allowed = match &l.in_place {
                            InPlace::None => false,
                            InPlace::All => true,
                            InPlace::Flag(f) => f == flag,
                        };
                        allowed.then(|| flag.clone())
                    }),
                    None => None,
                };
                if nested && owned.is_some() {
                    return format!("{}({})", self.rt("$arrayPut"), vs.join(", "));
                }
                let f = self.rt(builtins::runtime_name(*op));
                let call = format!("{f}({})", vs.join(", "));
                match owned {
                    Some(flag) => {
                        let put = self.rt("$arrayPut");
                        format!(
                            "({flag} ? {put}({}) : ({flag} = true, {call}))",
                            vs.join(", ")
                        )
                    }
                    None => call,
                }
            }
            Expr::Ctor { ctor, args, .. } => {
                let def = &self.m.enums[ctor.enum_id];
                let variant = &def.variants[ctor.variant];
                assert_eq!(
                    args.len(),
                    variant.fields.len(),
                    "wrong number of arguments to {}",
                    variant.name
                );
                if variant.fields.is_empty() {
                    debug_assert!(
                        self.reached.ctor(ctor.enum_id, ctor.variant),
                        "{} of {} is not declared",
                        variant.name,
                        def.name
                    );
                    return unit_variant_name(&def.name, &variant.name);
                }
                if let Some(name) = self.try_static_js(e) {
                    return name;
                }
                let es: Vec<&Expr> = args.iter().collect();
                let vs = self.values_in_order(&es);
                let mut s = format!("{{ $tag: {}", self.tag(ctor.enum_id, ctor.variant));
                for (i, v) in vs.iter().enumerate() {
                    let _ = write!(s, ", {}: {v}", field_key(&variant.fields, i));
                }
                s.push_str(" }");
                s
            }
            Expr::Field { base, ctor, index } => {
                let b = self.value(base);
                let fields = &self.m.variant(*ctor).fields;
                format!("{b}{}", field_access(fields, *index))
            }
            Expr::Tuple(items) => {
                if !items.is_empty()
                    && let Some(name) = self.try_static_js(e)
                {
                    return name;
                }
                let es: Vec<&Expr> = items.iter().collect();
                let vs = self.values_in_order(&es);
                format!("[{}]", vs.join(", "))
            }
            Expr::List { elems, tail, .. } => {
                if !elems.is_empty()
                    && elems.len() <= MAX_CELLS
                    && let Some(name) = self.try_static_js(e)
                {
                    return name;
                }
                let mut es: Vec<&Expr> = elems.iter().collect();
                es.extend(tail.as_deref());
                let mut vs = self.values_in_order(&es);
                let tail = tail.as_ref().map(|_| vs.pop().unwrap());
                if vs.len() <= MAX_CELLS {
                    return vs
                        .iter()
                        .rev()
                        .fold(tail.unwrap_or_else(|| "null".to_owned()), |t, h| {
                            format!("{{ h: {h}, t: {t} }}")
                        });
                }
                let list = self.rt("$list");
                match tail {
                    Some(t) => format!("{list}([{}], {t})", vs.join(", ")),
                    None => format!("{list}([{}])", vs.join(", ")),
                }
            }
            Expr::If { cond, then, else_ } if is_simple(e) => {
                let c = self.value(cond);
                let a = self.value(then);
                let b = self.value(else_);
                format!("({c} ? {a} : {b})")
            }
            Expr::Binary { op, ty, lhs, rhs } => self.binary(*op, *ty, lhs, rhs),
            Expr::Unary { op, ty, operand } => {
                let v = self.value(operand);
                match (op, ty) {
                    (UnOp::Neg, OpTy::Int) => format!("((-{v}) | 0)"),
                    (UnOp::Neg, OpTy::Int64) => format!("BigInt.asIntN(64, -{v})"),
                    (UnOp::Neg, OpTy::Float) => format!("(-{v})"),
                    (UnOp::Not, OpTy::Bool) => format!("(!{v})"),
                    _ => panic!("invalid IR: unary {op:?} cannot be applied to {ty:?}"),
                }
            }
            Expr::Lambda {
                params,
                body,
                suspends,
                ..
            } => self.lambda(params, body, *suspends),
            Expr::Concat(parts) => {
                let es: Vec<&Expr> = parts
                    .iter()
                    .filter_map(|p| match p {
                        StrPart::Value(v, _) => Some(v),
                        StrPart::Lit(_) => None,
                    })
                    .collect();
                let mut vs = self.values_in_order(&es).into_iter();
                let mut s = String::from("`");
                for p in parts {
                    match p {
                        StrPart::Lit(text) => s.push_str(&template_escape(text)),
                        StrPart::Value(_, ty) => {
                            let v = vs.next().unwrap();
                            // Interpolation embeds a String as is. The integer types convert in
                            // the template to the same string as `Show`. Anything else goes
                            // through its show function.
                            let shown = match *ty {
                                TypeId::INT
                                | TypeId::INT64
                                | TypeId::UINT8
                                | TypeId::UINT
                                | TypeId::UINT64
                                | TypeId::STRING => v,
                                _ => self.show_call(ty, &v),
                            };
                            let _ = write!(s, "${{{shown}}}");
                        }
                    }
                }
                s.push('`');
                s
            }
            Expr::If { .. } | Expr::Match { .. } | Expr::Loop { .. } | Expr::Escape { .. } => {
                self.via_tmp(e)
            }
            Expr::Fail(inner) => {
                self.fail(inner);
                // The value is never used (`fail` has type Never).
                lit_js(&Lit::Unit)
            }
            Expr::Recur(_) => panic!("invalid IR: Recur outside the tail position of a Loop"),
            Expr::Use { ctx, effect } => {
                let c = self.value(ctx);
                format!("{c}.{}", effects::effect_key(self.m, *effect))
            }
            Expr::Provide { base, bindings } => self.provide(base.as_deref(), bindings),
            Expr::Handler { effect, ops, .. } => self.handler(*effect, ops),
            // A `with` with release evaluates its body inside `try`, so the value goes through a
            // temporary.
            Expr::With { binds, .. } if binds.iter().any(|b| b.release.is_some()) => {
                self.via_tmp(e)
            }
            Expr::With { binds, body } => {
                self.with_binds(binds);
                self.value(body)
            }
            Expr::Assert(a) => {
                self.assert(a);
                lit_js(&Lit::Unit)
            }
            Expr::Fiber { op, args } => {
                let v = self.fiber(*op, args);
                if op.fails() { self.checked(v) } else { v }
            }
        }
    }

    /// Evaluates the callee and arguments left to right. Failures are not checked. A suspending
    /// call contains `yield*` or `yield` (`suspend::call`).
    fn call(&mut self, callee: &Callee, args: &[Expr], suspends: bool) -> String {
        let mut es: Vec<&Expr> = Vec::new();
        if let Callee::Indirect(c) | Callee::Op { handler: c, .. } = callee {
            es.push(c);
        }
        es.extend(args.iter());
        let mut vs = self.values_in_order(&es);
        let f = match callee {
            Callee::Direct { f, .. } => self.fn_js(*f).to_owned(),
            Callee::Indirect(_) => vs.remove(0),
            Callee::Op { effect, op, .. } => {
                let h = vs.remove(0);
                let name = &self.m.effects[*effect].ops[*op].name;
                format!("{h}{}", effects::op_access(name))
            }
        };
        self.suspending_call(callee, &f, &vs, suspends)
    }

    /// A JS expression for the string showing `v` (a JS expression) of type `ty`.
    ///
    /// This shows the structure (the same constructor form as a derived Show). A type that reaches
    /// a written Show impl never gets here: monomorphization has already turned its
    /// interpolation, `dbg`, `inspect` and assert into calls of `Show.show`, and an assert on a type
    /// without Show into `AssertCond::Bool`.
    ///
    /// `Type::Param(i)` is only valid inside an enum show function, where it calls the show
    /// function received as `$a{i}`.
    fn show_call(&mut self, ty: &TypeId, v: &str) -> String {
        let m = self.m;
        match m.ty(*ty) {
            Type::List(elem) => {
                let f = self.show_fn(elem);
                format!("{}({v}, {f})", self.rt("$showList"))
            }
            // Monomorphization shows an Array through its written Show impl; this is the same
            // text.
            Type::Array(elem) => {
                let f = self.show_fn(elem);
                format!("{}({v}, {f})", self.rt("$showArray"))
            }
            Type::Tuple(items) => {
                let fs: Vec<String> = items.iter().map(|t| self.show_fn(t)).collect();
                format!("{}({v}, [{}])", self.rt("$showTuple"), fs.join(", "))
            }
            Type::Enum(id, args) if !m.enums[*id].external => {
                let mut s = format!("{}({v}", self.show_enum(*id));
                for a in args {
                    let f = self.show_fn(a);
                    let _ = write!(s, ", {f}");
                }
                s.push(')');
                s
            }
            _ => format!("{}({v})", self.show_fn(ty)),
        }
    }

    fn show_fn(&mut self, ty: &TypeId) -> String {
        let m = self.m;
        let t = m.ty(*ty);
        match t {
            Type::Int | Type::UInt8 | Type::UInt => self.rt("$showInt").to_owned(),
            Type::Int64 | Type::UInt64 => self.rt("$showInt64").to_owned(),
            Type::Float => self.rt("$showFloat").to_owned(),
            Type::Bool => self.rt("$showBool").to_owned(),
            Type::String => self.rt("$showString").to_owned(),
            // Monomorphization shows a Bytes through its written Show impl; this is the same text.
            Type::Bytes => self.rt("$showBytes").to_owned(),
            // A set type argument of an enum has no values, so it is never shown; the enum's show
            // function still takes a show function per type parameter.
            Type::Unit | Type::Set(_) => self.rt("$showUnit").to_owned(),
            // Never has no values, so this is never called.
            Type::Never => self.rt("$unreachable").to_owned(),
            Type::Param(i) => {
                assert!(
                    self.show_params.is_some_and(|n| *i < n),
                    "invalid IR: showing type parameter {i} is only valid inside an enum show function"
                );
                format!("$a{i}")
            }
            Type::Enum(id, _) if self.m.enums[*id].external => {
                let shown = self.m.enums[*id].external_display().unwrap_or_default();
                format!("(() => {})", js_string(&shown))
            }
            Type::Enum(id, args) if args.is_empty() => self.show_enum(*id),
            Type::List(_) | Type::Array(_) | Type::Tuple(_) | Type::Enum(..) => {
                let body = self.show_call(ty, "$x");
                format!("(($x) => {body})")
            }
            // Only `dbg` shows a function (`[trait.builtin]`): a function type has no Show, so
            // interpolation and `inspect` of one never get here.
            Type::Fn(_) => self.rt("$showFn").to_owned(),
            // Only the capabilities of Queue and Semaphore are shown (`[task.queue]`).
            Type::Handler(decl, _) => match self.m.effect_decls[*decl].display {
                Some(text) => format!("(() => {})", js_string(text)),
                None => panic!("invalid IR: capability values cannot be shown (`[effect.use]`)"),
            },
            Type::Evidence | Type::Cell(_) | Type::Any => {
                panic!("invalid IR: {t:?} values cannot be shown")
            }
        }
    }

    /// Schedules the enum's show function if it has not been emitted yet.
    fn show_enum(&mut self, id: EnumId) -> String {
        if !self.shows.contains(&id) {
            self.shows.push(id);
        }
        format!("$show${}", sanitize(&self.m.enums[id].name))
    }

    /// Type parameter show functions are received as `$a0`, `$a1`, …. Constructors are shown as
    /// written in source (`Circle(radius: 1.0)`, `Rect(1.0, 2.0)`, `Empty`).
    fn show_enum_fn(&mut self, id: EnumId) {
        let m = self.m;
        let def = &m.enums[id];
        let mut params = vec!["v".to_owned()];
        params.extend((0..def.params).map(|i| format!("$a{i}")));
        let name = self.show_enum(id);
        self.line(&format!("function {name}({}) {{", params.join(", ")));
        self.show_params = Some(def.params);
        self.indent += 1;
        let variants = &def.variants[..];
        let switch = variants.len() > 1;
        if switch {
            self.line("switch (v.$tag) {");
            self.indent += 1;
        }
        for (k, variant) in variants.iter().enumerate() {
            assert_eq!(
                variant.tys.len(),
                variant.fields.len(),
                "invalid IR: wrong number of field types for {}",
                variant.name
            );
            let mut pieces = Pieces::default();
            pieces.text(&variant.name);
            for (i, ty) in variant.tys.iter().enumerate() {
                pieces.text(if i == 0 { "(" } else { ", " });
                if let VariantFields::Named(names) = &variant.fields {
                    pieces.text(&format!("{}: ", names[i]));
                }
                let access = format!("v{}", field_access(&variant.fields, i));
                pieces.js(self.show_call(ty, &access));
            }
            if !variant.tys.is_empty() {
                pieces.text(")");
            }
            let expr = pieces.concat();
            if switch {
                self.line(&format!("case {k}: return {expr};"));
            } else {
                self.line(&format!("return {expr};"));
            }
        }
        if switch {
            self.indent -= 1;
            self.line("}");
            let u = self.rt("$unreachable");
            self.line(&format!("return {u}();"));
        }
        self.show_params = None;
        self.indent -= 1;
        self.line("}");
    }

    fn binary(&mut self, op: BinOp, ty: OpTy, lhs: &Expr, rhs: &Expr) -> String {
        if matches!(op, BinOp::And | BinOp::Or) {
            assert_eq!(ty, OpTy::Bool, "invalid IR: {op:?} only applies to Bool");
            let js_op = if op == BinOp::And { "&&" } else { "||" };
            if is_simple(rhs) {
                let a = self.value(lhs);
                let b = self.value(rhs);
                return format!("({a} {js_op} {b})");
            }
            // When the right side needs statements, branch on the left result before evaluating
            // it.
            let a = self.value(lhs);
            let t = self.tmp();
            self.line(&format!("let {t} = {a};"));
            let test = if op == BinOp::And {
                t.clone()
            } else {
                format!("!{t}")
            };
            self.line(&format!("if ({test}) {{"));
            self.indent += 1;
            self.stmt(rhs, &Dest::Assign(t.clone()));
            self.indent -= 1;
            self.line("}");
            return t;
        }

        let vs = self.values_in_order(&[lhs, rhs]);
        if ty == OpTy::Structural {
            let mut typer = Typer::new(self.m);
            let ty = typer.type_of(lhs);
            return self.structural_js(op, &mut typer, ty, (lhs, &vs[0]), (rhs, &vs[1]));
        }
        self.binary_js(op, ty, &vs[0], &vs[1])
    }

    /// `a` and `b` are evaluated JS expressions. Does not handle `&&`, `||` and structural equality
    /// ([`equality`]).
    fn binary_js(&mut self, op: BinOp, ty: OpTy, a: &str, b: &str) -> String {
        let cmp = |js: &str| format!("({a} {js} {b})");
        match (ty, op) {
            (OpTy::Int, BinOp::Add) => format!("(({a} + {b}) | 0)"),
            (OpTy::Int, BinOp::Sub) => format!("(({a} - {b}) | 0)"),
            (OpTy::Int, BinOp::Mul) => format!("Math.imul({a}, {b})"),
            (OpTy::Int, BinOp::Div) => format!("{}({a}, {b})", self.rt("$idiv")),
            (OpTy::Int, BinOp::Rem) => format!("{}({a}, {b})", self.rt("$irem")),
            (OpTy::Int64, BinOp::Add) => format!("BigInt.asIntN(64, {a} + {b})"),
            (OpTy::Int64, BinOp::Sub) => format!("BigInt.asIntN(64, {a} - {b})"),
            (OpTy::Int64, BinOp::Mul) => format!("BigInt.asIntN(64, {a} * {b})"),
            (OpTy::Int64, BinOp::Div) => format!("{}({a}, {b})", self.rt("$ldiv")),
            (OpTy::Int64, BinOp::Rem) => format!("{}({a}, {b})", self.rt("$lrem")),
            // The unsigned types wrap modulo 2^n (`[fn.operator]`). A UInt8 or a UInt is a
            // non-negative number, so `/`, `%` and the comparisons need no change other than the
            // test for a zero divisor.
            (OpTy::UInt8, BinOp::Add) => format!("(({a} + {b}) & 255)"),
            (OpTy::UInt8, BinOp::Sub) => format!("(({a} - {b}) & 255)"),
            (OpTy::UInt8, BinOp::Mul) => format!("(({a} * {b}) & 255)"),
            (OpTy::UInt, BinOp::Add) => format!("(({a} + {b}) >>> 0)"),
            (OpTy::UInt, BinOp::Sub) => format!("(({a} - {b}) >>> 0)"),
            (OpTy::UInt, BinOp::Mul) => format!("(Math.imul({a}, {b}) >>> 0)"),
            (OpTy::UInt8 | OpTy::UInt, BinOp::Div) => format!("{}({a}, {b})", self.rt("$udiv")),
            (OpTy::UInt8 | OpTy::UInt, BinOp::Rem) => format!("{}({a}, {b})", self.rt("$urem")),
            (OpTy::UInt64, BinOp::Add) => format!("BigInt.asUintN(64, {a} + {b})"),
            (OpTy::UInt64, BinOp::Sub) => format!("BigInt.asUintN(64, {a} - {b})"),
            (OpTy::UInt64, BinOp::Mul) => format!("BigInt.asUintN(64, {a} * {b})"),
            (OpTy::UInt64, BinOp::Div) => format!("{}({a}, {b})", self.rt("$uldiv")),
            (OpTy::UInt64, BinOp::Rem) => format!("{}({a}, {b})", self.rt("$ulrem")),
            (OpTy::Float, BinOp::Add) => cmp("+"),
            (OpTy::Float, BinOp::Sub) => cmp("-"),
            (OpTy::Float, BinOp::Mul) => cmp("*"),
            (OpTy::Float, BinOp::Div) => cmp("/"),
            (OpTy::Float, BinOp::Rem) => cmp("%"),
            (OpTy::String, BinOp::Eq) => cmp("==="),
            (OpTy::String, BinOp::Ne) => cmp("!=="),
            (OpTy::String, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) => {
                format!("({}({a}, {b}) {} 0)", self.rt("$scmp"), cmp_op(op))
            }
            (
                OpTy::Int
                | OpTy::Int64
                | OpTy::UInt8
                | OpTy::UInt
                | OpTy::UInt64
                | OpTy::Float
                | OpTy::Bool,
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge,
            ) => cmp(cmp_op(op)),
            _ => panic!("invalid IR: binary {op:?} cannot be applied to {ty:?}"),
        }
    }

    fn lambda(&mut self, params: &[Local], body: &Expr, suspends: bool) -> String {
        let ps: Vec<String> = params.iter().map(|&p| self.local(p)).collect();
        let ps = ps.join(", ");
        // A lambda body is a separate function, so it does not continue enclosing loops, and its
        // failures return to the lambda's caller.
        let loops = std::mem::take(&mut self.loops);
        let fail_targets = std::mem::take(&mut self.fail_targets);
        let generator = std::mem::replace(&mut self.generator, suspends);
        let s = if suspends {
            self.suspending_lambda(params, &ps, body)
        } else if is_simple(body) {
            let v = self.value(body);
            format!("(({ps}) => ({v}))")
        } else {
            let body = self.function_body(body);
            format!("(({ps}) => {{\n{body}}})")
        };
        self.loops = loops;
        self.fail_targets = fail_targets;
        self.generator = generator;
        s
    }

    /// Returns the lambda body's statements indented one level deeper, including the indentation
    /// before the closing brace.
    fn function_body(&mut self, body: &Expr) -> String {
        let outer = std::mem::take(&mut self.out);
        self.indent += 1;
        self.stmt(body, &Dest::Return);
        self.indent -= 1;
        let mut inner = std::mem::replace(&mut self.out, outer);
        for _ in 0..self.indent {
            inner.push_str("  ");
        }
        inner
    }

    fn stmt(&mut self, e: &Expr, dest: &Dest) {
        match e {
            Expr::Let { var, value, body } => {
                self.let_(*var, value);
                self.stmt(body, dest);
            }
            Expr::If { cond, then, else_ } if !is_simple(e) => {
                let c = self.value(cond);
                self.line(&format!("if ({}) {{", unparen(&c)));
                self.indent += 1;
                self.stmt(then, dest);
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.stmt(else_, dest);
                self.indent -= 1;
                self.line("}");
            }
            Expr::Match { scrutinee, arms } => self.match_(scrutinee, arms, dest),
            // A call in return position can return a failure as is.
            Expr::Call {
                callee,
                args,
                fails: true,
                suspends,
            } if matches!(dest, Dest::Return) && self.fail_targets.is_empty() => {
                let call = self.call(callee, args, *suspends);
                self.emit_dest(dest, &call);
            }
            Expr::Fail(inner) => self.fail(inner),
            Expr::Escape { body, arms } => self.escape(body, arms, dest),
            Expr::With { binds, body } => self.with_(binds, body, dest),
            Expr::Loop { vars, inits, body } => {
                let es: Vec<&Expr> = inits.iter().collect();
                let vs = self.values_in_order(&es);
                let label = self.label("L");
                let cells: Vec<String> = (0..vars.len()).map(|_| self.tmp()).collect();
                if !cells.is_empty() {
                    let decls: Vec<String> = cells
                        .iter()
                        .zip(&vs)
                        .zip(vars.iter().zip(inits))
                        .map(|((c, v), (var, init))| {
                            // Unary plus: see `floats`.
                            if self.held_as_numbers.contains(var) && !floats::is_number(init) {
                                format!("{c} = +{v}")
                            } else {
                                format!("{c} = {v}")
                            }
                        })
                        .collect();
                    self.line(&format!("let {};", decls.join(", ")));
                }
                let mut owned = HashMap::new();
                for holders in linear_arrays(vars, body) {
                    let flag = self.tmp();
                    self.line(&format!("let {flag} = false;"));
                    owned.extend(holders.into_iter().map(|l| (l, flag.clone())));
                }
                self.line(&format!("{label}: for (;;) {{"));
                self.indent += 1;
                for (&var, cell) in vars.iter().zip(&cells) {
                    let name = self.local(var);
                    self.line(&format!("const {name} = {cell};"));
                }
                self.loops.push(LoopCtx {
                    label: label.clone(),
                    cells,
                    owned,
                    in_place: InPlace::None,
                });
                self.stmt(body, dest);
                self.loops.pop();
                if let Dest::Assign(_) = dest {
                    self.line(&format!("break {label};"));
                }
                self.indent -= 1;
                self.line("}");
            }
            Expr::Recur(args) => {
                let es: Vec<&Expr> = args.iter().collect();
                let vs = self.in_place(InPlace::All, |e| e.values_in_order(&es));
                let ctx = self.loops.last().expect("invalid IR: Recur outside a Loop");
                assert_eq!(
                    ctx.cells.len(),
                    vs.len(),
                    "invalid IR: wrong number of Recur arguments"
                );
                let assigns: Vec<String> = ctx
                    .cells
                    .iter()
                    .zip(&vs)
                    .map(|(c, v)| format!("{c} = {v};"))
                    .collect();
                let label = ctx.label.clone();
                for a in assigns {
                    self.line(&a);
                }
                self.line(&format!("continue {label};"));
            }
            _ => {
                let v = self.value(e);
                self.emit_dest(dest, &v);
            }
        }
    }

    /// Runs `emit` with [`LoopCtx::in_place`] of the innermost loop set to `mode`.
    fn in_place<T>(&mut self, mode: InPlace, emit: impl FnOnce(&mut Self) -> T) -> T {
        let set = |e: &mut Self, to| {
            let ctx = e.loops.last_mut().expect("invalid IR: outside a Loop");
            std::mem::replace(&mut ctx.in_place, to)
        };
        let outer = set(self, mode);
        let emitted = emit(self);
        set(self, outer);
        emitted
    }

    fn let_(&mut self, var: Local, value: &Expr) {
        let flag = self.loops.last().and_then(|l| l.owned.get(&var)).cloned();
        let v = match flag {
            Some(flag) => self.in_place(InPlace::Flag(flag), |e| e.value(value)),
            None => self.value(value),
        };
        let name = self.local(var);
        self.line(&format!("const {name} = {v};"));
    }

    fn match_(&mut self, scrutinee: &Expr, arms: &[Arm], dest: &Dest) {
        let v = self.value(scrutinee);
        let s = if matches!(scrutinee, Expr::Var(_) | Expr::Lit(_)) {
            v
        } else {
            let t = self.tmp();
            self.line(&format!("const {t} = {v};"));
            t
        };

        // Unless the destination is return, wrap in a labeled block so the arms can break out.
        let label = match dest {
            Dest::Return => None,
            Dest::Assign(_) => {
                let l = self.label("m");
                self.line(&format!("{l}: {{"));
                self.indent += 1;
                Some(l)
            }
        };

        let mut exhaustive = false;
        for arm in arms {
            let mut conds = Vec::new();
            let mut binds = Vec::new();
            self.pattern(&arm.pat, s.clone(), &mut conds, &mut binds);
            let mut opened = 0;
            if !conds.is_empty() {
                self.line(&format!("if ({}) {{", conds.join(" && ")));
                self.indent += 1;
                opened += 1;
            }
            for (l, access) in binds {
                let name = self.local(l);
                self.line(&format!("const {name} = {access};"));
            }
            if let Some(g) = &arm.guard {
                let gv = self.value(g);
                self.line(&format!("if ({}) {{", unparen(&gv)));
                self.indent += 1;
                opened += 1;
            }
            self.stmt(&arm.body, dest);
            if let Some(l) = &label {
                self.line(&format!("break {l};"));
            }
            for _ in 0..opened {
                self.indent -= 1;
                self.line("}");
            }
            if opened == 0 {
                // Arms after an irrefutable arm are unreachable.
                exhaustive = true;
                break;
            }
        }
        if !exhaustive {
            let u = self.rt("$unreachable");
            self.line(&format!("{u}();"));
        }

        if label.is_some() {
            self.indent -= 1;
            self.line("}");
        }
    }

    /// The conditions for `access` matching `p`, and the variables it binds. The conditions are
    /// ordered so they can be evaluated left to right.
    fn pattern(
        &self,
        p: &Pat,
        access: String,
        conds: &mut Vec<String>,
        binds: &mut Vec<(Local, String)>,
    ) {
        match p {
            Pat::Wild | Pat::Lit(Lit::Unit) => {}
            Pat::Bind(l) => binds.push((*l, access)),
            Pat::Lit(lit) => conds.push(format!("{access} === {}", lit_js(lit))),
            Pat::Ctor { ctor, fields } => {
                let def = &self.m.enums[ctor.enum_id];
                let variant = &def.variants[ctor.variant];
                assert_eq!(
                    fields.len(),
                    variant.fields.len(),
                    "wrong number of fields for {}",
                    variant.name
                );
                if def.variants.len() > 1 {
                    conds.push(format!("{access}.$tag === {}", ctor.variant));
                }
                for (i, f) in fields.iter().enumerate() {
                    let sub = format!("{access}{}", field_access(&variant.fields, i));
                    self.pattern(f, sub, conds, binds);
                }
            }
            Pat::Tuple(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.pattern(item, format!("{access}[{i}]"), conds, binds);
                }
            }
            Pat::List { elems, rest } => {
                let mut cur = access;
                for elem in elems {
                    conds.push(format!("{cur} !== null"));
                    self.pattern(elem, format!("{cur}.h"), conds, binds);
                    cur = format!("{cur}.t");
                }
                match rest {
                    None => conds.push(format!("{cur} === null")),
                    Some(r) => self.pattern(r, cur, conds, binds),
                }
            }
        }
    }
}

/// Parts of a string concatenation. Adjacent string literals are merged into one.
#[derive(Default)]
struct Pieces(Vec<(bool, String)>);

impl Pieces {
    fn text(&mut self, t: &str) {
        match self.0.last_mut() {
            Some((true, last)) => last.push_str(t),
            _ => self.0.push((true, t.to_owned())),
        }
    }

    fn js(&mut self, e: String) {
        self.0.push((false, e));
    }

    fn concat(self) -> String {
        let parts: Vec<String> = self
            .0
            .into_iter()
            .map(|(is_text, s)| if is_text { js_string(&s) } else { s })
            .collect();
        parts.join(" + ")
    }
}

/// Whether it can be emitted as a single JS expression with no statements.
fn is_simple(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) | Expr::Var(_) | Expr::Fn { .. } | Expr::Lambda { .. } => true,
        Expr::Let { .. }
        | Expr::Match { .. }
        | Expr::Loop { .. }
        | Expr::Recur(_)
        | Expr::Assert(_)
        | Expr::Fail(_)
        | Expr::Escape { .. }
        | Expr::With { .. } => false,
        Expr::Use { ctx, .. } => is_simple(ctx),
        Expr::Provide { base, bindings } => {
            base.as_deref().is_none_or(is_simple) && bindings.iter().all(|(_, h)| is_simple(h))
        }
        Expr::Handler { ops, .. } => ops.iter().all(is_simple),
        // A fallible call emits a statement that checks its result.
        Expr::Call { fails: true, .. } => false,
        Expr::Fiber { op, args } => !op.fails() && args.iter().all(is_simple),
        Expr::Call { callee, args, .. } => {
            let callee_simple = match callee {
                Callee::Direct { .. } => true,
                Callee::Indirect(c) | Callee::Op { handler: c, .. } => is_simple(c),
            };
            callee_simple && args.iter().all(is_simple)
        }
        Expr::Builtin { args, .. } | Expr::Ctor { args, .. } | Expr::Tuple(args) => {
            args.iter().all(is_simple)
        }
        Expr::Field { base, .. } => is_simple(base),
        Expr::List { elems, tail, .. } => {
            elems.iter().all(is_simple) && tail.as_deref().is_none_or(is_simple)
        }
        Expr::If { cond, then, else_ } => is_simple(cond) && is_simple(then) && is_simple(else_),
        Expr::Binary { lhs, rhs, .. } => is_simple(lhs) && is_simple(rhs),
        Expr::Unary { operand, .. } => is_simple(operand),
        Expr::Concat(parts) => parts.iter().all(|p| match p {
            StrPart::Lit(_) => true,
            StrPart::Value(v, _) => is_simple(v),
        }),
    }
}

/// Suspending functions become generators (`[target.impl-hint]`).
pub(crate) fn function_keyword(suspends: bool) -> &'static str {
    if suspends { "function*" } else { "function" }
}

/// Evaluating it has no effect and always yields the same value.
fn is_atom(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Lit(_) | Expr::Var(_) | Expr::Fn { .. } | Expr::Lambda { .. }
    )
}

/// Strips one pair of parentheses around the whole expression (for readable `if` conditions).
/// Not done when it contains a string, since parentheses could be miscounted.
fn unparen(s: &str) -> &str {
    let Some(inner) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')) else {
        return s;
    };
    if inner.contains(['"', '`']) {
        return s;
    }
    let mut depth = 0i32;
    for c in inner.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return s;
                }
            }
            _ => {}
        }
    }
    if depth == 0 { inner } else { s }
}

fn cmp_op(op: BinOp) -> &'static str {
    match op {
        BinOp::Eq => "===",
        BinOp::Ne => "!==",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        _ => unreachable!(),
    }
}

fn lit_js(lit: &Lit) -> String {
    match lit {
        Lit::Int(n) if *n < 0 => format!("({n})"),
        Lit::Int(n) => n.to_string(),
        Lit::Int64(n) if *n < 0 => format!("({n}n)"),
        Lit::Int64(n) => format!("{n}n"),
        Lit::UInt8(n) => n.to_string(),
        Lit::UInt(n) => n.to_string(),
        Lit::UInt64(n) => format!("{n}n"),
        Lit::Float(x) if x.is_nan() => "NaN".to_owned(),
        Lit::Float(x) if x.is_infinite() => {
            if *x > 0.0 {
                "Infinity".to_owned()
            } else {
                "(-Infinity)".to_owned()
            }
        }
        Lit::Float(x) if x.is_sign_negative() => format!("({x:?})"),
        Lit::Float(x) => format!("{x:?}"),
        Lit::Bool(b) => b.to_string(),
        Lit::String(s) => js_string(s),
        Lit::Unit => "undefined".to_owned(),
    }
}

pub(crate) fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn template_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '`' => out.push_str("\\`"),
            '\\' => out.push_str("\\\\"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn field_key(fields: &VariantFields, i: usize) -> String {
    match fields {
        VariantFields::Named(names) if names[i] == "__proto__" => "[\"__proto__\"]".to_owned(),
        VariantFields::Named(names) => names[i].clone(),
        _ => format!("${i}"),
    }
}

fn field_access(fields: &VariantFields, i: usize) -> String {
    match fields {
        VariantFields::Named(names) if names[i] == "__proto__" => "[\"__proto__\"]".to_owned(),
        VariantFields::Named(names) => format!(".{}", names[i]),
        _ => format!(".${i}"),
    }
}

fn unit_variant_name(enum_name: &str, variant: &str) -> String {
    format!("{}${}", sanitize(enum_name), sanitize(variant))
}

pub(crate) fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Whether the name can be written as an identifier in an export (ASCII only; reserved words are
/// allowed as export names).
pub(crate) fn is_identifier_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// The JS names of the module's top-level functions, by `FnId` index, all different (and different
/// from the shared values of variants without fields).
///
/// A copy made by monomorphization (`List.map[Int, String, {}, {}]`, `wrap[Int]#2`) gets the JS
/// name of the original, a `$`, and the words of its type arguments joined by `_`
/// (`List_map$Int_String`, `wrap$Int_2`): readable, and the `$` keeps it apart from the names of
/// functions without type arguments. Names that still clash get `$$2`, `$$3`, …. Locals are
/// `hint$<digits>` with a hint without `$` ([`Emitter::local`]), so a function name never equals
/// one: it has no `$`, or a `$` followed by something other than digits, or two `$`s.
fn function_names(m: &Module) -> (Vec<String>, HashSet<String>) {
    let mut used: HashSet<String> = m
        .enums
        .iter()
        .flat_map(|(_, def)| {
            def.variants
                .iter()
                .filter(|v| v.fields.is_empty())
                .map(|v| unit_variant_name(&def.name, &v.name))
        })
        .collect();
    let names = m
        .functions
        .iter()
        .map(|(_, f)| {
            let base = match f.name.split_once('[') {
                None => fn_name(&f.name),
                Some((name, args)) => {
                    let words: Vec<&str> = args
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .filter(|w| !w.is_empty())
                        .collect();
                    let mut args = words.join("_");
                    if args.starts_with(|c: char| c.is_ascii_digit()) {
                        args.insert(0, '_');
                    }
                    format!("{}${args}", fn_name(name))
                }
            };
            let mut name = base.clone();
            let mut k = 2;
            while !used.insert(name.clone()) {
                name = format!("{base}$${k}");
                k += 1;
            }
            name
        })
        .collect();
    (names, used)
}

/// The Emela name of a function, without the type arguments of a monomorphized copy (for defect
/// messages, which name what the source wrote).
pub(crate) fn source_name(name: &str) -> &str {
    name.split_once('[').map_or(name, |(base, _)| base)
}

/// The JS name of a top-level function. A `$` is added when it clashes with a reserved word or a
/// global used by generated code. The `$` in names of suspending copies made by lowering
/// (`List.map$suspend1`) is kept: it never appears in Emela names, so it cannot clash with the
/// original.
pub(crate) fn fn_name(name: &str) -> String {
    let s: String = name.split('$').map(sanitize).collect::<Vec<_>>().join("$");
    if JS_RESERVED.contains(&s.as_str()) || GENERATED_GLOBALS.contains(&s.as_str()) {
        format!("{s}$")
    } else {
        s
    }
}

/// JS keywords, literals, and strict-mode restricted identifiers (`arguments`, `eval`) that cannot
/// be used as a top-level function name or as the leading identifier of a bare global reference.
pub(crate) const JS_RESERVED: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "arguments",
    "eval",
];

/// Globals used directly by generated code; top-level Emela functions with these names get a `$`
/// suffix so they do not shadow them.
const GENERATED_GLOBALS: &[&str] = &[
    "undefined",
    "NaN",
    "Infinity",
    "globalThis",
    "Math",
    "BigInt",
    "Object",
    "Intl",
    "Symbol",
    "Number",
    "String",
    "Array",
    "Error",
];

/// The loop variables that the loop uses linearly as arrays, so that a copy the loop makes of one
/// can be written in place. Each comes with the other locals that hold its array: those that a
/// `let` of the loop body binds to what the array became.
///
/// In every iteration one local at a time holds the array of the variable at position `k`, at first
/// the variable itself. The variable qualifies when, in the order of evaluation, the loop body uses
/// the holder only
///
/// - as the array read by `Array.size`, `Array.get`, `Array.get_or` or an unchecked load, outside
///   any lambda (the read happens while the body runs);
/// - in an expression that passes the array on (see [`Linear::walk`]): the holder itself, an
///   `Array.set` of it or of the result of such an `Array.set`, or an `if`, a `match` or a `let`
///   that ends in one of these on every path. It is the value of a `let`, whose variable is then
///   the holder, or the `k`-th argument of a `Recur` of this loop;
/// - anywhere in an expression in tail position that ends the loop (no `Recur` of this loop in
///   it) once `walk` stops descending into it; any `Array.set` inside such an exit expression
///   makes a copy, while a `let` on an exit path that binds an `Array.set` of the holder can still
///   write in place when no later expression reads the old holder.
///
/// A local that was the holder is not used at all, nor is the holder after an `Array.set` of it.
///
/// Every `Recur` of this loop then passes at position `k` either the array the iteration started
/// with or the result of its last `Array.set`, and nothing else holds the result of an `Array.set`:
/// no lambda, no data structure and no other function has seen it, and no read follows a write to
/// it but through the new holder. The first `Array.set` of an evaluation of the loop copies the
/// array (the variable's initial value may be shared), and the later ones may write into that
/// copy, which no one else can observe.
fn linear_arrays(vars: &[Local], body: &Expr) -> Vec<HashSet<Local>> {
    (0..vars.len())
        .filter_map(|k| {
            let mut linear = Linear {
                k,
                holders: HashSet::from([vars[k]]),
                trail: Vec::new(),
                holder: Some(vars[k]),
                written: false,
                recurs_written: false,
            };
            (linear.walk(body, true) && linear.recurs_written).then_some(linear.holders)
        })
        .collect()
}

/// The state of [`linear_arrays`] for one loop variable, on the path being walked.
struct Linear {
    /// The position of the variable.
    k: usize,
    /// Every local that is or was the holder. Those of other paths stay in it: a local is bound
    /// once, so they do not occur on this one.
    holders: HashSet<Local>,
    /// Additions to `holders`, so a failed `let` value can undo its own before falling back to an
    /// exit expression.
    trail: Vec<Local>,
    /// The local that holds the array. `None` after an `Array.set`, until a `let` binds the result.
    holder: Option<Local>,
    /// Whether the path has an `Array.set` of the array.
    written: bool,
    /// Whether a path with an `Array.set` of the array reaches a `Recur`.
    recurs_written: bool,
}

impl Linear {
    /// Whether `e` uses the array linearly (see [`linear_arrays`]). `e` is an expression in tail
    /// position of the loop body if `tail`, and one that has to pass the array on otherwise.
    fn walk(&mut self, e: &Expr, tail: bool) -> bool {
        match e {
            Expr::Let { var, value, body } => {
                if !self.reads_only(value) {
                    let saved = (self.holder, self.written, self.trail.len());
                    if !self.walk(value, false) {
                        (self.holder, self.written) = (saved.0, saved.1);
                        for l in self.trail.drain(saved.2..) {
                            self.holders.remove(&l);
                        }
                        return tail && self.exit(e);
                    }
                    self.holders.insert(*var);
                    self.trail.push(*var);
                    self.holder = Some(*var);
                }
                self.walk(body, tail)
            }
            Expr::If { cond, then, else_ } => {
                if !self.reads_only(cond) {
                    return tail && self.exit(e);
                }
                self.branches([&**then, &**else_], tail)
            }
            Expr::Match { scrutinee, arms } => {
                if !self.reads_only(scrutinee)
                    || !arms
                        .iter()
                        .flat_map(|a| &a.guard)
                        .all(|g| self.reads_only(g))
                {
                    return tail && self.exit(e);
                }
                self.branches(arms.iter().map(|a| &a.body), tail)
            }
            Expr::Recur(args) if tail => {
                let linear = args.iter().enumerate().all(|(j, a)| {
                    if j == self.k {
                        self.walk(a, false)
                    } else {
                        self.reads_only(a)
                    }
                });
                self.recurs_written |= self.written;
                linear
            }
            // Any other expression in tail position ends the loop, unless it holds a `Recur` of
            // this loop somewhere this walk does not follow.
            _ if tail => self.exit(e),
            Expr::Var(l) => self.holds(*l),
            Expr::Builtin {
                op: Builtin::ArraySet,
                args,
                ..
            } => {
                // The emitter looks for the variable through nothing but `Array.set` (see
                // [`written_array`]).
                let linear = match args.split_first() {
                    Some((array @ (Expr::Var(_) | Expr::Builtin { .. }), rest)) => {
                        self.walk(array, false) && rest.iter().all(|a| self.reads_only(a))
                    }
                    _ => false,
                };
                self.holder = None;
                self.written = true;
                linear
            }
            _ => false,
        }
    }

    /// [`Linear::walk`] of expressions of which one is evaluated.
    fn branches<'a>(&mut self, es: impl IntoIterator<Item = &'a Expr>, tail: bool) -> bool {
        let (holder, before) = (self.holder, self.written);
        let mut written = before;
        let linear = es.into_iter().all(|e| {
            (self.holder, self.written) = (holder, before);
            let linear = self.walk(e, tail);
            written |= self.written;
            linear
        });
        (self.holder, self.written) = (None, written);
        linear
    }

    fn holds(&self, l: Local) -> bool {
        self.holder == Some(l)
    }

    fn exit(&self, e: &Expr) -> bool {
        !has_recur(e) && !mentions(e, &|l| self.holders.contains(&l) && !self.holds(l))
    }

    /// Whether every occurrence in `e` of a local that is or was the holder is the holder as the
    /// array of a read, outside any lambda.
    fn reads_only(&self, e: &Expr) -> bool {
        match e {
            Expr::Var(l) => !self.holders.contains(l),
            Expr::Builtin {
                op:
                    Builtin::ArraySize
                    | Builtin::ArrayGet
                    | Builtin::ArrayGetOr
                    | Builtin::ArrayLoadUnchecked,
                args,
                ..
            } => {
                let rest = match args.split_first() {
                    Some((Expr::Var(l), rest)) if self.holds(*l) => rest,
                    _ => &args[..],
                };
                rest.iter().all(|a| self.reads_only(a))
            }
            Expr::Lambda { body, .. } => !mentions(body, &|l| self.holders.contains(&l)),
            _ => {
                let mut ok = true;
                e.for_each_child(&mut |c| ok = ok && self.reads_only(c));
                ok
            }
        }
    }
}

/// The variable whose array `e` writes to, if `e` is an `Array.set` of a variable, or of the result
/// of such an `Array.set`.
fn written_array(e: &Expr) -> Option<Local> {
    match e {
        Expr::Builtin {
            op: Builtin::ArraySet,
            args,
            ..
        } => match args.first()? {
            Expr::Var(v) => Some(*v),
            inner => written_array(inner),
        },
        _ => None,
    }
}

/// Whether a local of which `is` holds occurs in `e`.
fn mentions(e: &Expr, is: &dyn Fn(Local) -> bool) -> bool {
    if let Expr::Var(l) = e {
        return is(*l);
    }
    let mut found = false;
    e.for_each_child(&mut |c| found = found || mentions(c, is));
    found
}

/// Whether `e` holds a `Recur` of the loop it is in: one outside every nested loop body and lambda.
fn has_recur(e: &Expr) -> bool {
    match e {
        Expr::Recur(_) => true,
        Expr::Loop { inits, .. } => inits.iter().any(has_recur),
        Expr::Lambda { .. } => false,
        _ => {
            let mut found = false;
            e.for_each_child(&mut |c| found |= has_recur(c));
            found
        }
    }
}

#[cfg(test)]
mod tests {
    use emela_core::build::*;

    use super::*;

    #[test]
    fn both_signs_of_nan_use_the_same_literal() {
        for n in [f64::NAN, -f64::NAN] {
            assert_eq!(lit_js(&Lit::Float(n)), "NaN");
        }
        assert_eq!(lit_js(&Lit::Float(-0.0)), "(-0.0)");
    }

    #[test]
    fn proto_is_a_computed_property_in_construction_and_access() {
        let fields = VariantFields::Named(vec!["value".into(), "__proto__".into()]);
        assert_eq!(field_key(&fields, 0), "value");
        assert_eq!(field_access(&fields, 0), ".value");
        assert_eq!(field_key(&fields, 1), r#"["__proto__"]"#);
        assert_eq!(field_access(&fields, 1), r#"["__proto__"]"#);
    }

    /// `Array.set(a, i, x)` on Int.
    fn set(a: Expr, i: Expr, x: Expr) -> Expr {
        builtin_ty(Builtin::ArraySet, vec![TypeId::INT], vec![a, i, x])
    }

    /// `Array.get_or(v, i, 0)` on Int.
    fn read(v: Local, i: i32) -> Expr {
        let args = vec![var(v), int(i), int(0)];
        builtin_ty(Builtin::ArrayGetOr, vec![TypeId::INT], args)
    }

    #[test]
    fn nested_sets_of_a_loop_variable_are_linear() {
        let mut m = Module::new();
        let (a, n) = (m.local("a", TypeId::UNIT), m.local("n", TypeId::INT));
        let linear = |array: Expr, count: Expr| {
            let recur = Expr::Recur(vec![array, count]);
            !linear_arrays(&[a, n], &if_(bool(true), var(a), recur)).is_empty()
        };
        let inner = || set(var(a), int(0), read(a, 1));

        assert!(linear(inner(), int(0)));
        assert!(linear(set(inner(), int(1), int(5)), int(0)));
        assert!(linear(
            set(set(inner(), int(1), int(5)), int(2), int(6)),
            int(0)
        ));
        // A read evaluated after the first write would see it.
        assert!(!linear(set(inner(), int(1), read(a, 0)), int(0)));
        assert!(!linear(set(inner(), read(a, 0), int(5)), int(0)));
        assert!(!linear(set(inner(), int(1), int(5)), read(a, 0)));
        // The array itself, stored where the loop does not follow it.
        assert!(!linear(
            set(set(var(a), int(0), var(a)), int(1), int(5)),
            int(0)
        ));
    }

    #[test]
    fn sets_bound_by_let_are_linear() {
        let mut m = Module::new();
        let [a, b, c, n, x] = ["a", "b", "c", "n", "x"].map(|l| m.local(l, TypeId::INT));
        let holders = |body: Expr| linear_arrays(&[a, n], &if_(bool(true), var(a), body));
        let linear = |body: Expr| !holders(body).is_empty();
        let recur = |array: Expr, count: Expr| Expr::Recur(vec![array, count]);
        let write = |v: Local| set(var(v), int(0), read(v, 1));

        let chain = |last: Expr| let_(b, write(a), let_(x, read(b, 0), let_(c, write(b), last)));
        assert_eq!(
            holders(chain(recur(var(c), read(c, 0)))),
            [HashSet::from([a, b, c])]
        );
        assert!(linear(chain(recur(write(c), var(x)))));
        assert!(linear(chain(if_(
            bool(true),
            Expr::Tuple(vec![var(c), var(c)]),
            recur(var(c), int(0))
        ))));
        // A `let` in the value of another.
        assert!(linear(let_(
            c,
            let_(b, write(a), write(b)),
            recur(var(c), int(0))
        )));

        // Each branch passes the array on, written or not.
        let branch = |then: Expr| let_(b, if_(bool(true), then, var(a)), recur(write(b), int(0)));
        assert!(linear(branch(write(a))));
        assert!(linear(let_(
            b,
            match_(read(a, 0), vec![arm(Pat::Wild, write(a))]),
            recur(var(b), int(0))
        )));
        assert!(linear(if_(
            bool(true),
            let_(b, write(a), recur(var(b), int(0))),
            recur(var(a), read(a, 0))
        )));
        // Another array, which the loop does not own.
        assert!(!linear(branch(var(n))));
        assert!(!linear(branch(set(var(n), int(0), int(1)))));

        // The array before the write, in any place after it.
        for late in [
            recur(var(a), int(0)),
            recur(var(b), read(a, 0)),
            recur(set(var(b), int(0), read(a, 0)), int(0)),
            let_(x, read(a, 0), recur(var(b), int(0))),
            if_(bool(true), var(a), recur(var(b), int(0))),
            if_(
                bool(true),
                Expr::Tuple(vec![var(a), var(b)]),
                recur(var(b), int(0)),
            ),
        ] {
            assert!(!linear(let_(b, write(a), late)));
        }
        // A read of the holder after a write of it in the same `Recur`.
        assert!(!linear(let_(b, write(a), recur(write(b), read(b, 0)))));

        // The holder where the loop does not follow it.
        let thunk = lambda(vec![], TypeId::INT, read(b, 0));
        for escaping in [
            thunk,
            Expr::Tuple(vec![var(b), int(0)]),
            call_value(var(n), vec![var(b)]),
        ] {
            let body = let_(x, escaping, recur(var(b), int(0)));
            assert!(!linear(let_(b, write(a), body)));
        }
        assert!(!linear(let_(b, write(a), recur(var(b), var(b)))));

        // No iteration follows the write, so the loop has nothing to gain.
        assert!(!linear(if_(
            bool(true),
            let_(b, write(a), var(b)),
            recur(var(a), int(0))
        )));

        // Exit paths that pass the current holder to a call inside a `let` or `if` condition.
        let exit_call = let_(
            x,
            call_value(var(n), vec![var(b)]),
            Expr::Tuple(vec![var(x), var(n)]),
        );
        assert_eq!(
            holders(let_(
                b,
                write(a),
                if_(bool(true), exit_call, recur(var(b), int(0)))
            )),
            [HashSet::from([a, b])]
        );
        let exit_if = if_(call_value(var(n), vec![var(b)]), int(1), int(2));
        assert!(linear(let_(
            b,
            write(a),
            if_(bool(true), exit_if, recur(var(b), int(0)))
        )));
        // A nested `let` inside an exit value must not stay in `holders` (its `Array.set` copies).
        let nested_exit = let_(
            x,
            let_(c, write(b), call_value(var(n), vec![var(c)])),
            Expr::Tuple(vec![var(b), var(x)]),
        );
        assert_eq!(
            holders(let_(
                b,
                write(a),
                if_(bool(true), nested_exit, recur(var(b), int(0)))
            )),
            [HashSet::from([a, b])]
        );
        // An exit `let` that still mentions the old holder after the write is rejected.
        let bad_exit = let_(
            x,
            call_value(var(n), vec![var(b)]),
            Expr::Tuple(vec![var(a), var(x)]),
        );
        assert!(!linear(let_(
            b,
            write(a),
            if_(bool(true), bad_exit, recur(var(b), int(0)))
        )));
    }

    #[test]
    fn monomorphized_names_are_readable_and_distinct() {
        let mut m = Module::new();
        let names = [
            "List.map",
            "List.map[Int, String, {}, {}]",
            "List.map$suspend8[Int, Int, {}, {suspends}]",
            "wrap[Option[Int]]",
            "wrap[Option[Int]]#2",
            "new",
            "new[{}]",
            "pair[(Int, String)]",
            "pair_Int[String]",
            "pair[Int_String]",
        ];
        for name in names {
            let f = m.declare(name, false);
            m.define(f, Vec::new(), TypeId::UNIT, Expr::Lit(Lit::Unit));
        }
        assert_eq!(
            function_names(&m).0,
            [
                "List_map",
                "List_map$Int_String",
                "List_map$suspend8$Int_Int_suspends",
                "wrap$Option_Int",
                "wrap$Option_Int_2",
                "new$",
                "new$$",
                "pair$Int_String",
                "pair_Int$String",
                // Clashes with `pair[(Int, String)]`.
                "pair$Int_String$$2",
            ]
        );
        assert_eq!(fn_name("globalThis"), "globalThis$");
    }
}
