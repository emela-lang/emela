//! Built-in handlers: `Queue` and `Semaphore` (`[task.queue]`, `[task.semaphore]`), and those of
//! `Std.Generator`.
//!
//! A built-in handler has no body. An item of a with that names one makes a runtime object, and
//! binds a handler value whose operations are lambdas over that object:
//!
//! ```text
//! with q = Queue(capacity: 1) { … }
//! ⇒ let o = fiber#owner("q")
//!   let c = Rootstock.Runtime.queue(o, 1)
//!   let q = Queue {
//!     try_offer: fn(v) { Rootstock.Runtime.try_offer(c, v) },
//!     try_take: fn() { Rootstock.Runtime.try_take(c) },
//!     …
//!   }
//! ```
//!
//! The object of a Queue or a Semaphore is a value of the runtime written in Emela
//! (`Rootstock.Runtime`), and its operations are direct calls of the functions there
//! ([`Lowerer::runtime_call`]). The objects of `Std.Generator` are made and used by concurrency
//! operations of the Core IR (`fiber#generator`), and typed as opaque external types
//! (`EnumDef::external`), so that the values that pass through them keep their types.
//!
//! Their releases do nothing: a task that can use the capability is in a group whose with is
//! inside the with of the item, so none is left when it ends.
//!
//! The effect gets a hidden operation `$cell` that returns the runtime object. A call of an
//! operation that waits (`offer`, `take`, opening `Permits`) takes the object with it and
//! waits in place in the calling task ([`Lowerer::builtin_op_call`]), so a task interrupted while
//! it waits loses nothing it was given. The handler value still implements those operations, for
//! completeness. `offer` and `take` report a closed queue as a value,
//! which the lambda turns into the failure `QueueClosed`, so the runtimes never build an error
//! value. The handler members `Permits` and `TryPermits` of Semaphore open a `Permit` handler
//! value paired with the function that gives the permits back (`lower/member.rs`); a task
//! interrupted while it waits in `Runtime.acquire` has taken no permit, and the member's init does
//! not complete, so no release runs (`[dyn.with]`).

use emela_resolve::hir::{DefId, DefModule, Item};

use super::Lowerer;
use crate::ir::{
    Arm, Callee, CtorRef, EffectId, EnumDef, Expr, FiberOp, FnType, Lit, Local, OpDef, Pat, Type,
    TypeId,
};

/// The name of the operation that returns the runtime object (`Lowerer::cell_op`). It cannot
/// be the name of an operation written in source.
const CELL_OP: &str = "$cell";

/// The built-in handlers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Builtin {
    Queue,
    Semaphore,
    Generator,
    /// The effect `Yield`. It has no built-in handler of its own: the capability is made with a
    /// Generator (`lower/generator.rs`).
    Yield,
}

impl Lowerer<'_> {
    /// How `dbg` shows a capability of `effect` (`EffectDef::display`): the built-in effects of
    /// the built-in handlers of the bundled std.
    pub(super) fn capability_display(&self, effect: DefId) -> Option<&'static str> {
        if !self.is_intrinsic_effect(effect) {
            return None;
        }
        let data = &self.hir.defs[effect];
        let DefModule::Source(m) = data.module else {
            return None;
        };
        match (
            self.modules[m].name.to_string().as_str(),
            data.name.as_str(),
        ) {
            ("Std.Queue", "Queue") => Some("<queue>"),
            ("Std.Semaphore", "Semaphore") => Some("<semaphore>"),
            ("Std.Generator", "Generator") => Some("<generator>"),
            ("Std.Generator", "Yield") => Some("<yield>"),
            _ => None,
        }
    }

    /// Whether `handler` is a built-in handler (`@intrinsic`, `[kw.annotation]`).
    pub(super) fn is_builtin_handler(&self, handler: DefId) -> bool {
        matches!(self.hir.item(handler), Some(Item::Handler(h)) if h.is_intrinsic)
    }

    /// The built-in handler whose capabilities are of the effect `effect`.
    fn builtin_of(&self, effect: EffectId) -> Option<Builtin> {
        match self.module.effects[effect].display? {
            "<queue>" => Some(Builtin::Queue),
            "<semaphore>" => Some(Builtin::Semaphore),
            "<generator>" => Some(Builtin::Generator),
            "<yield>" => Some(Builtin::Yield),
            _ => None,
        }
    }

    /// The operation `$cell` that the IR adds after the operations and handler members of the
    /// effect of a built-in handler: it returns the runtime object, so that a call of an
    /// operation that waits can wait in place (`Self::builtin_op_call`). `None` for other effects.
    pub(super) fn cell_op(
        &mut self,
        display: Option<&'static str>,
        args: &[TypeId],
    ) -> Option<OpDef> {
        let name = match display? {
            shown @ ("<queue>" | "<semaphore>") => {
                let name = if shown == "<queue>" {
                    "Queue"
                } else {
                    "Semaphore"
                };
                let object = self.runtime_defs(name);
                let object = object.filter_map(|def| self.enums.get(def)).next();
                let object =
                    *object.unwrap_or_else(|| panic!("no type {name} in Rootstock.Runtime"));
                let ty = self.module.enum_type(object, args.to_vec());
                return Some(OpDef::new(CELL_OP, Vec::new(), ty));
            }
            // Y, I and A: the E of the effect is not in the types of the runtime object.
            "<generator>" => {
                let ty = self.runtime_cell("Std.Generator.Generator", args[..3].to_vec());
                return Some(OpDef::new(CELL_OP, Vec::new(), ty));
            }
            "<yield>" => "Std.Generator.Yield",
            _ => return None,
        };
        let ty = self.runtime_cell(name, args.to_vec());
        Some(OpDef::new(CELL_OP, Vec::new(), ty))
    }

    /// The handler value of the built-in handler `handler`, which provides `effect`, made with the
    /// arguments of its init (`args`). The value binds the runtime object it makes, which the notes
    /// of an exhaustion call `shown` (`FiberOp::Label`). `None` for a built-in handler this
    /// lowering does not know.
    pub(super) fn builtin_handler(
        &mut self,
        handler: DefId,
        effect: EffectId,
        args: Vec<Expr>,
        shown: &str,
    ) -> Option<Expr> {
        let name = self.hir.defs[handler].name.to_string();
        let which = self.builtin_of(effect)?;
        let cell_ty = self.cell_ty(effect)?;
        let cell = self.module.local(&name.to_lowercase(), cell_ty);
        let handler = self.cell_handler(name, effect, cell)?;
        let (std, shown) = match self.std_function() {
            Some(function) => (true, function),
            None => (false, shown.to_owned()),
        };
        let make = match which {
            Builtin::Queue | Builtin::Semaphore => {
                let init = if which == Builtin::Queue {
                    "queue"
                } else {
                    "semaphore"
                };
                let owner = Expr::Fiber {
                    op: FiberOp::Owner { std },
                    args: vec![Expr::Lit(Lit::String(shown))],
                };
                let args = std::iter::once(owner).chain(args).collect();
                return Some(Expr::Let {
                    var: cell,
                    value: Box::new(self.runtime_call(init, cell_ty, args)),
                    body: Box::new(handler),
                });
            }
            Builtin::Generator => FiberOp::Generator,
            Builtin::Yield => return None,
        };
        let handler = self.labelled(cell, std, shown, handler);
        Some(Expr::Let {
            var: cell,
            value: Box::new(Expr::Fiber { op: make, args }),
            body: Box::new(handler),
        })
    }

    /// The definitions `name` of `Rootstock.Runtime`: a type and its constructor share one.
    fn runtime_defs(&self, name: &str) -> impl Iterator<Item = DefId> {
        self.hir.defs.iter().filter_map(move |(def, data)| {
            let here = data.name == name
                && matches!(&data.module, DefModule::Source(m)
                    if self.modules[*m].name.to_string() == "Rootstock.Runtime");
            here.then_some(def)
        })
    }

    /// A call of the function `name` of `Rootstock.Runtime`, whose type parameters are those of
    /// the runtime object of type `cell_ty`.
    fn runtime_call(&mut self, name: &str, cell_ty: TypeId, args: Vec<Expr>) -> Expr {
        let def = self.runtime_defs(name).next();
        let def = def.unwrap_or_else(|| panic!("no fn {name} in Rootstock.Runtime"));
        let f = self.fn_id(def, 0);
        let ty_args = match self.module.ty(cell_ty) {
            Type::Enum(_, args) => args.clone(),
            _ => Vec::new(),
        };
        super::generic_call(super::direct_marked(&self.module, f, args, false), &ty_args)
    }

    /// `rest` after `FiberOp::Label` of `object`.
    pub(super) fn labelled(&mut self, object: Local, std: bool, name: String, rest: Expr) -> Expr {
        Expr::Let {
            var: self.module.local("_", TypeId::UNIT),
            value: Box::new(Expr::Fiber {
                op: FiberOp::Label { std },
                args: vec![Expr::Var(object), Expr::Lit(Lit::String(name))],
            }),
            body: Box::new(rest),
        }
    }

    /// The function being lowered as a program calls it (`Task.race`), if it is a public function
    /// of std: the notes of an exhaustion show it for a wait of what it makes.
    pub(super) fn std_function(&self) -> Option<String> {
        let def = &self.hir.defs[self.current_def?];
        let DefModule::Source(module) = def.module else {
            return None;
        };
        if !self.hir.modules.get(module)?.is_core || !def.is_pub {
            return None;
        }
        let module = self.modules[module].name.to_string();
        let module = module.rsplit('.').next()?;
        Some(format!("{module}.{}", def.name))
    }

    /// The type of the runtime object of the capabilities of `effect`.
    pub(super) fn cell_ty(&self, effect: EffectId) -> Option<TypeId> {
        let ops = &self.module.effects[effect].ops;
        Some(ops.iter().find(|o| o.name == CELL_OP)?.ret)
    }

    /// The runtime object of the capability `handler` of `effect`.
    pub(super) fn take_cell(&self, handler: Expr, effect: EffectId) -> Option<Expr> {
        let op = self.module.effects[effect]
            .ops
            .iter()
            .position(|o| o.name == CELL_OP)?;
        Some(Expr::Call {
            callee: Callee::Op {
                handler: Box::new(handler),
                effect,
                op,
                ty_args: Vec::new(),
            },
            args: Vec::new(),
            fails: false,
            suspends: false,
        })
    }

    /// The handler value `name` of `effect` whose runtime object is `cell`.
    pub(super) fn cell_handler(
        &mut self,
        name: String,
        effect: EffectId,
        cell: Local,
    ) -> Option<Expr> {
        let which = self.builtin_of(effect)?;
        let ops = self.module.effects[effect].ops.clone();
        let mut lambdas = Vec::with_capacity(ops.len());
        for op in &ops {
            let params: Vec<Local> = op
                .params
                .iter()
                .map(|&t| self.module.local("x", t))
                .collect();
            let value = self.builtin_op_value(which, op, cell, &params)?;
            lambdas.push(self.op_lambda(op.fails, params, op.ret, value));
        }
        Some(Expr::Handler {
            name,
            effect,
            ops: lambdas,
        })
    }

    /// A call of the operation `op` of `effect` on the capability `handler`, when it is a suspend
    /// fn or a suspend handler member of a built-in handler: it takes the runtime object with
    /// `$cell` and waits in place, rather than through the handler's implementation.
    /// The task that waits is the caller, so an interruption reaches it only while it waits, and
    /// what it waited for (a value, permits) is not lost after (`[task.interrupt]`). `None` for
    /// every other operation, which is called as usual.
    pub(super) fn builtin_op_call(
        &mut self,
        handler: &Expr,
        effect: EffectId,
        op: usize,
        args: &[Expr],
    ) -> Option<Expr> {
        let which = self.builtin_of(effect)?;
        let def = self.module.effects[effect].ops[op].clone();
        if !def.suspend {
            return None;
        }
        let cell_ty = self.cell_ty(effect)?;
        let h_ty = self.module.handler(effect);
        let h = self.module.local("h", h_ty);
        let cell = self.module.local("cell", cell_ty);
        let params: Vec<Local> = def
            .params
            .iter()
            .map(|&t| self.module.local("x", t))
            .collect();
        let value = self.builtin_op_value(which, &def, cell, &params)?;
        let take_cell = self.take_cell(Expr::Var(h), effect)?;
        let lets = std::iter::once((h, handler.clone()))
            .chain(params.iter().copied().zip(args.iter().cloned()))
            .chain([(cell, take_cell)])
            .collect::<Vec<_>>();
        Some(
            lets.into_iter()
                .rev()
                .fold(value, |body, (var, value)| Expr::Let {
                    var,
                    value: Box::new(value),
                    body: Box::new(body),
                }),
        )
    }

    /// `e` with its call of an operation that waits of a built-in handler made to wait in place
    /// ([`Self::builtin_op_call`]). The call is `e` itself or the body of the `let`s that bind its
    /// arguments in the order they are written.
    pub(super) fn builtin_direct(&mut self, e: Expr) -> Expr {
        match e {
            Expr::Call {
                callee:
                    Callee::Op {
                        ref handler,
                        effect,
                        op,
                        ..
                    },
                ref args,
                ..
            } => match self.builtin_op_call(handler, effect, op, args) {
                Some(direct) => direct,
                None => e,
            },
            Expr::Let { var, value, body } => Expr::Let {
                var,
                value,
                body: Box::new(self.builtin_direct(*body)),
            },
            e => e,
        }
    }

    /// The value of the operation `op` of a built-in handler whose runtime object is `cell`, with
    /// its parameters bound to `params`.
    fn builtin_op_value(
        &mut self,
        which: Builtin,
        op: &OpDef,
        cell: Local,
        params: &[Local],
    ) -> Option<Expr> {
        let c = || Expr::Var(cell);
        let p = |i: usize| Expr::Var(params[i]);
        let fiber = |op: FiberOp, args: Vec<Expr>| Expr::Fiber { op, args };
        let cell_ty = self.module.locals[cell].ty;
        Some(match (which, op.name.as_str()) {
            (_, CELL_OP) => c(),
            (Builtin::Queue, "offer") => {
                let closed = self.std_error("Std.Queue", "QueueClosed")?;
                Expr::If {
                    cond: Box::new(self.runtime_call("offer", cell_ty, vec![c(), p(0)])),
                    then: Box::new(Expr::Lit(Lit::Unit)),
                    else_: Box::new(fail(closed)),
                }
            }
            (Builtin::Queue, "take") => {
                let closed = self.std_error("Std.Queue", "QueueClosed")?;
                let some = self.module.some_ctor();
                let x = self.module.local("x", op.ret);
                Expr::Match {
                    scrutinee: Box::new(self.runtime_call("take", cell_ty, vec![c()])),
                    arms: vec![
                        Arm {
                            pat: Pat::Ctor {
                                ctor: some,
                                fields: vec![Pat::Bind(x)],
                            },
                            guard: None,
                            body: Expr::Var(x),
                        },
                        Arm {
                            pat: Pat::Wild,
                            guard: None,
                            body: fail(closed),
                        },
                    ],
                }
            }
            // `try_offer`, `try_take`, `size`, `close` and `is_closed`: the functions have the
            // names of the operations.
            (Builtin::Queue, name) => {
                let args = std::iter::once(cell).chain(params.iter().copied());
                self.runtime_call(name, cell_ty, args.map(Expr::Var).collect())
            }
            (Builtin::Semaphore, "available") => self.runtime_call("available", cell_ty, vec![c()]),
            (Builtin::Semaphore, "Permits") => {
                let opened = self.permits(op.ret, cell, params[0], op.suspend)?;
                Expr::Let {
                    var: self.module.local("_", TypeId::UNIT),
                    value: Box::new(self.runtime_call("acquire", cell_ty, vec![c(), p(0)])),
                    body: Box::new(opened),
                }
            }
            (Builtin::Semaphore, "TryPermits") => {
                let none = self.std_error("Std.Semaphore", "NoPermits")?;
                let opened = self.permits(op.ret, cell, params[0], op.suspend)?;
                Expr::If {
                    cond: Box::new(self.runtime_call("try_acquire", cell_ty, vec![c(), p(0)])),
                    then: Box::new(opened),
                    else_: Box::new(fail(none)),
                }
            }
            (Builtin::Generator, "next") => self.next_value(op, cell, params[0])?,
            (Builtin::Yield, "yield") => fiber(FiberOp::Yield, vec![c(), p(0)]),
            _ => return None,
        })
    }

    /// The lambda implementing an operation whose value is `value`. It suspends exactly when the
    /// value does.
    fn op_lambda(&mut self, fails: bool, params: Vec<Local>, ret: TypeId, value: Expr) -> Expr {
        let suspends = super::suspend::has_suspending_call(&value);
        let ty = self.module.func(FnType {
            params: params.iter().map(|&l| self.module.locals[l].ty).collect(),
            ret,
            fails,
            suspends,
            ev: false,
            uses: false,
            sets: None,
        });
        Expr::Lambda {
            params,
            ty,
            body: Box::new(value),
            suspends,
        }
    }

    /// The pair that opening `Permits` or `TryPermits` returns, once `n` permits of `cell` are
    /// taken: a `Permit` handler value whose `count` is `n`, and the function that gives them
    /// back. `pair` is the type of the pair (`OpDef::ret` of the member).
    fn permits(&mut self, pair: TypeId, cell: Local, n: Local, suspend: bool) -> Option<Expr> {
        let Type::Tuple(parts) = self.module.ty(pair).clone() else {
            return None;
        };
        let [permit_ty, release_ty] = parts[..] else {
            return None;
        };
        let Type::Handler(permit) = self.module.ty(permit_ty).clone() else {
            return None;
        };
        let count_ty = self.module.fn_type(Vec::new(), TypeId::INT);
        let count = Expr::Lambda {
            params: Vec::new(),
            ty: count_ty,
            body: Box::new(Expr::Var(n)),
            suspends: false,
        };
        let value = Expr::Handler {
            name: "Permit".to_owned(),
            effect: permit,
            ops: vec![count],
        };
        let cell_ty = self.module.locals[cell].ty;
        let release = vec![Expr::Var(cell), Expr::Var(n)];
        let release = self.runtime_call("release", cell_ty, release);
        let release = Expr::Lambda {
            params: Vec::new(),
            ty: release_ty,
            body: Box::new(release),
            // Marked as its type (`release_fn_ty`): giving permits back does not suspend, but
            // the release of a suspend handler member is called as one that may.
            suspends: suspend,
        };
        Some(Expr::Tuple(vec![value, release]))
    }

    /// The opaque type of the runtime object of a built-in handler. Added once per module.
    fn runtime_cell(&mut self, name: &str, args: Vec<TypeId>) -> TypeId {
        let found = self
            .module
            .enums
            .iter()
            .find(|(_, e)| e.external && e.name == name)
            .map(|(id, _)| id);
        let id = match found {
            Some(id) => id,
            None => self.module.add_enum(EnumDef {
                name: name.to_owned(),
                params: args.len(),
                variants: Vec::new(),
                error: false,
                external: true,
            }),
        };
        self.module.enum_type(id, args)
    }

    /// The constructor `name` (of an error or of an enum) of the bundled module `module`.
    pub(super) fn std_error(&self, module: &str, name: &str) -> Option<CtorRef> {
        self.hir.defs.iter().find_map(|(def, data)| {
            let here = matches!(&data.module, DefModule::Source(m)
                if self.modules[*m].name.to_string() == module);
            if here && data.name == name {
                self.ctors.get(def).copied()
            } else {
                None
            }
        })
    }
}

/// `fail E` for an error without fields.
fn fail(ctor: CtorRef) -> Expr {
    Expr::Fail(Box::new(Expr::Ctor {
        ctor,
        ty_args: Vec::new(),
        args: Vec::new(),
    }))
}
