//! Lowering concurrency (spec chapter 11).
//!
//! `@intrinsic` functions of `Std.Task`, `Std.Exit`, `Std.Cause` and `Rootstock.Kernel` are lowered
//! to `Expr::Fiber` in the Core IR ([`FiberFn`]). An item of a with that names the built-in handler `Tasks` or
//! `Task.Background` makes a run-time scope, and its capability is a handler value that lowering
//! builds there ([`TaskItem`]). Its operation start becomes an ordinary operation call that wraps
//! the task function at the call site ([`StartCall`]). The built-in handlers Queue and Semaphore
//! are lowered in `lower/builtin_handler.rs`.
//!
//! The rest of the with (the items after the group and the body) runs inside the run-time scope:
//!
//! ```text
//! with a = A, tasks = Tasks, b = B { body }
//! ⇒ with a = A {
//!     fiber#scope(fn(s) {
//!       with tasks = Tasks { start: fn(g) { fiber#fork(s, fn() { g(ev) }) } }, b = B { body }
//!     })
//!   }
//! ```
//!
//! So the release of the group (waiting for its tasks) runs after those of the items after it and
//! before those of the items before it (`[effect.with]`). A task uses the handlers in effect
//! outside the with, and those of the items before the group (`[task.group]`): `ev` is that table,
//! captured by the handler value, and start's implementation calls the task with it. The group
//! itself is the capability value that started the task (added when the call site wraps the task
//! function), so a task can start siblings.
//!
//! Why a handler value, rather than passing the run-time scope to `FiberOp::Fork` directly: the
//! task's table must be tied to the capability value, since it is the table at the with, not where
//! `tasks.start` is. The lambdas of a handler value just capture it.
//!
//! A background (`[task.background]`) is the same run-time scope in its background mode
//! (`FiberOp::Scope::background`): its release waits without interrupting, and a failure of a task
//! does not stop the others. The failure goes to `on_failure`, which is called in the task: the
//! task function runs inside `Exit.attempt`, and a `Failure` is passed to `on_failure`. An
//! interruption is not caught by attempt, so `on_failure` is not called for it.
//!
//! The Tasks key is always `Std.Task.Tasks[_, _]`: its type arguments are sets, which keys
//! leave out. In nested groups, `use Tasks` finds the innermost handler, and a capability value
//! taken out in an outer group starts into that outer group. Since a task's table holds the
//! capability value that started it, the tasks of an inner group start their siblings into it.
//!
//! Such a with also has a begin and an end of its own around all of its items (`FiberOp::WithBegin`,
//! left out above), as every with that a built-in handler is an item of has: a with is what is exhausted,
//! not a group.
//!
//! Waiting for a task is the operation join of its group, called only through the function `join` of `Std.Task`. The task itself is all the runtime
//! needs, so the call is `FiberOp::Join` and the handler value has no slot for join
//! ([`Lowerer::is_join_op`]).

use emela_resolve::hir::{DefId, DefModule, ExprId, Span};
use emela_types::{FnTy, Tag, Ty};

use super::{Call, Lowerer, Target};
use crate::intrinsics::Builtin;
use crate::ir::{
    Arm, Callee, CtorRef, EXIT_FAILURE, EXIT_SUCCESS, EffectId, EnumId, Expr, FiberOp, FnId,
    FnType, KernelOp, Lit, Local, Pat, Scheduler, SetSummary, Type, TypeId, WithBind,
};

/// The module of the scheduler written in Emela.
const SCHEDULER: &str = "Rootstock.Scheduler";

/// `@intrinsic` functions that lowering maps to `Expr::Fiber`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FiberFn {
    Join,
    /// With `true`, `Rootstock.Kernel.attempt` (`FiberOp::Attempt::keep`).
    Attempt(bool),
    CauseKind,
    CauseToString,
    CauseRaise,
    /// `Rootstock.Kernel`: an operation of the scheduler.
    Kernel(FiberOp),
    /// `Rootstock.Kernel`: a cell.
    Cell(Builtin),
    /// `Rootstock.Kernel.raise`: a defect or an interruption, which is no failure.
    Raise,
    /// Operations of `KernelOp` whose result has a type of `Std.Exit` or `Std.Cause`.
    Capture,
    Interruption,
    Recast,
}

/// The operations of [`KernelOp`] that need nothing from the types.
fn kernel_op(name: &str) -> Option<KernelOp> {
    Some(match name {
        "code" => KernelOp::Code,
        "run_code" => KernelOp::RunCode,
        "stop" => KernelOp::Stop,
        "launch" => KernelOp::Launch,
        "enter" => KernelOp::Enter,
        "is_interruption" => KernelOp::IsInterruption,
        "add_note" => KernelOp::AddNote,
        "marks" => KernelOp::Marks,
        "when_done" => KernelOp::WhenDone,
        "cancel" => KernelOp::Cancel,
        "later" => KernelOp::Later,
        _ => return None,
    })
}

/// The function of `Rootstock.Scheduler` that an intrinsic is where the target runs the scheduler
/// written in Emela ([`Lowerer::scheduled`]). It has the same type parameters.
fn scheduled_name(module: &str, name: &str) -> Option<&'static str> {
    Some(match (module, name) {
        ("Std.Task", "join") => "join",
        ("Std.Exit", "attempt") => "attempt",
        ("Std.Clock", "sleep_until") => "sleep_until",
        ("Rootstock.Kernel", "attempt") => "attempt_kept",
        ("Rootstock.Kernel", "waiter") => "waiter",
        ("Rootstock.Kernel", "checkpoint") => "checkpoint",
        ("Rootstock.Kernel", "wait") => "wait_for",
        ("Rootstock.Kernel", "wake") => "serve",
        ("Rootstock.Kernel", "begin") => "begin",
        ("Rootstock.Kernel", "resume") => "resume",
        ("Rootstock.Kernel", "close") => "close",
        _ => return None,
    })
}

/// Whether `e` contains a direct call of `f`.
fn calls(e: &Expr, f: FnId) -> bool {
    let mut found = matches!(e, Expr::Call { callee: Callee::Direct { f: g, .. }, .. } if *g == f);
    e.for_each_child(&mut |c| found = found || calls(c, f));
    found
}

impl FiberFn {
    /// Looks up from a bundled declaration (module name, function name).
    pub(super) fn lookup(module: &str, name: &str) -> Option<FiberFn> {
        Some(match (module, name) {
            ("Std.Task", "join") => FiberFn::Join,
            ("Std.Exit", "attempt") => FiberFn::Attempt(false),
            ("Rootstock.Kernel", "attempt") => FiberFn::Attempt(true),
            ("Std.Cause", "kind") => FiberFn::CauseKind,
            ("Std.Cause", "to_string") => FiberFn::CauseToString,
            ("Std.Cause", "raise") => FiberFn::CauseRaise,
            ("Rootstock.Kernel", "waiter") => FiberFn::Kernel(FiberOp::Waiter),
            ("Rootstock.Kernel", "checkpoint") => FiberFn::Kernel(FiberOp::Checkpoint),
            ("Rootstock.Kernel", "wait") => FiberFn::Kernel(FiberOp::Wait),
            ("Rootstock.Kernel", "wake") => FiberFn::Kernel(FiberOp::Wake),
            ("Rootstock.Kernel", "begin") => FiberFn::Kernel(FiberOp::Begin),
            ("Rootstock.Kernel", "resume") => FiberFn::Kernel(FiberOp::Resume),
            ("Rootstock.Kernel", "close") => FiberFn::Kernel(FiberOp::Close),
            ("Rootstock.Kernel", "raise") => FiberFn::Raise,
            ("Rootstock.Kernel", "capture") => FiberFn::Capture,
            ("Rootstock.Kernel", "interruption") => FiberFn::Interruption,
            ("Rootstock.Kernel", "recast") => FiberFn::Recast,
            ("Rootstock.Kernel", name) if let Some(op) = kernel_op(name) => {
                FiberFn::Kernel(FiberOp::Kernel(op))
            }
            ("Rootstock.Kernel", "cell") => FiberFn::Cell(Builtin::CellNew),
            ("Rootstock.Kernel", "read") => FiberFn::Cell(Builtin::CellGet),
            ("Rootstock.Kernel", "write") => FiberFn::Cell(Builtin::CellSet),
            _ => return None,
        })
    }
}

/// An item of a with that names `Tasks` or `Task.Background`, found while lowering the with.
/// Its bind is a placeholder until [`Lowerer::wrap_task_items`] puts the rest of the with inside
/// the run-time scope.
pub(super) struct TaskItem {
    /// The index of its placeholder in the binds of the with.
    pub(super) at: usize,
    /// The local its handler value is bound to.
    pub(super) local: Local,
    /// The IR effect it provides (Tasks or Spawn).
    pub(super) effect: EffectId,
    /// A background, and its `on_failure` with how to call it.
    pub(super) background: Option<OnFailure>,
    /// The table the tasks get: the one outside the with, with the items before this one.
    pub(super) ev: Expr,
    /// Whether the tasks (and the rest of the with) may fail.
    pub(super) fails: bool,
}

/// The `on_failure` of a background, bound to a local before the scope.
pub(super) struct OnFailure {
    pub(super) value: Expr,
    /// Its type, and whether it takes the table of the tasks.
    pub(super) ty: TypeId,
    pub(super) takes_ev: bool,
    pub(super) suspends: bool,
}

/// What is needed to lower `tasks.start(f)`.
///
/// ```text
/// let c = tasks
/// let x = f
/// c.start(fn(ev) { x(ev + { Tasks: c }) })
/// ```
///
/// The wrapped function is called by start's implementation in the handler value of the item
/// ([`TaskItem`]) with the table at the with. The task's Tasks is the capability value `c`
/// that started it, so the task can start siblings (`[task.group]`). If `f`'s R needs no table,
/// none is passed.
pub(super) struct StartCall {
    /// The capability value expression.
    pub(super) handler: Expr,
    effect: EffectId,
    op: usize,
    /// The type argument of start (`A`, the task's value type).
    ty_args: Vec<TypeId>,
    /// The mark of calls to the task function `f`.
    f_call: Call,
    /// Whether `f` takes an evidence table.
    f_takes_ev: bool,
    /// The type of the wrapped task function (`fn(ev) -> A`).
    g_ty: TypeId,
    cap: Local,
    f: Local,
    ev: Local,
}

impl StartCall {
    pub(super) fn apply(self, args: Vec<Expr>) -> Expr {
        let [f]: [Expr; 1] = args.try_into().expect("start takes one argument");
        let child_args = if self.f_takes_ev {
            vec![Expr::Provide {
                base: Some(Box::new(Expr::Var(self.ev))),
                bindings: vec![(self.effect, Expr::Var(self.cap))],
            }]
        } else {
            Vec::new()
        };
        let g = Expr::Lambda {
            params: vec![self.ev],
            ty: self.g_ty,
            body: Box::new(Expr::Call {
                callee: Callee::Indirect(Box::new(Expr::Var(self.f))),
                args: child_args,
                fails: self.f_call.fails,
                suspends: self.f_call.suspends,
            }),
            suspends: self.f_call.suspends,
        };
        let start = Expr::Call {
            callee: Callee::Op {
                handler: Box::new(Expr::Var(self.cap)),
                effect: self.effect,
                op: self.op,
                ty_args: self.ty_args,
            },
            args: vec![g],
            fails: false,
            suspends: false,
        };
        let lets = [(self.cap, self.handler), (self.f, f)];
        lets.into_iter()
            .rev()
            .fold(start, |body, (var, value)| Expr::Let {
                var,
                value: Box::new(value),
                body: Box::new(body),
            })
    }
}

/// What is needed to lower `Exit.attempt(f)` and the operations of `Rootstock.Kernel` whose last
/// arguments are functions that the runtime calls. If the R of such a function needs a table, it is
/// wrapped in a parameterless function that calls it with the current table (the runtime calls it
/// with no arguments).
pub(super) struct AttemptCall {
    op: FiberOp,
    /// The last arguments.
    fns: Vec<FnArg>,
}

/// A function that the runtime calls.
struct FnArg {
    call: Call,
    /// The current evidence table to pass to it; `None` if it needs none.
    ev: Option<Expr>,
    /// Its parameters (only `when_done` calls a function with one), and its type wrapped in a function
    /// without the evidence table.
    params: Vec<Local>,
    wrapped_ty: TypeId,
    f: Local,
}

impl AttemptCall {
    /// `args` before the functions, and functions that need no table, are variables, literals,
    /// lambdas or fields of variables, or a call of no effect (the calls in `Rootstock.Runtime`), so
    /// it does not matter that the functions are evaluated first.
    pub(super) fn apply(self, mut args: Vec<Expr>) -> Expr {
        let mut lets = Vec::new();
        let first = args.len() - self.fns.len();
        for (arg, f) in args[first..].iter_mut().zip(self.fns) {
            let Some(ev) = f.ev else { continue };
            let args = f.params.iter().copied().map(Expr::Var);
            let wrapped = Expr::Lambda {
                params: f.params.clone(),
                ty: f.wrapped_ty,
                body: Box::new(Expr::Call {
                    callee: Callee::Indirect(Box::new(Expr::Var(f.f))),
                    args: args.chain([ev]).collect(),
                    fails: f.call.fails,
                    suspends: f.call.suspends,
                }),
                suspends: f.call.suspends,
            };
            lets.push((f.f, std::mem::replace(arg, wrapped)));
        }
        let op = Expr::Fiber { op: self.op, args };
        lets.into_iter()
            .rev()
            .fold(op, |body, (var, value)| Expr::Let {
                var,
                value: Box::new(value),
                body: Box::new(body),
            })
    }
}

impl Lowerer<'_> {
    /// If the `@intrinsic` fn `def` is a chapter 11 function, its callee. `callee` is the
    /// referencing expression.
    pub(super) fn fiber_target(
        &mut self,
        def: DefId,
        callee: ExprId,
        call: Call,
        span: Span,
    ) -> Option<Result<Target, Expr>> {
        let data = &self.hir.defs[def];
        let module = match &data.module {
            DefModule::Source(m) => self.modules[*m].name.to_string(),
            _ => return None,
        };
        let which = FiberFn::lookup(&module, &data.name)?;
        let Ty::Fn(fn_ty) = self.expr_ty(callee).clone() else {
            return Some(Err(
                self.unsupported(&format!("{module}.{}", data.name), span)
            ));
        };
        let simple = |op| Some(Ok(Target::Fiber(op)));
        match which {
            FiberFn::Join => simple(FiberOp::Join),
            FiberFn::CauseToString => simple(FiberOp::CauseToString),
            FiberFn::CauseRaise => simple(FiberOp::CauseRaise { fails: call.fails }),
            FiberFn::CauseKind => match self.ret_enum(&fn_ty) {
                Some(kind) => simple(FiberOp::CauseKind { kind }),
                None => Some(Err(self.unsupported("Cause.kind", span))),
            },
            FiberFn::Cell(op) => {
                let ty_args = match self.types.type_args.get(callee) {
                    Some(tys) => tys.iter().map(|t| self.ty(t)).collect(),
                    None => Vec::new(),
                };
                Some(Ok(Target::Builtin { op, ty_args }))
            }
            FiberFn::Raise => simple(FiberOp::CauseRaise { fails: false }),
            FiberFn::Interruption => {
                let cause = self.ret_enum(&fn_ty)?;
                simple(FiberOp::Kernel(KernelOp::Interruption { cause }))
            }
            FiberFn::Recast => {
                let ty = self.ty(&fn_ty.ret);
                simple(FiberOp::Kernel(KernelOp::Recast { ty }))
            }
            FiberFn::Kernel(op) if fn_ty.params.iter().all(|t| !matches!(t, Ty::Fn(_))) => {
                simple(op)
            }
            FiberFn::Attempt(_) | FiberFn::Kernel(_) | FiberFn::Capture => {
                let mut fns = Vec::new();
                for ty in &fn_ty.params {
                    let Ty::Fn(f) = ty else { continue };
                    let call = Call {
                        fails: !f.fails.is_empty(),
                        suspends: self.ty_suspends(ty),
                    };
                    let ev = self.ty_takes_ev(ty).then(|| self.ev_arg());
                    let tys: Vec<TypeId> = f.params.iter().map(|t| self.ty(t)).collect();
                    let params = tys.iter().map(|&t| self.module.local("x", t)).collect();
                    let wrapped_ty = self.wrapped_ty(ty, tys, call);
                    let ir_ty = self.ty(ty);
                    let f = self.module.local("f", ir_ty);
                    fns.push(FnArg {
                        call,
                        ev,
                        params,
                        wrapped_ty,
                        f,
                    });
                }
                let op = match (which, fns.first(), self.ret_enum(&fn_ty)) {
                    (FiberFn::Kernel(op), ..) => op,
                    (FiberFn::Attempt(keep), Some(f), Some(exit)) => FiberOp::Attempt {
                        exit,
                        suspends: f.call.suspends,
                        keep,
                    },
                    (FiberFn::Capture, Some(f), Some(exit)) => FiberOp::Kernel(KernelOp::Capture {
                        exit,
                        suspends: f.call.suspends,
                    }),
                    _ => return Some(Err(self.unsupported("Exit.attempt", span))),
                };
                Some(Ok(Target::Attempt(Box::new(AttemptCall { op, fns }))))
            }
        }
    }

    /// The definition that a call of `def` calls: the function of `Rootstock.Scheduler` for an
    /// intrinsic that is written in Emela for this target ([`scheduled_name`]).
    pub(super) fn scheduled_def(&self, def: DefId) -> DefId {
        if !self.scheduled {
            return def;
        }
        let data = &self.hir.defs[def];
        let DefModule::Source(module) = &data.module else {
            return def;
        };
        let module = self.modules[*module].name.to_string();
        scheduled_name(&module, &data.name)
            .and_then(|name| self.bundled_defs(SCHEDULER, name).next())
            .unwrap_or(def)
    }

    /// Whether `e` contains a call of `Std.Clock.sleep_until`, which waits though its R is empty.
    pub(super) fn sleeps(&self, e: &Expr) -> bool {
        let def = self.scheduler_def("sleep_until");
        let Some(&sleep) = self.fns.get(&(def, 0)) else {
            return false;
        };
        calls(e, sleep)
    }

    /// Where the target runs the scheduler written in Emela, the types that the other modules only
    /// name are those of the scheduler. Called before the constructors are defined.
    pub(super) fn scheduled_types(&mut self) {
        if !self.scheduled {
            return;
        }
        let aliases = [
            ("Rootstock.Kernel", "Owner", "Owner"),
            ("Rootstock.Kernel", "Waiter", "Waiter"),
            ("Std.Task", "Task", "Child"),
        ];
        for (module, name, scheduled) in aliases {
            let named = self.bundled_type(module, name);
            let own = self.bundled_type(SCHEDULER, scheduled);
            let (Some((def, old)), Some((_, id))) = (named, own) else {
                continue;
            };
            // A program sees a value without constructors, under the name it knows.
            if module == "Std.Task" {
                self.module.enums[id].name = self.module.enums[old].name.clone();
                self.module.enums[id].external = true;
            }
            self.enums.insert(def, id);
        }
    }

    /// The type of the run-time scope of a group or a background.
    fn scope_ty(&mut self) -> TypeId {
        if self.scheduled {
            self.scheduler_ty("Scope")
        } else {
            TypeId::FIBER_SCOPE
        }
    }

    /// The type `name` of `Rootstock.Scheduler`, which has no type parameters.
    pub(super) fn scheduler_ty(&mut self, name: &str) -> TypeId {
        let (_, id) = self
            .bundled_type(SCHEDULER, name)
            .unwrap_or_else(|| panic!("no type {name} in {SCHEDULER}"));
        self.module.enum_type(id, Vec::new())
    }

    /// The set argument for an E that is empty or not.
    pub(super) fn errors_arg(&mut self, fails: bool) -> TypeId {
        self.module.intern(Type::Set(SetSummary {
            fails,
            ..SetSummary::default()
        }))
    }

    /// `Scheduler.scope(background, name, body)`, and what the exit it returns raises.
    fn scheduled_scope(&mut self, item: &TaskItem, body: Expr, ret: TypeId) -> Expr {
        let name = self.std_function();
        let name = self.scheduled_name_value(name);
        let errors = self.errors_arg(item.fails);
        let background = Expr::Lit(Lit::Bool(item.background.is_some()));
        let call = self.scheduler_call("scope", vec![ret, errors], vec![background, name, body]);
        self.raise_exit(call, ret, errors, item.fails)
            .expect("Std.Exit is bundled")
    }

    /// `Option[Scheduler.Name]` of a public function of std.
    fn scheduled_name_value(&mut self, name: Option<String>) -> Expr {
        let ty = self.scheduler_ty("Name");
        let Type::Enum(enum_id, _) = *self.module.ty(ty) else {
            unreachable!("a type of Emela is an enum in the IR");
        };
        let name_ctor = CtorRef {
            enum_id,
            variant: 0,
        };
        match name {
            Some(name) => Expr::Ctor {
                ctor: self.module.some_ctor(),
                ty_args: vec![ty],
                args: vec![Expr::Ctor {
                    ctor: name_ctor,
                    ty_args: Vec::new(),
                    args: vec![Expr::Lit(Lit::String(name)), Expr::Lit(Lit::Bool(true))],
                }],
            },
            None => Expr::Ctor {
                ctor: self.module.none_ctor(),
                ty_args: vec![ty],
                args: Vec::new(),
            },
        }
    }

    /// The value of the `Exit[ret, errors]` that `exit` gives, whose failure is raised here: the
    /// functions of the runtime return one, since their types do not say whether they fail.
    pub(super) fn raise_exit(
        &mut self,
        exit: Expr,
        ret: TypeId,
        errors: TypeId,
        fails: bool,
    ) -> Option<Expr> {
        let enum_id = self.exit_enum()?;
        let failure = CtorRef {
            enum_id,
            variant: EXIT_FAILURE,
        };
        let cause_ty = *self.module.variant(failure).tys.first()?;
        let cause_ty = self.module.types.subst(cause_ty, &[ret, errors]);
        let value = self.module.local("value", ret);
        let cause = self.module.local("cause", cause_ty);
        let arm = |variant, x, body| Arm {
            pat: Pat::Ctor {
                ctor: CtorRef { enum_id, variant },
                fields: vec![Pat::Bind(x)],
            },
            guard: None,
            body,
        };
        let raise = Expr::Fiber {
            op: FiberOp::CauseRaise { fails },
            args: vec![Expr::Var(cause)],
        };
        Some(Expr::Match {
            scrutinee: Box::new(exit),
            arms: vec![
                arm(EXIT_SUCCESS, value, Expr::Var(value)),
                arm(EXIT_FAILURE, cause, raise),
            ],
        })
    }

    /// A call of the function `name` of `Rootstock.Scheduler`.
    pub(super) fn scheduler_call(
        &mut self,
        name: &str,
        ty_args: Vec<TypeId>,
        args: Vec<Expr>,
    ) -> Expr {
        let f = self.scheduler_fn(name);
        super::generic_call(super::direct_marked(&self.module, f, args, false), &ty_args)
    }

    /// `Scheduler.attempt(run)`, for a `run` that may suspend.
    fn scheduled_attempt(&mut self, ty_args: Vec<TypeId>, run: Expr) -> Expr {
        let def = self.scheduler_def("attempt");
        // The suspending copy: R is its third type parameter (`suspend.rs`).
        let f = self.fn_id(def, 1 << 2);
        let args = vec![run, self.ev_arg()];
        super::generic_call(super::direct_marked(&self.module, f, args, false), &ty_args)
    }

    fn scheduler_fn(&mut self, name: &str) -> FnId {
        let def = self.scheduler_def(name);
        self.fn_id(def, 0)
    }

    fn scheduler_def(&self, name: &str) -> DefId {
        let def = self.bundled_defs(SCHEDULER, name).next();
        def.unwrap_or_else(|| panic!("no fn {name} in {SCHEDULER}"))
    }

    /// Makes the functions that the target calls ([`Scheduler`]), once something of the program
    /// may suspend or uses the scheduler. Returns whether it made them now, with bodies to lower.
    pub(super) fn add_scheduler(&mut self) -> bool {
        if !self.scheduled || self.module.scheduler.is_some() {
            return false;
        }
        let needed = self.module.functions.iter().any(|(_, f)| f.suspends)
            || self.fns.keys().any(|&(def, _)| {
                matches!(&self.hir.defs[def].module, DefModule::Source(m)
                    if self.modules[*m].name.to_string() == SCHEDULER)
            });
        if needed {
            let functions = Scheduler::NAMES.map(|name| self.scheduler_fn(name));
            self.module.scheduler = Some(Scheduler::new(functions));
        }
        needed
    }

    /// The enum of the return type (Exit, CauseKind).
    fn ret_enum(&self, fn_ty: &FnTy) -> Option<EnumId> {
        match &fn_ty.ret {
            Ty::Named(con, _) => self.enums.get(self.types.ty_table.def(*con)).copied(),
            _ => None,
        }
    }

    /// Whether the built-in handler that provides `effect` makes a run-time scope: the effect has
    /// the operation start (Tasks, Spawn). `Some(true)` for a background: start returns `()`
    /// (Spawn, `[task.background]`).
    pub(super) fn task_handler(&self, effect: EffectId) -> Option<bool> {
        let def = self.module.effects[effect]
            .ops
            .iter()
            .find(|o| o.name == "start")?;
        Some(def.ret == TypeId::UNIT)
    }

    /// The index of the operation start of the IR effect `effect`.
    fn start_op(&self, effect: EffectId) -> Option<usize> {
        self.module.effects[effect]
            .ops
            .iter()
            .position(|o| o.name == "start")
    }

    /// `with` binds and body, with the rest of the with after each of `items` put inside its
    /// run-time scope (see the module documentation).
    pub(super) fn wrap_task_items(
        &mut self,
        mut binds: Vec<WithBind>,
        body: Expr,
        ret: TypeId,
        mut items: Vec<TaskItem>,
    ) -> Expr {
        if items.is_empty() {
            return Expr::With {
                binds,
                body: Box::new(body),
            };
        }
        let item = items.remove(0);
        let after = binds.split_off(item.at + 1);
        binds.pop();
        for other in &mut items {
            other.at -= item.at;
        }
        let scope_ty = self.scope_ty();
        let scope = self.module.local("s", scope_ty);
        let on_failure = item
            .background
            .as_ref()
            .map(|f| (self.module.local("on_failure", f.ty), f));
        let handler =
            self.task_handler_value(&item, scope, on_failure.as_ref().map(|(l, f)| (*l, *f)));
        let mut inner = vec![WithBind::new(item.local, handler)];
        inner.extend(after);
        let inner = self.wrap_task_items(inner, body, ret, items);
        let inner = match self.std_function().filter(|_| !self.scheduled) {
            Some(function) => self.labelled(scope, function, inner),
            None => inner,
        };
        // A function of `Rootstock.Scheduler` takes a function value of the language.
        let ev = self.scheduled.then(|| self.ev_local());
        let inner_ty = self.module.func(FnType {
            params: vec![scope_ty],
            ret,
            fails: item.fails,
            suspends: true,
            ev: ev.is_some(),
            uses: false,
            sets: None,
        });
        let body = Expr::Lambda {
            params: std::iter::once(scope).chain(ev).collect(),
            ty: inner_ty,
            body: Box::new(inner),
            suspends: true,
        };
        let run = if self.scheduled {
            self.scheduled_scope(&item, body, ret)
        } else {
            Expr::Fiber {
                op: FiberOp::Scope {
                    fails: item.fails,
                    background: item.background.is_some(),
                },
                args: vec![body],
            }
        };
        let run = match on_failure {
            Some((l, f)) => Expr::Let {
                var: l,
                value: Box::new(f.value.clone()),
                body: Box::new(run),
            },
            None => run,
        };
        if binds.is_empty() {
            return run;
        }
        Expr::With {
            binds,
            body: Box::new(run),
        }
    }

    /// The handler value of a group or a background on the run-time scope `scope`:
    ///
    /// ```text
    /// Tasks { start: fn(g) { fiber#fork(s, fn() { g(ev) }) } }
    /// Spawn { start: fn(g) { fiber#fork(s, fn() { attempt(fn() { g(ev) }) match {
    ///   Failure(c) -> on_failure(c), _ -> () } }); () } }
    /// ```
    fn task_handler_value(
        &mut self,
        item: &TaskItem,
        scope: Local,
        on_failure: Option<(Local, &OnFailure)>,
    ) -> Expr {
        let effect = item.effect;
        let ops_len = self.module.effects[effect].ops.len();
        let start = self
            .start_op(effect)
            .expect("a task handler's effect has start");
        let background = on_failure.is_some();
        let ret = if background {
            TypeId::UNIT
        } else {
            TypeId::ANY
        };
        // The task function as wrapped by `StartCall`: it takes the table at the with and returns
        // the task's value, whose type each start chooses.
        let g_ty = self.module.func(FnType {
            params: vec![TypeId::EVIDENCE],
            ret,
            fails: item.fails,
            suspends: true,
            ev: false,
            uses: false,
            sets: None,
        });
        let g = self.module.local("g", g_ty);
        let child_ev = self.scheduled.then(|| self.ev_local());
        let child_ty = self.module.func(FnType {
            params: Vec::new(),
            ret,
            fails: item.fails && !background,
            suspends: true,
            ev: child_ev.is_some(),
            uses: false,
            sets: None,
        });
        let call_g = Expr::Call {
            callee: Callee::Indirect(Box::new(Expr::Var(g))),
            args: vec![item.ev.clone()],
            fails: item.fails,
            suspends: true,
        };
        // Tasks run as suspending functions (the runtime steps them along even if they do not
        // suspend).
        let task = match on_failure {
            None => call_g,
            Some((f, info)) => {
                let attempted_ev = self.scheduled.then(|| self.ev_local());
                let attempted_ty = self.module.func(FnType {
                    params: Vec::new(),
                    ret: TypeId::UNIT,
                    fails: item.fails,
                    suspends: true,
                    ev: attempted_ev.is_some(),
                    uses: false,
                    sets: None,
                });
                let exit = self.exit_enum().expect("Std.Exit is bundled");
                let exit_ty = self.module.enum_type(exit, vec![TypeId::UNIT; 2]);
                let x = self.module.local("exit", exit_ty);
                let cause_ty = match self.module.ty(info.ty).clone() {
                    Type::Fn(f) => f.params.first().copied().unwrap_or(TypeId::ANY),
                    _ => TypeId::ANY,
                };
                let c = self.module.local("cause", cause_ty);
                let mut args = vec![Expr::Var(c)];
                if info.takes_ev {
                    args.push(item.ev.clone());
                }
                let report = Expr::Call {
                    callee: Callee::Indirect(Box::new(Expr::Var(f))),
                    args,
                    fails: false,
                    suspends: info.suspends,
                };
                let attempted = Expr::Lambda {
                    params: attempted_ev.into_iter().collect(),
                    ty: attempted_ty,
                    body: Box::new(call_g),
                    suspends: true,
                };
                let attempt = if self.scheduled {
                    let errors = self.errors_arg(item.fails);
                    let effects = self.module.intern(Type::Set(SetSummary {
                        suspends: true,
                        ev: true,
                        ..SetSummary::default()
                    }));
                    self.scheduled_attempt(vec![TypeId::UNIT, errors, effects], attempted)
                } else {
                    Expr::Fiber {
                        op: FiberOp::Attempt {
                            exit,
                            suspends: true,
                            keep: false,
                        },
                        args: vec![attempted],
                    }
                };
                Expr::Let {
                    var: x,
                    value: Box::new(attempt),
                    body: Box::new(Expr::Match {
                        scrutinee: Box::new(Expr::Var(x)),
                        arms: vec![
                            Arm {
                                pat: Pat::Ctor {
                                    ctor: CtorRef {
                                        enum_id: exit,
                                        variant: EXIT_FAILURE,
                                    },
                                    fields: vec![Pat::Bind(c)],
                                },
                                guard: None,
                                body: report,
                            },
                            Arm {
                                pat: Pat::Wild,
                                guard: None,
                                body: Expr::Lit(Lit::Unit),
                            },
                        ],
                    }),
                }
            }
        };
        let child = Expr::Lambda {
            params: child_ev.into_iter().collect(),
            ty: child_ty,
            body: Box::new(task),
            suspends: true,
        };
        let fork = if self.scheduled {
            let errors = self.errors_arg(item.fails && !background);
            self.scheduler_call("fork", vec![ret, errors], vec![Expr::Var(scope), child])
        } else {
            Expr::Fiber {
                op: FiberOp::Fork,
                args: vec![Expr::Var(scope), child],
            }
        };
        // start of Spawn returns `()`, not the task.
        let fork = if background {
            Expr::Let {
                var: self.module.local("_", TypeId::ANY),
                value: Box::new(fork),
                body: Box::new(Expr::Lit(Lit::Unit)),
            }
        } else {
            fork
        };
        let start_ty = self.module.fn_type(
            vec![g_ty],
            if background {
                TypeId::UNIT
            } else {
                TypeId::ANY
            },
        );
        let mut ops = vec![Expr::Lit(Lit::Unit); ops_len];
        ops[start] = Expr::Lambda {
            params: vec![g],
            ty: start_ty,
            body: Box::new(fork),
            suspends: false,
        };
        Expr::Handler {
            name: if background { "Background" } else { "Tasks" }.to_owned(),
            effect,
            ops,
        }
    }

    /// The enum `Exit` of `Std.Exit`.
    pub(super) fn exit_enum(&self) -> Option<EnumId> {
        self.hir.defs.iter().find_map(|(def, data)| {
            let here = matches!(&data.module, DefModule::Source(m)
                if self.modules[*m].name.to_string() == "Std.Exit");
            if here && data.name == "Exit" {
                self.enums.get(def).copied()
            } else {
                None
            }
        })
    }

    /// Prepares lowering a start call on the capability value `handler` (whose type's tag is
    /// `tag`, Tasks or Spawn). `op_ty` is the instantiated type of start.
    pub(super) fn start_call(
        &mut self,
        handler: Expr,
        tag: &Tag,
        op_ty: &Ty,
        expr: ExprId,
    ) -> Option<StartCall> {
        let effect = self.effect_id(&self.key_here(tag));
        let start = self.start_op(effect)?;
        let Ty::Fn(op_ty) = op_ty else {
            return None;
        };
        let f_ty = op_ty.params.first()?;
        let f_ir_ty = self.ty(f_ty);
        let cap_ty = self.module.handler(effect);
        let f_call = Call {
            fails: matches!(f_ty, Ty::Fn(f) if !f.fails.is_empty()),
            suspends: self.ty_suspends(f_ty),
        };
        let g_ty = self.wrapped_ty(f_ty, vec![TypeId::EVIDENCE], f_call);
        let ty_args = self.op_ty_args(effect, start, expr);
        Some(StartCall {
            handler,
            effect,
            op: start,
            ty_args,
            f_call,
            f_takes_ev: self.ty_takes_ev(f_ty),
            g_ty,
            cap: self.module.local("tasks", cap_ty),
            f: self.module.local("f", f_ir_ty),
            ev: self.ev_local(),
        })
    }

    /// The type of a lambda with parameters `params` that calls a value of type `f_ty` with the
    /// mark `call` and returns its value.
    fn wrapped_ty(&mut self, f_ty: &Ty, params: Vec<TypeId>, call: Call) -> TypeId {
        let ret = match f_ty {
            Ty::Fn(f) => self.ty(&f.ret),
            _ => TypeId::ANY,
        };
        self.module.func(FnType {
            params,
            ret,
            fails: call.fails,
            suspends: call.suspends,
            ev: false,
            uses: false,
            sets: None,
        })
    }

    /// The type of start's parameter in the IR (`OpDef::params`): the task function `f` as wrapped
    /// by [`StartCall`], which takes the evidence table as an ordinary parameter and returns `f`'s
    /// value.
    pub(super) fn wrapped_child(&mut self, f: TypeId) -> TypeId {
        match self.module.ty(f).clone() {
            Type::Fn(f) => self.module.func(FnType {
                params: vec![TypeId::EVIDENCE],
                ev: false,
                sets: None,
                ..f
            }),
            _ => f,
        }
    }

    /// Whether `op` is the operation join of Tasks (`[task.group]`).
    pub(super) fn is_join_op(&self, op: DefId) -> bool {
        let data = &self.hir.defs[op];
        data.name == "join"
            && data
                .parent
                .is_some_and(|effect| self.is_intrinsic_effect(effect))
    }

    /// Whether operation `op` on a capability value is start of Tasks or Spawn.
    pub(super) fn is_start_op(&self, effect: DefId, op: DefId) -> bool {
        self.is_intrinsic_effect(effect) && self.hir.defs[op].name == "start"
    }
}
