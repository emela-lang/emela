//! Emits effects (spec chapter 8) and external functions (spec chapter 12).
//!
//! Handlers are passed as arguments and called directly (spec 16.5). The evidence table is an
//! object mapping effect names to handler values, passed as the last argument of functions and
//! lambdas whose R is not empty. The empty table is `null`: every call that passes a function without
//! effects to one that is generic in them makes one. `with` creates a new object extending the table
//! via `__proto__` (the outer table is left unchanged). A handler value is an object mapping operation
//! names to functions.
//!
//! An external function becomes a wrapper that calls the host function. Thrown exceptions become
//! defects (spec 12.5), lone surrogates in strings received from the host are replaced with
//! U+FFFD (spec 12.5), an unsigned integer received from the host is checked to be in the range of
//! its type, and a Bytes received from the host is checked to be a `Uint8Array` and copied
//! (`[target.js.value]`). The wrapper for an `@external suspend fn` is a generator that awaits the
//! Promise the host returns, passing an AbortSignal as the last argument (spec 12.2).

use std::collections::HashSet;

use emela_core::{
    EffectId, Expr, External, FnId, Function, HostModule, HostRef, Module, Release, Type, TypeId,
    WithBind,
};

use super::{
    Dest, Emitter, JS_RESERVED, function_keyword, is_identifier_name, js_string, sanitize,
    source_name,
};

/// Whether evaluating `e` may suspend (a suspending call or fiber operation outside lambdas).
fn may_suspend(e: &Expr) -> bool {
    match e {
        Expr::Lambda { .. } => false,
        Expr::Call { suspends: true, .. } => true,
        Expr::Fiber { op, .. } if op.suspends() => true,
        _ => {
            let mut found = false;
            e.for_each_child(&mut |c| found = found || may_suspend(c));
            found
        }
    }
}

/// The evidence table key. For an effect with type arguments (`State.State[Int]`, spec 8.1),
/// turning the name into an identifier could collapse the type argument delimiters and collide,
/// so the IR effect index is appended to keep keys distinct.
///
/// Keys start with an uppercase letter (effect names do), so they never shadow a name on
/// `Object.prototype` that the table would otherwise inherit.
pub(crate) fn effect_key(m: &Module, effect: EffectId) -> String {
    let name = &m.effects[effect].name;
    if name.contains('[') {
        format!("{}${}", sanitize(name), effect.into_raw().into_u32())
    } else {
        sanitize(name)
    }
}

/// Accessing an operation on a handler value (`.print_line`).
pub(crate) fn op_access(name: &str) -> String {
    if name == "__proto__" {
        "[\"__proto__\"]".to_owned()
    } else {
        format!(".{name}")
    }
}

/// A key in a handler value's object literal.
fn op_key(name: &str) -> String {
    if name == "__proto__" {
        "[\"__proto__\"]".to_owned()
    } else {
        name.to_owned()
    }
}

/// Percent-encodes a `file:` URL path segment sequence (`[target.js.external]`).
fn push_url_path_bytes(url: &mut String, s: &str, convert_backslash: bool) {
    for mut b in s.bytes() {
        if convert_backslash && b == b'\\' {
            b = b'/';
        }
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
}

fn is_windows_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

fn windows_drive_url(s: &str) -> String {
    let mut url = String::from("file:///");
    url.push_str(&s[..2]);
    push_url_path_bytes(&mut url, &s[2..], true);
    url
}

fn unc_url(rest: &str) -> Option<String> {
    let sep = rest.find(['\\', '/'])?;
    let host = &rest[..sep];
    let path = &rest[sep..];
    if host.is_empty() {
        return None;
    }
    let mut url = String::from("file://");
    for b in host.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    push_url_path_bytes(&mut url, path, true);
    Some(url)
}

/// An import specifier. Absolute paths (rewritten by lowering to files next to the source) become
/// `file:` URLs; anything else (`node:fs`, package names) is kept as written.
pub(crate) fn module_specifier(module: &str) -> String {
    if module.starts_with('/') {
        let mut url = String::from("file://");
        push_url_path_bytes(&mut url, module, false);
        return url;
    }
    if let Some(verbatim) = module.strip_prefix(r"\\?\") {
        if verbatim
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\") || p.eq_ignore_ascii_case("UNC/"))
            && let Some(url) = unc_url(&verbatim[4..])
        {
            return url;
        }
        if is_windows_drive_path(verbatim) {
            return windows_drive_url(verbatim);
        }
        return module.to_owned();
    }
    if is_windows_drive_path(module) {
        return windows_drive_url(module);
    }
    if let Some(rest) = module.strip_prefix(r"\\")
        && !rest.starts_with(r".\")
        && !rest.starts_with("./")
        && let Some(url) = unc_url(rest)
    {
        return url;
    }
    module.to_owned()
}

impl Emitter<'_> {
    /// `{ __proto__: base, Console: h }`, or the base itself (`null` if there is none) without bindings.
    ///
    /// Each `with` makes a new table chained to the outer one instead of writing into it. A
    /// capability taken out of the outer table, or a closure that captured the outer table, keeps
    /// seeing the outer handlers.
    pub(super) fn provide(&mut self, base: Option<&Expr>, bindings: &[(EffectId, Expr)]) -> String {
        let mut es: Vec<&Expr> = base.into_iter().collect();
        es.extend(bindings.iter().map(|(_, h)| h));
        let mut vs = self.values_in_order(&es);
        let base = match base {
            Some(_) => vs.remove(0),
            None => "null".to_owned(),
        };
        if bindings.is_empty() {
            return base;
        }
        let mut s = format!("{{ __proto__: {base}");
        for ((effect, _), v) in bindings.iter().zip(vs) {
            s.push_str(&format!(", {}: {v}", effect_key(self.m, *effect)));
        }
        s.push_str(" }");
        s
    }

    /// `{ print_line: (text) => …, … }`.
    pub(super) fn handler(&mut self, effect: EffectId, ops: &[Expr]) -> String {
        let m = self.m;
        let names = &m.effects[effect].ops;
        assert_eq!(
            names.len(),
            ops.len(),
            "invalid IR: wrong number of handler operations"
        );
        let es: Vec<&Expr> = ops.iter().collect();
        let vs = self.values_in_order(&es);
        let fields: Vec<String> = names
            .iter()
            .zip(vs)
            .map(|(op, v)| format!("{}: {v}", op_key(&op.name)))
            .collect();
        format!("{{ {} }}", fields.join(", "))
    }

    /// Bindings of a `with` without release (handler values and evidence tables).
    pub(super) fn with_binds(&mut self, binds: &[WithBind]) {
        for b in binds {
            assert!(
                b.release.is_none(),
                "bindings with release are emitted by with_"
            );
            self.bind(b);
        }
    }

    fn bind(&mut self, b: &WithBind) -> String {
        let v = self.value(&b.value);
        let name = self.local(b.var);
        self.line(&format!("const {name} = {v};"));
        name
    }

    /// Statements that pass the value of a `with` to `dest` (spec 14.2, 14.4).
    ///
    /// For each binding with release, the later bindings and the body are wrapped in `try`, and
    /// release is evaluated in `finally`. A failure of a later binding (init) or of the body leaves
    /// the `try` by `return` or `break`, so releases run in reverse binding order. When unwinding
    /// while suspended, the runtime throws `$Interrupted` into the waiting continuation, which
    /// runs the same `finally` from the inside out. Throwing replaced closing the generator with
    /// `gen.return()` so that interruption works per fiber: a scope (`$scope`) can catch the
    /// interruption aimed at its body on the way.
    ///
    /// ```js
    /// const h$1 = Pool();
    /// let $t0;                         // what the body threw (a defect or $Interrupted)
    /// try {
    ///   …                              // later bindings and the body
    /// } catch ($e) {
    ///   $t0 = $e;
    ///   throw $e;
    /// } finally {
    ///   $hold();                       // only when the release may suspend (spec 11.4)
    ///   try {
    ///     …                            // release
    ///   } catch ($e) {
    ///     throw $releaseDefect($t0, $e, "Pool");
    ///   } finally {
    ///     $unhold($t0, "Pool");
    ///   }
    /// }
    /// ```
    pub(super) fn with_(&mut self, binds: &[WithBind], body: &Expr, dest: &Dest) {
        let mut open: Vec<(String, &Release)> = Vec::new();
        for b in binds {
            self.bind(b);
            if let Some(r) = &b.release {
                let thrown = self.tmp();
                self.line(&format!("let {thrown};"));
                self.line("try {");
                self.indent += 1;
                open.push((thrown, r));
            }
        }
        self.stmt(body, dest);
        for (thrown, r) in open.into_iter().rev() {
            self.indent -= 1;
            self.line("} catch ($e) {");
            self.line(&format!("  {thrown} = $e;"));
            self.line("  throw $e;");
            self.line("} finally {");
            self.indent += 1;
            // A release that may suspend is not interrupted until it ends (spec 11.4).
            let holds = may_suspend(&r.body);
            if holds {
                let f = self.rt("$hold");
                self.line(&format!("{f}();"));
            }
            self.line("try {");
            self.indent += 1;
            // The release value is discarded. It cannot fail (E is empty, spec 8.4), so it needs
            // no target.
            let v = self.value(&r.body);
            if !super::is_atom(&r.body) {
                self.line(&format!("{v};"));
            }
            self.indent -= 1;
            let handler = js_string(&r.handler);
            let merge = self.rt("$releaseDefect");
            self.line("} catch ($e) {");
            self.line(&format!("  throw {merge}({thrown}, $e, {handler});"));
            self.line("} finally {");
            if holds {
                let f = self.rt("$unhold");
                self.line(&format!("  {f}({thrown}, {handler});"));
            }
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
    }

    /// The wrapper of an external function. Without a JS `@external`, calling it is a defect
    /// (lowering already reports functions reachable from the entry, so only unreachable ones get
    /// here).
    ///
    /// The wrapper of an `@external suspend fn` (`Function::suspends`) is a generator: it awaits
    /// the host function's return value (a Promise) with `yield $await(…)` and converts the
    /// resolved value by the same rules as a return value. On rejection, the driver turns the
    /// reason into a defect with `$foreign` and throws it at the waiting point (spec 12.5).
    pub(super) fn external_fn(&mut self, id: FnId, f: &Function, ext: &External) {
        let params: Vec<String> = f.params.iter().map(|&p| self.local(p)).collect();
        let param_tys: Vec<TypeId> = f.params.iter().map(|&p| self.m.locals[p].ty).collect();
        self.line(&format!(
            "{} {}({}) {{",
            function_keyword(f.suspends),
            self.fn_js(id),
            params.join(", ")
        ));
        self.indent += 1;
        let callee = ext.binding("js").map(|b| match &b.host {
            HostRef::Global(path) => global_ref(path, &self.top_level_names),
            HostRef::Import { module, name } => {
                let specifier = match module {
                    HostModule::Named(m) | HostModule::File(m) => m.clone(),
                    HostModule::Bundled(path) => format!("./{}/{path}", crate::BUNDLED_DIR),
                };
                self.import(&specifier, name)
            }
        });
        let site = Site::Return(source_name(&f.name));
        match callee {
            Some(callee) => {
                let args: Vec<String> = params
                    .iter()
                    .zip(&param_tys)
                    .map(|(p, &ty)| self.convert(ty, p, Dir::ToHost, 0, &site))
                    .collect();
                let foreign = self.rt("$foreign");
                if f.suspends {
                    self.suspending_external(&callee, &args, f.ret, foreign, &site);
                    self.indent -= 1;
                    self.line("}");
                    return;
                }
                let call = format!("{callee}({})", args.join(", "));
                self.line("try {");
                self.indent += 1;
                match f.ret {
                    TypeId::UNIT => {
                        self.line(&format!("{call};"));
                        self.line("return undefined;");
                    }
                    ret => {
                        let v = self.convert(ret, &call, Dir::FromHost, 0, &site);
                        self.line(&format!("return {v};"));
                    }
                }
                self.indent -= 1;
                self.line("} catch ($e) {");
                self.line(&format!("  throw {foreign}($e);"));
                self.line("}");
            }
            None => {
                let no = self.rt("$noExternal");
                self.line(&format!(
                    "return {no}({});",
                    js_string(source_name(&f.name))
                ));
            }
        }
        self.indent -= 1;
        self.line("}");
    }

    /// The function the host calls for an exported fn (`[target.js.module]`), named `name`. It
    /// converts the arguments from the host, calls the fn as one launch and converts its value
    /// back. A fn that may suspend returns a Promise of the value, which rejects with the defect or
    /// the interruption the launch ends with; one that does not suspend returns the value and
    /// throws a defect.
    ///
    /// With `serve`, it is the `fetch` of an HTTP service (`[lib.http-service]`): it also takes the
    /// arguments the host passes after the request, and `$serve` resolves its Promise when the
    /// launch hands over the response, before the launch ends.
    pub(super) fn host_export_fn(&mut self, id: FnId, f: &Function, name: &str, serve: bool) {
        let mut params: Vec<String> = (0..f.params.len()).map(|i| format!("$p{i}")).collect();
        let serve = serve && f.suspends && params.len() == 1;
        if serve {
            params.extend(["$env".to_owned(), "$ctx".to_owned()]);
        }
        self.line(&format!("function {name}({}) {{", params.join(", ")));
        self.indent += 1;
        let fn_name = source_name(&f.name);
        let args: Vec<String> = params
            .iter()
            .zip(&f.params)
            .map(|(p, &local)| {
                let local = &self.m.locals[local];
                let site = Site::Arg(fn_name, local.hint.clone());
                self.convert(local.ty, p, Dir::FromHost, 0, &site)
            })
            .collect();
        let call = format!("{}({})", self.fn_js(id), args.join(", "));
        let site = Site::Return(fn_name);
        if serve {
            let launch = self.rt("$export");
            let serve = self.rt("$serve");
            self.line(&format!(
                "return {serve}($p0, $ctx, () => {launch}({call}));"
            ));
        } else if f.suspends {
            let launch = self.rt("$export");
            let value = self.convert(f.ret, "$v", Dir::ToHost, 0, &site);
            if value == "$v" {
                self.line(&format!("return {launch}({call});"));
            } else {
                self.line(&format!("return {launch}({call}).then(($v) => {value});"));
            }
        } else {
            let value = self.convert(f.ret, &call, Dir::ToHost, 0, &site);
            self.line(&format!("return {value};"));
        }
        self.indent -= 1;
        self.line("}");
    }

    /// Calls the host function `callee` with `args` (converted JS expressions) and an AbortSignal
    /// as the last argument (spec 12.2). The runtime aborts it when the waiting fiber is
    /// interrupted.
    fn suspending_external(
        &mut self,
        callee: &str,
        args: &[String],
        ret: TypeId,
        foreign: &str,
        site: &Site<'_>,
    ) {
        let host_call = self.rt("$hostCall");
        self.line(&format!("const $c = {host_call}();"));
        let mut args = args.to_vec();
        args.push("$c.signal".to_owned());
        self.line("try {");
        self.line(&format!("  $c.promise = {callee}({});", args.join(", ")));
        self.line("} catch ($e) {");
        self.line(&format!("  throw {foreign}($e);"));
        self.line("}");
        let Site::Return(name) = site else {
            unreachable!("a host function returns its result");
        };
        // A function that answered on the spot leaves nothing to wait for.
        let host_wait = self.scheduler_fn(|s| s.host_wait);
        let checkpoint = self.scheduler_fn(|s| s.checkpoint);
        let (host_wait, checkpoint) = (
            format!("{host_wait}($c, {})", js_string(name)),
            format!("{checkpoint}()"),
        );
        self.line(&format!("yield* $c.waits() ? {host_wait} : {checkpoint};"));
        let wait = "$c.result()";
        match ret {
            TypeId::UNIT => {
                self.line(&format!("{wait};"));
                self.line("return undefined;");
            }
            ret => {
                self.line(&format!("const $v = {wait};"));
                let v = self.convert(ret, "$v", Dir::FromHost, 0, site);
                self.line(&format!("return {v};"));
            }
        }
    }

    /// Imports `name` from the module and returns its local name. Each is imported only once.
    fn import(&mut self, module: &str, name: &str) -> String {
        if let Some((_, _, local)) = self
            .imports
            .iter()
            .find(|(m, n, _)| m == module && n == name)
        {
            return local.clone();
        }
        let local = format!("$ext{}", self.imports.len());
        self.imports
            .push((module.to_owned(), name.to_owned(), local.clone()));
        local
    }

    /// The JS expression converting `v` (a JS expression, used once) of type `ty` across the
    /// boundary in direction `dir` (spec 12.4, 12.5). Strings from the host are made well formed,
    /// unsigned integers from the host are checked to be in the range of their type, Bytes and
    /// Arrays from the host are checked and copied, an Array's elements converted one by one
    /// (`[target.js.value]`), and callbacks are wrapped to convert their arguments and results;
    /// other values pass as is. `site` says what `v` is, for the defect message of a
    /// value that is not a `Uint8Array` or not an array (also when it is an element of an
    /// Array).
    fn convert(&mut self, ty: TypeId, v: &str, dir: Dir, depth: usize, site: &Site<'_>) -> String {
        let m = self.m;
        match (m.ty(ty), dir) {
            (Type::String, Dir::FromHost) => format!("{}({v})", self.rt("$wellFormed")),
            (Type::Bytes, Dir::FromHost) => {
                let message = match site {
                    Site::Return(f) => format!(
                        "external function `{f}` returned a value that is not a `Uint8Array`"
                    ),
                    Site::Arg(f, x) => format!("argument `{x}` of `{f}` is not a `Uint8Array`"),
                };
                format!("{}({v}, {})", self.rt("$hostBytes"), js_string(&message))
            }
            (Type::UInt8 | Type::UInt | Type::UInt64, Dir::FromHost) => {
                // The largest value of a UInt8 or a UInt, which are numbers; a UInt64 is a bigint.
                let (name, max) = match m.ty(ty) {
                    Type::UInt8 => ("UInt8", Some("255")),
                    Type::UInt => ("UInt", Some("4294967295")),
                    _ => ("UInt64", None),
                };
                let message = match site {
                    Site::Return(f) => format!(
                        "external function `{f}` returned a value outside the range of `{name}`"
                    ),
                    Site::Arg(f, x) => {
                        format!("argument `{x}` of `{f}` is outside the range of `{name}`")
                    }
                };
                match max {
                    Some(max) => format!(
                        "{}({v}, {max}, {})",
                        self.rt("$hostUint"),
                        js_string(&message)
                    ),
                    None => format!("{}({v}, {})", self.rt("$hostUint64"), js_string(&message)),
                }
            }
            (Type::Array(elem), Dir::FromHost) => {
                let message = match site {
                    Site::Return(f) => {
                        format!("external function `{f}` returned a value that is not an array")
                    }
                    Site::Arg(f, x) => format!("argument `{x}` of `{f}` is not an array"),
                };
                let x = format!("$e{depth}");
                let element = self.convert(*elem, &x, dir, depth + 1, site);
                let convert = if element == x {
                    "null".to_owned()
                } else {
                    format!("(({x}) => {element})")
                };
                format!(
                    "{}({v}, {}, {convert})",
                    self.rt("$hostArray"),
                    js_string(&message)
                )
            }
            // The elements of an Array passed to the host are boundary types other than
            // functions, which pass as they are, so the Array does too (the host does not modify
            // it, `[ext.boundary]`).
            (Type::Fn(f), _) => {
                let (params, ret) = (&f.params, f.ret);
                // Callback arguments convert the opposite way; return values the same way.
                let names: Vec<String> = (0..params.len())
                    .map(|i| format!("$a{depth}_{i}"))
                    .collect();
                // The parameters of a function type have no names, so a callback's argument is
                // named by its position from 1, with the function the boundary belongs to.
                let f = site.function();
                let args: Vec<String> = params
                    .iter()
                    .zip(&names)
                    .enumerate()
                    .map(|(i, (&p, n))| {
                        let site = Site::Arg(f, (i + 1).to_string());
                        self.convert(p, n, dir.flip(), depth + 1, &site)
                    })
                    .collect();
                let call = format!("$f{depth}({})", args.join(", "));
                let body = self.convert(ret, &call, dir, depth + 1, &Site::Return(f));
                format!("(($f{depth}) => ({}) => {body})({v})", names.join(", "))
            }
            _ => v.to_owned(),
        }
    }
}

/// What a value crossing the boundary is, for its defect message: the return value of a function
/// (or the value a suspending one resolves to), or its argument `x`.
enum Site<'a> {
    Return(&'a str),
    Arg(&'a str, String),
}

impl<'a> Site<'a> {
    fn function(&self) -> &'a str {
        match self {
            Site::Return(f) | Site::Arg(f, _) => f,
        }
    }
}

#[derive(Clone, Copy)]
enum Dir {
    ToHost,
    FromHost,
}

impl Dir {
    fn flip(self) -> Dir {
        match self {
            Dir::ToHost => Dir::FromHost,
            Dir::FromHost => Dir::ToHost,
        }
    }
}

/// A global reference (`console.log`). Falls back to `globalThis["…"]` subscripts when any segment
/// is not an ASCII identifier name, or when the leading segment could be shadowed or misparsed as a
/// bare identifier:
/// - it contains `$` (parameters `{hint}$<digits>`, temporaries `$…`, runtime/external imports,
///   unit variants, error descriptors, enum show functions, constant cells/inits, host wrappers),
/// - it is a JS keyword, literal, or strict-mode restricted identifier (`arguments`, `eval`),
/// - it matches a top-level JS binding in the module (`top_level_names`).
fn global_ref(path: &str, top_level_names: &HashSet<String>) -> String {
    let parts: Vec<&str> = path.split('.').collect();
    let head = parts[0];
    if !head.contains('$')
        && !JS_RESERVED.contains(&head)
        && !top_level_names.contains(head)
        && parts.iter().all(|p| is_identifier_name(p))
    {
        return path.to_owned();
    }
    let mut s = String::from("globalThis");
    for p in parts {
        s.push_str(&format!("[{}]", js_string(p)));
    }
    s
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{global_ref, module_specifier};

    fn names(xs: &[&str]) -> HashSet<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn global_ref_keeps_safe_paths_bare() {
        let empty = HashSet::new();
        assert_eq!(global_ref("console.log", &empty), "console.log");
        assert_eq!(global_ref("Math.max", &empty), "Math.max");
        assert_eq!(global_ref("globalThis.foo", &empty), "globalThis.foo");
        assert_eq!(global_ref("obj.delete", &empty), "obj.delete");
        assert_eq!(global_ref("obj.fn$0", &empty), "obj.fn$0");
    }

    #[test]
    fn global_ref_falls_back_on_non_identifiers_and_dollars() {
        let empty = HashSet::new();
        assert_eq!(global_ref("a-b.c", &empty), r#"globalThis["a-b"]["c"]"#);
        assert_eq!(global_ref("", &empty), r#"globalThis[""]"#);
        assert_eq!(global_ref("x$0", &empty), r#"globalThis["x$0"]"#);
        assert_eq!(
            global_ref("x$0.call", &empty),
            r#"globalThis["x$0"]["call"]"#
        );
        assert_eq!(global_ref("$c", &empty), r#"globalThis["$c"]"#);
    }

    #[test]
    fn global_ref_falls_back_on_js_reserved_leading_segment() {
        let empty = HashSet::new();
        for kw in [
            "delete",
            "class",
            "return",
            "void",
            "typeof",
            "yield",
            "await",
            "let",
            "static",
            "this",
            "true",
            "null",
            "arguments",
            "eval",
        ] {
            assert_eq!(global_ref(kw, &empty), format!(r#"globalThis["{kw}"]"#));
            assert_eq!(
                global_ref(&format!("{kw}.foo"), &empty),
                format!(r#"globalThis["{kw}"]["foo"]"#)
            );
        }
    }

    #[test]
    fn global_ref_falls_back_on_top_level_shadowing() {
        let top = names(&["atob", "console", "HOST_VAL"]);
        assert_eq!(global_ref("atob", &top), r#"globalThis["atob"]"#);
        assert_eq!(
            global_ref("console.log", &top),
            r#"globalThis["console"]["log"]"#
        );
        assert_eq!(
            global_ref("HOST_VAL.get", &top),
            r#"globalThis["HOST_VAL"]["get"]"#
        );
        // A top-level name matching only a later segment does not shadow the leading segment.
        assert_eq!(global_ref("other.atob", &top), "other.atob");
    }

    #[test]
    fn module_specifier_turns_absolute_paths_into_file_urls() {
        assert_eq!(
            module_specifier("/tmp/a b/c#1.mjs"),
            "file:///tmp/a%20b/c%231.mjs"
        );
        assert_eq!(
            module_specifier(r"C:\Users\me\space dir\outside.mjs"),
            "file:///C:/Users/me/space%20dir/outside.mjs"
        );
        assert_eq!(
            module_specifier("D:/work/a%20b/ffi.mjs"),
            "file:///D:/work/a%2520b/ffi.mjs"
        );
        assert_eq!(
            module_specifier(r"\\?\C:\Users\me\space dir\outside.mjs"),
            "file:///C:/Users/me/space%20dir/outside.mjs"
        );
        assert_eq!(
            module_specifier(r"\\server\share\a b\ffi.mjs"),
            "file://server/share/a%20b/ffi.mjs"
        );
        assert_eq!(
            module_specifier(r"\\?\UNC\server\share\a b\ffi.mjs"),
            "file://server/share/a%20b/ffi.mjs"
        );
    }

    #[test]
    fn module_specifier_keeps_non_absolute_specifiers() {
        for spec in [
            "node:fs",
            "lodash",
            "@scope/pkg",
            "./emela_project/ffi.mjs",
            "../outside.mjs",
            "file:///C:/already.mjs",
            "c:relative",
        ] {
            assert_eq!(module_specifier(spec), spec);
        }
    }
}
