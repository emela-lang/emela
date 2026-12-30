//! Prints the HIR in a readable form, for snapshot tests that check where names resolve to.
//!
//! - Source definitions are `Module.name` (`Module.Parent.name` for variants, operations, type
//!   parameters and the like)
//! - Prelude definitions are the bare name (`Int`, `Some`)
//! - Built-in module definitions are `@Module.name`
//! - Locals are `name#n`, numbered in order of first appearance in the dump
//! - Unresolved names are `<error>`

use std::fmt::Write;

use rustc_hash::FxHashMap;

use crate::hir::*;
use crate::source::{ModuleId, ModuleMap};

pub fn dump_module(program: &Program, modules: &ModuleMap, module: ModuleId) -> String {
    let mut dumper = Dumper {
        program,
        modules,
        out: String::new(),
        locals: FxHashMap::default(),
        indent: 0,
    };
    if let Some(items) = program.modules.get(module) {
        for &def in &items.items {
            dumper.item(def);
        }
    }
    dumper.out
}

struct Dumper<'a> {
    program: &'a Program,
    modules: &'a ModuleMap,
    out: String,
    locals: FxHashMap<LocalId, usize>,
    /// Added to the depth of every line, for inner handlers.
    indent: usize,
}

impl Dumper<'_> {
    fn line(&mut self, depth: usize, text: impl AsRef<str>) {
        let _ = writeln!(
            self.out,
            "{}{}",
            "  ".repeat(depth + self.indent),
            text.as_ref()
        );
    }

    fn def(&self, def: DefId) -> String {
        let data = &self.program.defs[def];
        if let Some(parent) = data.parent {
            let mut path = self.def(parent);
            path.push('.');
            path.push_str(&data.name);
            return path;
        }
        match &data.module {
            DefModule::Source(m) => format!("{}.{}", self.modules[*m].name, data.name),
            DefModule::Prelude => data.name.to_string(),
            DefModule::Builtin(m) => format!("@{m}.{}", data.name),
        }
    }

    fn local(&mut self, local: LocalId) -> String {
        let next = self.locals.len();
        let n = *self.locals.entry(local).or_insert(next);
        format!("{}#{n}", self.program.locals[local].name)
    }

    fn res(&mut self, res: Res) -> String {
        match res {
            Res::Def(def) => self.def(def),
            Res::Local(local) => self.local(local),
            Res::Err => "<error>".to_owned(),
        }
    }

    /// One side of an item of `with`: what it names, the label through which it names a handler
    /// member, or the capability whose handler member it opens (`WithItem`).
    fn supplied(
        &mut self,
        res: Res,
        label: Option<DefId>,
        cap: &Option<(ExprId, Label)>,
    ) -> String {
        if let Some((cap, name)) = cap {
            let cap = match &self.program.exprs[*cap].kind {
                ExprKind::Path(res) => self.res(*res),
                _ => "?".to_owned(),
            };
            return format!("{cap}.{}", name.name);
        }
        let target = self.res(res);
        match label {
            Some(label) => format!("{target} (through {})", self.def(label)),
            None => target,
        }
    }

    /// The capability right of `by` (`log`, `self.inner`).
    fn cap_path(&mut self, value: ExprId) -> String {
        match &self.program.exprs[value].kind {
            ExprKind::Path(res) => self.res(*res),
            ExprKind::Field { base, name } => format!("{}.{}", self.cap_path(*base), name.name),
            _ => "?".to_owned(),
        }
    }

    fn res_list(&mut self, items: &[(Res, Span)]) -> String {
        items
            .iter()
            .map(|(res, _)| self.res(*res))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Elements of an effect set. Type arguments are printed as `State[Int]`.
    fn effect_list(&mut self, items: &[EffectRef]) -> String {
        self.effects_joined(items, ", ")
    }

    /// The effects after the `:` of a handler, and of the type `use E1 + E2`.
    fn effect_sum(&mut self, items: &[EffectRef]) -> String {
        self.effects_joined(items, " + ")
    }

    fn effects_joined(&mut self, items: &[EffectRef], sep: &str) -> String {
        items
            .iter()
            .map(|item| {
                let res = self.res(item.res);
                format!("{res}{}", self.ty_args(&item.args))
            })
            .collect::<Vec<_>>()
            .join(sep)
    }

    /// Empty if there are none.
    fn ty_args(&mut self, args: &[TypeId]) -> String {
        if args.is_empty() {
            return String::new();
        }
        let args: Vec<String> = args.iter().map(|&t| self.ty(t)).collect();
        format!("[{}]", args.join(", "))
    }

    fn item(&mut self, def: DefId) {
        let data = &self.program.defs[def];
        let mut flags = String::new();
        if data.is_pub {
            flags.push_str(" pub");
        }
        if data.is_opaque {
            flags.push_str(" opaque");
        }
        let name = self.def(def);
        let Some(item) = self.program.items.get(def) else {
            self.line(0, format!("{} {name}{flags}", data.kind.describe()));
            return;
        };
        match item {
            Item::Fn(f) => {
                let mut header = format!("fn {name}{flags}");
                if f.sig.is_suspend {
                    header.push_str(" suspend");
                }
                if f.is_pure {
                    header.push_str(" pure");
                }
                if f.is_external {
                    header.push_str(" external");
                }
                for ext in &f.externals {
                    let args: Vec<String> = std::iter::once(ext.target.to_string())
                        .chain(ext.args.iter().map(|a| format!("{a:?}")))
                        .collect();
                    header.push_str(&format!("({})", args.join(", ")));
                }
                for ext in &f.exports {
                    let args: Vec<String> = std::iter::once(ext.target.to_string())
                        .chain(ext.args.iter().map(|a| format!("{a:?}")))
                        .collect();
                    header.push_str(&format!(" export({})", args.join(", ")));
                }
                for entry in &f.entries {
                    let adapter = match entry.adapter {
                        Some(res) => self.res(res),
                        None => "?".to_owned(),
                    };
                    header.push_str(&format!(" entry({adapter})"));
                }
                self.line(0, header);
                self.fn_body(1, &f.sig, f.body);
                for default in self.program.defaults_of(def) {
                    let name = self.def(default.def);
                    self.line(1, format!("default {name}"));
                    if let Some(Item::Fn(value)) = self.program.items.get(default.def)
                        && let Some(body) = value.body
                    {
                        self.expr(2, body);
                    }
                }
            }
            Item::Type(t) => {
                let intrinsic = if t.is_intrinsic { " intrinsic" } else { "" };
                self.line(0, format!("type {name}{flags}{intrinsic}"));
                self.type_params(1, &t.type_params);
                self.fields(1, &t.fields);
                if !t.derives.is_empty() {
                    let derives = self.res_list(&t.derives);
                    self.line(1, format!("derive {derives}"));
                }
                if let Some(ctor) = t.ctor {
                    let ctor = self.def(ctor);
                    self.line(1, format!("ctor {ctor}"));
                }
            }
            Item::Enum(e) => {
                self.line(0, format!("enum {name}{flags}"));
                self.type_params(1, &e.type_params);
                for &variant in &e.variants {
                    let fields = match self.program.items.get(variant) {
                        Some(Item::Ctor(ctor)) => self.fields_inline(&ctor.fields),
                        _ => String::new(),
                    };
                    let variant = self.def(variant);
                    self.line(1, format!("variant {variant}{fields}"));
                }
                if !e.derives.is_empty() {
                    let derives = self.res_list(&e.derives);
                    self.line(1, format!("derive {derives}"));
                }
            }
            Item::Error(e) => {
                let fields = self.fields_inline(&e.fields);
                self.line(0, format!("error {name}{fields}{flags}"));
                if !e.derives.is_empty() {
                    let derives = self.res_list(&e.derives);
                    self.line(1, format!("derive {derives}"));
                }
            }
            Item::Const(c) => {
                let ty =
                    c.ty.map(|t| format!(": {}", self.ty(t)))
                        .unwrap_or_default();
                self.line(0, format!("const {name}{ty}{flags}"));
                self.expr(1, c.value);
            }
            Item::Effect(e) => {
                let intrinsic = if e.is_intrinsic { " intrinsic" } else { "" };
                self.line(0, format!("effect {name}{flags}{intrinsic}"));
                if let Some(label) = &e.label {
                    let base = self.res(label.base);
                    self.line(1, format!("of {base}"));
                }
                self.type_params(1, &e.type_params);
                for &op in &e.ops {
                    let op_name = self.def(op);
                    let Some(Item::Op(op)) = self.program.items.get(op) else {
                        continue;
                    };
                    let suspend = if op.sig.is_suspend { " suspend" } else { "" };
                    self.line(1, format!("op {op_name}{suspend}"));
                    self.fn_body(2, &op.sig, None);
                }
                for &member in &e.members {
                    let member_name = self.def(member);
                    let Some(Item::Member(m)) = self.program.items.get(member) else {
                        continue;
                    };
                    let suspend = if m.sig.is_suspend { " suspend" } else { "" };
                    let effects = self.effect_sum(&m.effects);
                    let form = match m.kind {
                        MemberKind::Init => "",
                        MemberKind::Static => "static ",
                        MemberKind::Dyn => "dyn ",
                    };
                    self.line(
                        1,
                        format!("{form}handler member {member_name}{suspend}: {effects}"),
                    );
                    self.fn_body(2, &m.sig, None);
                }
            }
            Item::Member(_) => {}
            Item::Handler(h) => {
                let effects = self.effect_sum(&h.effects);
                let form = match h.kind {
                    HandlerKind::Plain => "handler",
                    HandlerKind::StaticMember => "static handler",
                    HandlerKind::Dyn { .. } => "dyn handler",
                    HandlerKind::Provide => "provide",
                };
                self.line(0, format!("{form} {name}{flags}: {effects}"));
                self.type_params(1, &h.type_params);
                for field in &h.fields {
                    let ty = self.ty(field.ty);
                    self.line(1, format!("field {}: {ty}", field.name));
                }
                if let Some(ctor) = h.ctor {
                    let ctor = self.def(ctor);
                    self.line(1, format!("ctor {ctor}"));
                }
                if let Some(init) = h.init {
                    self.line(1, if h.is_dyn() { "setup" } else { "init" });
                    self.params(2, &h.init_params);
                    self.expr(2, init);
                }
                if let Some((local, body)) = h.release {
                    let local = self.local(local);
                    self.line(1, format!("release {local}"));
                    self.expr(2, body);
                }
                for op in &h.ops {
                    let target = self.res(op.op);
                    let self_local = self.local(op.self_local);
                    let suspend = if op.is_suspend { " suspend" } else { "" };
                    self.line(
                        1,
                        format!("fn {} -> {target}{suspend} {self_local}", op.name.name),
                    );
                    self.params(2, &op.params);
                    if let Some(body) = op.body {
                        self.line(2, "body");
                        self.expr(3, body);
                    }
                }
                if let Some(member) = h.member {
                    let member = self.res(member);
                    self.line(1, format!("implements {member}"));
                }
                for &inner in &h.inner {
                    self.indent += 1;
                    self.item(inner);
                    self.indent -= 1;
                }
            }
            Item::Layer(l) => {
                let members = l
                    .members
                    .iter()
                    .map(|m| {
                        let parens = if m.args.is_some() { "(..)" } else { "" };
                        let ty_args = self.ty_args(&m.ty_args);
                        if let Some((cap, label)) = &m.cap {
                            format!("{}{parens}", self.cap_member_str(*cap, label))
                        } else {
                            format!("{}{ty_args}{parens}", self.res(m.res))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                self.line(0, format!("layer {name}{flags} {{ {members} }}"));
                if !l.params.is_empty() {
                    self.params(1, &l.params);
                }
                for m in &l.members {
                    if let Some(args) = &m.args {
                        let target = if let Some((cap, label)) = &m.cap {
                            self.cap_member_str(*cap, label)
                        } else {
                            self.res(m.res)
                        };
                        self.line(1, format!("args {target}"));
                        self.args(2, &args.args);
                    }
                }
            }
            Item::Trait(t) => {
                let supertraits = if t.supertraits.is_empty() {
                    String::new()
                } else {
                    format!(": {}", self.res_list(&t.supertraits))
                };
                self.line(0, format!("trait {name}{flags}{supertraits}"));
                for &f in &t.fns {
                    let fn_name = self.def(f);
                    self.line(1, format!("fn {fn_name}"));
                    if let Some(Item::TraitFn(item)) = self.program.items.get(f) {
                        self.fn_body(2, &item.sig, item.body);
                    }
                }
            }
            Item::Impl(i) => {
                let trait_ref = self.res(i.trait_ref);
                let self_ty = i.self_ty.map(|t| self.ty(t)).unwrap_or_default();
                self.line(0, format!("impl {self_ty}: {trait_ref}"));
                self.type_params(1, &i.type_params);
                for f in &i.fns {
                    let target = self.res(f.trait_fn);
                    self.line(1, format!("fn {} -> {target}", f.name.name));
                    self.params(2, &f.params);
                    if let Some(body) = f.body {
                        self.line(2, "body");
                        self.expr(3, body);
                    }
                }
            }
            Item::Ctor(_) | Item::Op(_) | Item::TraitFn(_) => {}
        }
    }

    fn fn_body(&mut self, depth: usize, sig: &FnSig, body: Option<ExprId>) {
        self.type_params(depth, &sig.type_params);
        self.params(depth, &sig.params);
        if let Some(ret) = sig.ret {
            let ret = self.ty(ret);
            self.line(depth, format!("ret {ret}"));
        }
        if let Some(fails) = &sig.fails {
            let fails = self.res_list(&fails.items);
            self.line(depth, format!("fails {{{fails}}}"));
        }
        if let Some(uses) = &sig.uses {
            let uses = self.effect_list(&uses.items);
            self.line(depth, format!("uses {{{uses}}}"));
        }
        if let Some(body) = body {
            self.line(depth, "body");
            self.expr(depth + 1, body);
        }
    }

    fn type_params(&mut self, depth: usize, params: &[TypeParam]) {
        for param in params {
            let name = self.def(param.def);
            let bounds = if param.bounds.is_empty() {
                String::new()
            } else {
                format!(": {}", self.res_list(&param.bounds))
            };
            self.line(depth, format!("type-param {name}{bounds}"));
        }
    }

    fn cap_member_str(&mut self, cap: ExprId, label: &Label) -> String {
        let cap = match self.program.exprs[cap].kind {
            ExprKind::Path(res) => self.res(res),
            _ => "?".to_owned(),
        };
        format!("{cap}.{}", label.name)
    }

    fn params(&mut self, depth: usize, params: &[Param]) {
        for param in params {
            let local = self.local(param.local);
            let ty = param
                .ty
                .map(|t| format!(": {}", self.ty(t)))
                .unwrap_or_default();
            self.line(depth, format!("param {local}{ty}"));
        }
    }

    fn fields(&mut self, depth: usize, fields: &Fields) {
        match fields {
            Fields::None => {}
            Fields::Named(fields) => {
                for field in fields {
                    let ty = self.ty(field.ty);
                    self.line(depth, format!("field {}: {ty}", field.name));
                }
            }
            Fields::Positional(tys) => {
                for &t in tys {
                    let ty = self.ty(t);
                    self.line(depth, format!("field {ty}"));
                }
            }
        }
    }

    fn fields_inline(&mut self, fields: &Fields) -> String {
        match fields {
            Fields::None => String::new(),
            Fields::Named(fields) => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, self.ty(f.ty)))
                    .collect();
                format!("({})", fields.join(", "))
            }
            Fields::Positional(tys) => {
                let tys: Vec<String> = tys.iter().map(|&t| self.ty(t)).collect();
                format!("({})", tys.join(", "))
            }
        }
    }

    fn ty(&mut self, ty: TypeId) -> String {
        match &self.program.types[ty].kind {
            TypeKind::Path { res, args } => {
                let mut s = self.res(*res);
                if !args.is_empty() {
                    let args: Vec<String> = args.iter().map(|&a| self.ty(a)).collect();
                    let _ = write!(s, "[{}]", args.join(", "));
                }
                s
            }
            TypeKind::SelfType => "Self".to_owned(),
            TypeKind::Unit => "()".to_owned(),
            TypeKind::Tuple(items) => {
                let items: Vec<String> = items.iter().map(|&t| self.ty(t)).collect();
                format!("({})", items.join(", "))
            }
            TypeKind::Fn {
                params,
                ret,
                fails,
                uses,
            } => {
                let params: Vec<String> = params.iter().map(|&t| self.ty(t)).collect();
                let mut s = format!("fn({})", params.join(", "));
                if let Some(ret) = ret {
                    let ret = self.ty(*ret);
                    let _ = write!(s, " -> {ret}");
                }
                if let Some(fails) = fails {
                    let fails = self.res_list(&fails.items);
                    let _ = write!(s, " fails {{{fails}}}");
                }
                if let Some(uses) = uses {
                    let uses = self.effect_list(&uses.items);
                    let _ = write!(s, " uses {{{uses}}}");
                }
                s
            }
            TypeKind::Cap(effect) => {
                format!("use {}", self.effect_sum(effect))
            }
            TypeKind::ErrorSet(set) => format!("fails {{{}}}", self.res_list(&set.items)),
            TypeKind::EffectSet(set) => format!("uses {{{}}}", self.effect_list(&set.items)),
            TypeKind::Missing => "missing".to_owned(),
        }
    }

    fn pat(&mut self, pat: PatId) -> String {
        match &self.program.pats[pat].kind {
            PatKind::Wild => "_".to_owned(),
            PatKind::Bind(local) => self.local(*local),
            PatKind::Lit(lit) => literal(lit),
            PatKind::Const(res) => format!("const {}", self.res(*res)),
            PatKind::Ctor { res, args, rest } => {
                let mut s = self.res(*res);
                if let Some(args) = args {
                    let mut items: Vec<String> = args
                        .iter()
                        .map(|arg| {
                            let pat = self.pat(arg.pat);
                            match &arg.label {
                                Some(label) => format!("{}: {pat}", label.name),
                                None => pat,
                            }
                        })
                        .collect();
                    if *rest {
                        items.push("..".to_owned());
                    }
                    let _ = write!(s, "({})", items.join(", "));
                }
                s
            }
            PatKind::Unit => "()".to_owned(),
            PatKind::Tuple(items) => {
                let items: Vec<String> = items.iter().map(|&p| self.pat(p)).collect();
                format!("({})", items.join(", "))
            }
            PatKind::List { elems, rest } => {
                let mut items: Vec<String> = elems.iter().map(|&p| self.pat(p)).collect();
                if let Some(rest) = rest {
                    let name = rest.binding.map(|l| self.local(l)).unwrap_or_default();
                    items.push(format!("..{name}"));
                }
                format!("[{}]", items.join(", "))
            }
            PatKind::Missing => "missing".to_owned(),
        }
    }

    fn expr(&mut self, depth: usize, expr: ExprId) {
        match &self.program.exprs[expr].kind {
            ExprKind::Missing => self.line(depth, "missing"),
            ExprKind::Lit(lit) => self.line(depth, literal(lit)),
            ExprKind::Interpolated(parts) => {
                self.line(depth, "interpolated");
                for part in parts {
                    match part {
                        StrPart::Text(text) => self.line(depth + 1, format!("{text:?}")),
                        StrPart::Interp(e) => self.expr(depth + 1, *e),
                    }
                }
            }
            ExprKind::Path(res) => {
                let res = self.res(*res);
                self.line(depth, res);
            }
            ExprKind::Field { base, name } => {
                self.line(depth, format!("field .{}", name.name));
                self.expr(depth + 1, *base);
            }
            ExprKind::Update { ctor, fields, base } => {
                self.line(depth, "update");
                self.expr(depth + 1, *ctor);
                self.args(depth + 1, fields);
                self.line(depth + 1, "..");
                self.expr(depth + 2, *base);
            }
            ExprKind::Call { callee, args } => {
                let delegated = self.program.delegations.get(expr).is_some();
                self.line(depth, if delegated { "delegate" } else { "call" });
                self.expr(depth + 1, *callee);
                self.args(depth + 1, args);
            }
            ExprKind::Unary { op, operand } => {
                self.line(depth, format!("{op:?}"));
                self.expr(depth + 1, *operand);
            }
            ExprKind::Binary { op, lhs, rhs } => {
                self.line(depth, format!("{op:?}"));
                self.expr(depth + 1, *lhs);
                self.expr(depth + 1, *rhs);
            }
            ExprKind::Unit => self.line(depth, "()"),
            ExprKind::Tuple(items) => {
                self.line(depth, "tuple");
                for &item in items {
                    self.expr(depth + 1, item);
                }
            }
            ExprKind::List { elems, rest } => {
                self.line(depth, "list");
                for &elem in elems {
                    self.expr(depth + 1, elem);
                }
                if let Some(rest) = rest {
                    self.line(depth + 1, "..");
                    self.expr(depth + 2, *rest);
                }
            }
            ExprKind::Block(block) => {
                self.line(depth, "block");
                for stmt in &block.stmts {
                    match stmt {
                        Stmt::Let { pat, ty, value } => {
                            let pat = self.pat(*pat);
                            let ty = ty.map(|t| format!(": {}", self.ty(t))).unwrap_or_default();
                            self.line(depth + 1, format!("let {pat}{ty} ="));
                            self.expr(depth + 2, *value);
                        }
                        Stmt::LocalFn(f) => {
                            let name = self.local(f.local);
                            let params: Vec<String> = f
                                .sig
                                .params
                                .iter()
                                .map(|p| {
                                    let ty =
                                        p.ty.map(|t| format!(": {}", self.ty(t)))
                                            .unwrap_or_default();
                                    format!("{}{ty}", self.local(p.local))
                                })
                                .collect();
                            let ret = f
                                .sig
                                .ret
                                .map(|t| format!(" -> {}", self.ty(t)))
                                .unwrap_or_default();
                            // A loop expression is lowered to a local fn called in place.
                            let keyword = match self.program.locals[f.local].kind {
                                LocalKind::Loop => "loop",
                                _ => "fn",
                            };
                            self.line(
                                depth + 1,
                                format!("{keyword} {name}({}){ret}", params.join(", ")),
                            );
                            self.expr(depth + 2, f.body);
                        }
                        Stmt::Expr(e) => self.expr(depth + 1, *e),
                    }
                }
                if let Some(tail) = block.tail {
                    self.expr(depth + 1, tail);
                }
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.line(depth, "if");
                self.expr(depth + 1, *cond);
                self.expr(depth + 1, *then_branch);
                if let Some(e) = else_branch {
                    self.line(depth, "else");
                    self.expr(depth + 1, *e);
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.line(depth, "match");
                self.expr(depth + 1, *scrutinee);
                self.arms(depth + 1, arms);
            }
            ExprKind::Escape { expr, arms } => {
                self.line(depth, "escape");
                self.expr(depth + 1, *expr);
                self.arms(depth + 1, arms);
            }
            ExprKind::Fail(e) => {
                self.line(depth, "fail");
                self.expr(depth + 1, *e);
            }
            ExprKind::Divert(e) => {
                self.line(depth, "divert !");
                self.expr(depth + 1, *e);
            }
            ExprKind::Rejoin { expr, error } => {
                match error {
                    Some((res, _)) => {
                        let res = self.res(*res);
                        self.line(depth, format!("rejoin ?{res}?"));
                    }
                    None => self.line(depth, "rejoin ?"),
                }
                self.expr(depth + 1, *expr);
            }
            ExprKind::Assert(e) => {
                self.line(depth, "assert");
                self.expr(depth + 1, *e);
            }
            ExprKind::Use { effect, args } => {
                let effect = self.res(*effect);
                let args = self.ty_args(args);
                self.line(depth, format!("use {effect}{args}"));
            }
            ExprKind::Provide { handler } => {
                self.indent += depth;
                self.item(*handler);
                self.indent -= depth;
            }
            ExprKind::With { handlers, body } => {
                let parens = |args: &Option<SupplyArgs>| if args.is_some() { "(..)" } else { "" };
                let names = handlers
                    .iter()
                    .map(|item| {
                        let target = self.supplied(item.res, item.label, &item.cap);
                        let bind = match item.bind {
                            Some(local) => format!("{} = ", self.local(local)),
                            None => String::new(),
                        };
                        let ty_args = self.ty_args(&item.ty_args);
                        let label = format!("{bind}{target}{ty_args}{}", parens(&item.args));
                        match item.by {
                            Some((by, _)) => {
                                let by = match item.by_value {
                                    Some(value) => self.cap_path(value),
                                    None => self.supplied(by, item.by_label, &item.by_cap),
                                };
                                let by_args = self.ty_args(&item.by_args);
                                format!("{label} by {by}{by_args}{}", parens(&item.by_init_args))
                            }
                            None => label,
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                self.line(depth, format!("with {names}"));
                for item in handlers {
                    for args in [&item.args, &item.by_init_args].into_iter().flatten() {
                        self.line(depth + 1, "args");
                        self.args(depth + 2, &args.args);
                    }
                }
                self.expr(depth + 1, *body);
            }
            ExprKind::Lambda { params, body } => {
                let params: Vec<String> = params.iter().map(|p| self.local(p.local)).collect();
                self.line(depth, format!("lambda({})", params.join(", ")));
                self.expr(depth + 1, *body);
            }
        }
    }

    fn args(&mut self, depth: usize, args: &[Arg]) {
        for arg in args {
            match &arg.label {
                Some(label) if arg.punned => {
                    self.line(depth, format!("{}: (punned)", label.name));
                    self.expr(depth + 1, arg.value);
                }
                Some(label) => {
                    self.line(depth, format!("{}:", label.name));
                    self.expr(depth + 1, arg.value);
                }
                None => self.expr(depth, arg.value),
            }
        }
    }

    fn arms(&mut self, depth: usize, arms: &[Arm]) {
        for arm in arms {
            let pat = self.pat(arm.pat);
            self.line(depth, format!("arm {pat}"));
            if let Some(guard) = arm.guard {
                self.line(depth + 1, "guard");
                self.expr(depth + 2, guard);
            }
            self.expr(depth + 1, arm.body);
        }
    }
}

fn literal(lit: &Literal) -> String {
    match lit {
        Literal::Int(n) | Literal::Float(n) => n.to_string(),
        Literal::String(s) => format!("{s:?}"),
    }
}
