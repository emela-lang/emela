//! Linear array ownership analysis for the JS backend.
//!
//! Emela arrays are immutable values, so `Array.set(a, i, x)` normally copies `a` (`$arraySet`).
//! When a loop owns an array variable linearly — no reference to it escapes and no read follows a
//! write — the first write copies the array once (setting a per-loop boolean flag) and every later
//! write mutates that private copy in place (`$arrayPut`).
//!
//! Compared to a single-loop `Recur`-only check, this analysis also tracks ownership:
//!
//! - through linear `let` chains (`let b = Array.set(a, ...); ...`),
//! - across linear `Array.set` calls on the exit of a loop (such as `attract` in `n-body`),
//! - into nested loops whose init consumes the outer array and whose exits return the updated
//!   array (sharing the outer loop's ownership flag so inner loops do not re-copy on every turn),
//! - past inner loops that read/copy the array without ever escaping or returning it (such as
//!   `count_flips(perm, 0)` before `next(perm, ...)`), and
//! - across a `match` on a constructor returned by a linear inner loop whose arms immediately
//!   unpack the array back into the outer loop's `Recur` (such as `Step::Next` in `fannkuch-redux`).
//!
//! Every analysis failure rolls back cleanly, leaving unproved `Array.set` sites as copying
//! `$arraySet`.

use std::collections::{HashMap, HashSet};

use emela_core::{Builtin, CtorRef, Expr, Local, Pat};

use super::has_recur;

/// Identifier of a per-loop JS boolean ownership flag (`let $tN = false;`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct FlagId(u32);

/// How an `Array.set` expression should be emitted in JS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WritePlan {
    /// First possible write on this path: test `flag`, mutate in place if true, otherwise set
    /// `flag = true` and copy with `$arraySet`.
    CheckAndPut(FlagId),
    /// The array operand is guaranteed to have already performed a write on the same chain (for
    /// example the outer `Array.set` of `Array.set(Array.set(a, ...), ...)`), so `$arrayPut` can
    /// run directly without re-checking the flag.
    PutUnchecked,
}

/// Per-function linear array ownership plan, keyed by AST node address within the immutable
/// `&Module`.
#[derive(Debug, Default)]
pub(super) struct ArrayOwnership {
    /// Flags that each `Expr::Loop` node must declare right before entering its `for (;;)`.
    loop_flags: HashMap<*const Expr, Vec<FlagId>>,
    /// Planned in-place / copy-on-first-write `Array.set` expressions.
    writes: HashMap<*const Expr, WritePlan>,
}

impl ArrayOwnership {
    pub(super) fn loop_flags(&self, loop_expr: &Expr) -> Option<&[FlagId]> {
        self.loop_flags
            .get(&(loop_expr as *const Expr))
            .map(Vec::as_slice)
    }

    pub(super) fn write_plan(&self, set_expr: &Expr) -> Option<WritePlan> {
        self.writes.get(&(set_expr as *const Expr)).copied()
    }
}

/// Analyzes `body` (top-down, outer loops first) and returns all proven linear array flags and
/// `Array.set` write plans.
pub(super) fn analyze(body: &Expr) -> ArrayOwnership {
    let mut analyzer = Analyzer::default();
    analyzer.walk(body);
    analyzer.out
}

#[derive(Default)]
struct Analyzer {
    out: ArrayOwnership,
    next_flag: u32,
    /// Inner `(loop_ptr, param_index)` pairs already claimed by an enclosing loop's flag.
    claimed: HashSet<(*const Expr, usize)>,
}

impl Analyzer {
    fn walk(&mut self, e: &Expr) {
        if let Expr::Loop { vars, body, .. } = e {
            let loop_ptr = e as *const Expr;
            for (k, &v) in vars.iter().enumerate() {
                if self.claimed.contains(&(loop_ptr, k)) {
                    continue;
                }
                let flag = FlagId(self.next_flag);
                let mut tx = Tx::new(flag, true);
                if tx.check_loop_body(body, v, k, ExitMode::Root)
                    && (tx.wrote_on_recur || tx.writes.len() >= 2)
                {
                    self.next_flag += 1;
                    self.out.loop_flags.entry(loop_ptr).or_default().push(flag);
                    for (ptr, plan) in tx.writes {
                        self.out.writes.insert(ptr, plan);
                    }
                    self.claimed.insert((loop_ptr, k));
                    for claim in tx.claimed {
                        self.claimed.insert(claim);
                    }
                }
            }
        }
        e.for_each_child(&mut |child| self.walk(child));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExitMode {
    /// The loop that owns `flag`: exits terminate the loop permanently.
    Root,
    /// An inner loop borrowing an outer loop's `flag`: every normal exit must return the sole
    /// active array holder (or diverge).
    Borrowed,
    /// A dry-run non-escaping loop check: every normal exit must discard the array completely
    /// (not mention it at all) so it cannot escape via the loop's return value.
    Contained,
}

#[derive(Clone, Copy)]
struct TransformInfo {
    /// Whether at least one `Array.set` appeared anywhere inside the transform.
    wrote_any: bool,
    /// Whether every normal exit path of this expression is guaranteed to have executed an
    /// `Array.set` on the chain (meaning `flag` is guaranteed `true` afterwards).
    guaranteed_written: bool,
}

/// Transactional staging state for proving one linear array variable chain.
///
/// When `record` is `false`, performs a dry-run containment proof without recording writes or
/// claims (used to verify that an inner loop such as `count_flips` does not escape an outer
/// array while keeping its own flag independent).
struct Tx {
    flag: FlagId,
    record: bool,
    writes: Vec<(*const Expr, WritePlan)>,
    claimed: Vec<(*const Expr, usize)>,
    wrote_on_recur: bool,
}

#[derive(Clone, Copy)]
struct Checkpoint {
    writes_len: usize,
    claimed_len: usize,
    wrote_on_recur: bool,
}

impl Tx {
    fn new(flag: FlagId, record: bool) -> Self {
        Self {
            flag,
            record,
            writes: Vec::new(),
            claimed: Vec::new(),
            wrote_on_recur: false,
        }
    }

    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            writes_len: self.writes.len(),
            claimed_len: self.claimed.len(),
            wrote_on_recur: self.wrote_on_recur,
        }
    }

    fn rollback(&mut self, cp: Checkpoint) {
        self.writes.truncate(cp.writes_len);
        self.claimed.truncate(cp.claimed_len);
        self.wrote_on_recur = cp.wrote_on_recur;
    }

    fn record_write(&mut self, e: &Expr, plan: WritePlan) {
        if self.record {
            self.writes.push((e as *const Expr, plan));
        }
    }

    fn record_claim(&mut self, e: &Expr, idx: usize) {
        if self.record {
            self.claimed.push((e as *const Expr, idx));
        }
    }

    fn check_loop_body(&mut self, body: &Expr, v: Local, k: usize, mode: ExitMode) -> bool {
        self.check_tail(body, v, k, mode, false)
    }

    /// Walks tail position `e` of the current loop, where `v` is the sole active holder of `flag`
    /// and `wrote_so_far` records whether a write already ran along the path to `e`.
    fn check_tail(
        &mut self,
        e: &Expr,
        v: Local,
        k: usize,
        mode: ExitMode,
        wrote_so_far: bool,
    ) -> bool {
        match e {
            Expr::Recur(args) => {
                let mut wrote_here = wrote_so_far;
                for (j, a) in args.iter().enumerate() {
                    if j < k {
                        if !self.non_escaping(a, v) {
                            return false;
                        }
                    } else if j == k {
                        let Some(info) = self.check_transform(a, v) else {
                            return false;
                        };
                        wrote_here |= info.wrote_any;
                    } else if matches!(&args[k], Expr::Var(x) if *x == v) {
                        // `args[k]` performs no write, so reading `v` in later args is safe.
                        if !self.non_escaping(a, v) {
                            return false;
                        }
                    } else if mentions(a, v) {
                        return false;
                    }
                }
                if wrote_here {
                    self.wrote_on_recur = true;
                }
                true
            }
            Expr::Let { var, value, body } => {
                // Case 1: `value` only reads (or non-escapingly inspects) `v`.
                if self.non_escaping(value, v) {
                    return self.check_tail(body, v, k, mode, wrote_so_far);
                }
                // Case 2: `value` linearly transforms `v` into `*var`, and `v` is dead in `body`.
                if !mentions(body, v) {
                    let cp = self.checkpoint();
                    if let Some(info) = self.check_transform(value, v)
                        && self.check_tail(body, *var, k, mode, wrote_so_far || info.wrote_any)
                    {
                        return true;
                    }
                    self.rollback(cp);
                }
                // Case 2b: `let step = <packed_expr>; match step { ... }` where `step` is only
                // matched right away and `v` is dead in `body`.
                if mode != ExitMode::Contained
                    && !mentions(body, v)
                    && let Expr::Match { scrutinee, arms } = body.as_ref()
                    && matches!(scrutinee.as_ref(), Expr::Var(s) if s == var)
                    && arms.iter().all(|arm| {
                        !mentions(&arm.body, *var)
                            && arm.guard.as_ref().is_none_or(|g| !mentions(g, *var))
                    })
                {
                    let cp = self.checkpoint();
                    if self.check_packed_match(value, arms, v, k, mode, wrote_so_far) {
                        return true;
                    }
                    self.rollback(cp);
                }
                // Case 3: In `Root` mode, a non-recurring exit `let` may safely leave its writes
                // as copying `$arraySet`.
                if mode == ExitMode::Root && !has_recur(e) {
                    return true;
                }
                false
            }
            Expr::If { cond, then, else_ } => {
                if !self.non_escaping(cond, v) {
                    return mode == ExitMode::Root && !has_recur(e);
                }
                self.check_tail(then, v, k, mode, wrote_so_far)
                    && self.check_tail(else_, v, k, mode, wrote_so_far)
            }
            Expr::Match { scrutinee, arms } => {
                // Case 4a: normal match where `scrutinee` does not consume `v`.
                if self.non_escaping(scrutinee, v) {
                    return arms.iter().all(|arm| {
                        arm.guard.as_ref().is_none_or(|g| self.non_escaping(g, v))
                            && self.check_tail(&arm.body, v, k, mode, wrote_so_far)
                    });
                }
                // Case 4b: `scrutinee` linearly packs `v` into a constructor (e.g. `Step::Next`)
                // and the match arms immediately unpack it into the outer loop's `Recur`.
                if mode != ExitMode::Contained
                    && arms.iter().all(|arm| {
                        !mentions(&arm.body, v)
                            && arm.guard.as_ref().is_none_or(|g| !mentions(g, v))
                    })
                {
                    let cp = self.checkpoint();
                    if self.check_packed_match(scrutinee, arms, v, k, mode, wrote_so_far) {
                        return true;
                    }
                    self.rollback(cp);
                }
                mode == ExitMode::Root && !has_recur(e)
            }
            // Loop exit (no `Recur` of this loop inside `e`, unless `has_recur(e)`).
            _ => {
                if has_recur(e) {
                    return false;
                }
                match mode {
                    ExitMode::Root => {
                        // Try to optimize a linear exit write (e.g. `Array.set(bodies, i, a)` in
                        // `attract`), rolling back cleanly if the exit is more complex.
                        let cp = self.checkpoint();
                        if self.check_transform(e, v).is_none() {
                            self.rollback(cp);
                        }
                        true
                    }
                    ExitMode::Borrowed => {
                        if diverges(e) && !mentions(e, v) {
                            return true;
                        }
                        let cp = self.checkpoint();
                        if self.check_transform(e, v).is_some() {
                            true
                        } else {
                            self.rollback(cp);
                            false
                        }
                    }
                    ExitMode::Contained => !mentions(e, v),
                }
            }
        }
    }

    /// Checks `match scrutinee { arms }` where `scrutinee` consumes `v` and returns constructors
    /// carrying the updated array at a consistent field position per constructor.
    fn check_packed_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[emela_core::Arm],
        v: Local,
        k: usize,
        mode: ExitMode,
        wrote_so_far: bool,
    ) -> bool {
        let mut carriers: HashMap<CtorRef, usize> = HashMap::new();
        let mut non_carriers: HashSet<CtorRef> = HashSet::new();
        let mut wrote_in_scrut = false;
        if !self.check_packed_expr(
            scrutinee,
            v,
            &mut carriers,
            &mut non_carriers,
            &mut wrote_in_scrut,
        ) || carriers.is_empty()
        {
            return false;
        }
        let wrote = wrote_so_far || wrote_in_scrut;
        for arm in arms {
            match &arm.pat {
                Pat::Ctor { ctor, fields } => {
                    if let Some(&field_idx) = carriers.get(ctor) {
                        match fields.get(field_idx) {
                            Some(Pat::Bind(bound))
                                if arm
                                    .guard
                                    .as_ref()
                                    .is_none_or(|g| self.non_escaping(g, *bound)) =>
                            {
                                if !self.check_tail(&arm.body, *bound, k, mode, wrote) {
                                    return false;
                                }
                            }
                            Some(Pat::Wild) if mode == ExitMode::Root && !has_recur(&arm.body) => {}
                            _ => return false,
                        }
                    } else if non_carriers.contains(ctor) {
                        match mode {
                            ExitMode::Root if !has_recur(&arm.body) => {}
                            ExitMode::Borrowed if diverges(&arm.body) => {}
                            _ => return false,
                        }
                    } else {
                        // Unreachable constructor arm from `scrutinee`.
                        if mode == ExitMode::Borrowed && !diverges(&arm.body) {
                            return false;
                        }
                        if has_recur(&arm.body) {
                            return false;
                        }
                    }
                }
                Pat::Wild if mode == ExitMode::Root && !has_recur(&arm.body) => {}
                _ => return false,
            }
        }
        true
    }

    /// Checks that `e` linearly consumes `v` and produces constructor values whose carrying field
    /// positions are recorded in `carriers` (or non-carrying constructors in `non_carriers`).
    fn check_packed_expr(
        &mut self,
        e: &Expr,
        v: Local,
        carriers: &mut HashMap<CtorRef, usize>,
        non_carriers: &mut HashSet<CtorRef>,
        wrote: &mut bool,
    ) -> bool {
        match e {
            Expr::Ctor { ctor, args, .. } => {
                let mut found: Option<usize> = None;
                for (i, a) in args.iter().enumerate() {
                    if found.is_none() {
                        if self.non_escaping(a, v) {
                            continue;
                        }
                        let Some(info) = self.check_transform(a, v) else {
                            return false;
                        };
                        *wrote |= info.wrote_any;
                        found = Some(i);
                    } else if mentions(a, v) {
                        return false;
                    }
                }
                if let Some(field_idx) = found {
                    if non_carriers.contains(ctor) {
                        return false;
                    }
                    if let Some(&prev) = carriers.get(ctor)
                        && prev != field_idx
                    {
                        return false;
                    }
                    carriers.insert(*ctor, field_idx);
                } else {
                    if carriers.contains_key(ctor) {
                        return false;
                    }
                    non_carriers.insert(*ctor);
                }
                true
            }
            Expr::Let { var, value, body } => {
                if self.non_escaping(value, v) {
                    return self.check_packed_expr(body, v, carriers, non_carriers, wrote);
                }
                if !mentions(body, v)
                    && let Some(info) = self.check_transform(value, v)
                {
                    *wrote |= info.wrote_any;
                    return self.check_packed_expr(body, *var, carriers, non_carriers, wrote);
                }
                false
            }
            Expr::If { cond, then, else_ } => {
                self.non_escaping(cond, v)
                    && self.check_packed_expr(then, v, carriers, non_carriers, wrote)
                    && self.check_packed_expr(else_, v, carriers, non_carriers, wrote)
            }
            Expr::Match { scrutinee, arms } => {
                self.non_escaping(scrutinee, v)
                    && arms.iter().all(|arm| {
                        arm.guard.as_ref().is_none_or(|g| self.non_escaping(g, v))
                            && self.check_packed_expr(&arm.body, v, carriers, non_carriers, wrote)
                    })
            }
            Expr::Loop { vars, inits, body } => {
                let Some((p, init_info)) = self.check_loop_inits(inits, v) else {
                    return false;
                };
                if mentions(body, v) {
                    return false;
                }
                *wrote |= init_info.wrote_any;
                if !self.check_packed_loop_body(body, vars[p], p, carriers, non_carriers, wrote) {
                    return false;
                }
                self.record_claim(e, p);
                true
            }
            _ => diverges(e) && !mentions(e, v),
        }
    }

    fn check_packed_loop_body(
        &mut self,
        e: &Expr,
        v: Local,
        k: usize,
        carriers: &mut HashMap<CtorRef, usize>,
        non_carriers: &mut HashSet<CtorRef>,
        wrote: &mut bool,
    ) -> bool {
        match e {
            Expr::Recur(args) => {
                for (j, a) in args.iter().enumerate() {
                    if j < k {
                        if !self.non_escaping(a, v) {
                            return false;
                        }
                    } else if j == k {
                        let Some(info) = self.check_transform(a, v) else {
                            return false;
                        };
                        *wrote |= info.wrote_any;
                    } else if matches!(&args[k], Expr::Var(x) if *x == v) {
                        if !self.non_escaping(a, v) {
                            return false;
                        }
                    } else if mentions(a, v) {
                        return false;
                    }
                }
                true
            }
            Expr::Let { var, value, body } => {
                if self.non_escaping(value, v) {
                    return self.check_packed_loop_body(body, v, k, carriers, non_carriers, wrote);
                }
                if !mentions(body, v)
                    && let Some(info) = self.check_transform(value, v)
                {
                    *wrote |= info.wrote_any;
                    return self.check_packed_loop_body(
                        body,
                        *var,
                        k,
                        carriers,
                        non_carriers,
                        wrote,
                    );
                }
                false
            }
            Expr::If { cond, then, else_ } => {
                self.non_escaping(cond, v)
                    && self.check_packed_loop_body(then, v, k, carriers, non_carriers, wrote)
                    && self.check_packed_loop_body(else_, v, k, carriers, non_carriers, wrote)
            }
            Expr::Match { scrutinee, arms } => {
                self.non_escaping(scrutinee, v)
                    && arms.iter().all(|arm| {
                        arm.guard.as_ref().is_none_or(|g| self.non_escaping(g, v))
                            && self.check_packed_loop_body(
                                &arm.body,
                                v,
                                k,
                                carriers,
                                non_carriers,
                                wrote,
                            )
                    })
            }
            _ => !has_recur(e) && self.check_packed_expr(e, v, carriers, non_carriers, wrote),
        }
    }

    /// Checks that `inits` passes `v` linearly into a unique loop parameter `p` (all other inits
    /// only read `v`, and no init after `p` mentions `v` if `inits[p]` may write).
    fn check_loop_inits(&mut self, inits: &[Expr], v: Local) -> Option<(usize, TransformInfo)> {
        let mut target: Option<(usize, TransformInfo, bool)> = None;
        for (i, init) in inits.iter().enumerate() {
            if let Some((_, _, is_bare_var)) = target {
                if is_bare_var {
                    if !self.non_escaping(init, v) {
                        return None;
                    }
                } else if mentions(init, v) {
                    return None;
                }
            } else {
                if self.non_escaping(init, v) {
                    continue;
                }
                let is_bare_var = matches!(init, Expr::Var(x) if *x == v);
                let info = self.check_transform(init, v)?;
                target = Some((i, info, is_bare_var));
            }
        }
        target.map(|(p, info, _)| (p, info))
    }

    /// Checks that `e` takes the sole holder `v` of `flag` and evaluates to the sole updated array
    /// holder (preserving `flag`'s invariant on every normal exit).
    fn check_transform(&mut self, e: &Expr, v: Local) -> Option<TransformInfo> {
        match e {
            Expr::Var(x) if *x == v => Some(TransformInfo {
                wrote_any: false,
                guaranteed_written: false,
            }),
            Expr::Builtin {
                op: Builtin::ArraySet | Builtin::ArraySwap,
                args,
                ..
            } => {
                let (arr_expr, rest) = args.split_first()?;
                if matches!(arr_expr, Expr::Var(x) if *x == v) {
                    if !rest.iter().all(|a| self.non_escaping(a, v)) {
                        return None;
                    }
                    self.record_write(e, WritePlan::CheckAndPut(self.flag));
                    Some(TransformInfo {
                        wrote_any: true,
                        guaranteed_written: true,
                    })
                } else {
                    let inner = self.check_transform(arr_expr, v)?;
                    if rest.iter().any(|a| mentions(a, v)) {
                        return None;
                    }
                    let plan = if inner.guaranteed_written {
                        WritePlan::PutUnchecked
                    } else {
                        WritePlan::CheckAndPut(self.flag)
                    };
                    self.record_write(e, plan);
                    Some(TransformInfo {
                        wrote_any: true,
                        guaranteed_written: true,
                    })
                }
            }
            Expr::Let { var, value, body } => {
                if self.non_escaping(value, v) {
                    return self.check_transform(body, v);
                }
                if !mentions(body, v) {
                    let first = self.check_transform(value, v)?;
                    let second = self.check_transform(body, *var)?;
                    return Some(TransformInfo {
                        wrote_any: first.wrote_any || second.wrote_any,
                        guaranteed_written: first.guaranteed_written || second.guaranteed_written,
                    });
                }
                None
            }
            Expr::If { cond, then, else_ } => {
                if !self.non_escaping(cond, v) {
                    return None;
                }
                let t = if diverges(then) && !mentions(then, v) {
                    None
                } else {
                    Some(self.check_transform(then, v)?)
                };
                let f = if diverges(else_) && !mentions(else_, v) {
                    None
                } else {
                    Some(self.check_transform(else_, v)?)
                };
                match (t, f) {
                    (Some(t), Some(f)) => Some(TransformInfo {
                        wrote_any: t.wrote_any || f.wrote_any,
                        guaranteed_written: t.guaranteed_written && f.guaranteed_written,
                    }),
                    (Some(x), None) | (None, Some(x)) => Some(x),
                    (None, None) => None,
                }
            }
            Expr::Match { scrutinee, arms } => {
                if !self.non_escaping(scrutinee, v) {
                    return None;
                }
                let mut wrote_any = false;
                let mut guaranteed_written = true;
                let mut any_live = false;
                for arm in arms {
                    if !arm.guard.as_ref().is_none_or(|g| self.non_escaping(g, v)) {
                        return None;
                    }
                    if diverges(&arm.body) && !mentions(&arm.body, v) {
                        continue;
                    }
                    let info = self.check_transform(&arm.body, v)?;
                    wrote_any |= info.wrote_any;
                    guaranteed_written &= info.guaranteed_written;
                    any_live = true;
                }
                any_live.then_some(TransformInfo {
                    wrote_any,
                    guaranteed_written,
                })
            }
            Expr::Loop { vars, inits, body } => {
                let (p, init_info) = self.check_loop_inits(inits, v)?;
                // The inner loop must access the array only through `vars[p]`, never by reading
                // the outer `v` directly (which would alias while mutating).
                if mentions(body, v) {
                    return None;
                }
                let before_writes = self.writes.len();
                let prev_recur = self.wrote_on_recur;
                if !self.check_loop_body(body, vars[p], p, ExitMode::Borrowed) {
                    return None;
                }
                let inner_wrote =
                    self.writes.len() > before_writes || self.wrote_on_recur != prev_recur;
                self.record_claim(e, p);
                Some(TransformInfo {
                    wrote_any: init_info.wrote_any || inner_wrote,
                    // Conservatively assume the inner loop could take 0 turns without writing.
                    guaranteed_written: init_info.guaranteed_written,
                })
            }
            _ => None,
        }
    }

    /// Whether every occurrence of `v` in `e` is read-only or contained inside an inner loop that
    /// never mutates `v` in place and never escapes `v` (such as `count_flips(perm, 0)`).
    fn non_escaping(&self, e: &Expr, v: Local) -> bool {
        if reads_only(e, v) {
            return true;
        }
        if let Expr::Let { value, body, .. } = e {
            return self.non_escaping(value, v) && self.non_escaping(body, v);
        }
        // Allow an inner `Expr::Loop` that takes `v` into one parameter, never mutates `v` via
        // the outer flag (it will use `$arraySet` or its own fresh flag), and never mentions that
        // parameter in any loop exit.
        if let Expr::Loop { vars, inits, body } = e {
            if !reads_only(body, v) {
                return false;
            }
            let mut passed: Vec<usize> = Vec::new();
            for (i, init) in inits.iter().enumerate() {
                if reads_only(init, v) {
                    continue;
                }
                if matches!(init, Expr::Var(x) if *x == v) {
                    passed.push(i);
                } else {
                    return false;
                }
            }
            if passed.len() != 1 {
                return false;
            }
            let p = passed[0];
            let mut dry = Tx::new(FlagId(u32::MAX), false);
            return dry.check_loop_body(body, vars[p], p, ExitMode::Contained);
        }
        false
    }
}

/// Whether `e` unconditionally aborts without returning a value to its enclosing expression.
fn diverges(e: &Expr) -> bool {
    match e {
        Expr::Builtin {
            op: Builtin::Panic, ..
        }
        | Expr::Fail(_) => true,
        Expr::Let { body, .. } => diverges(body),
        Expr::If { then, else_, .. } => diverges(then) && diverges(else_),
        _ => false,
    }
}

/// Whether every occurrence of `v` in `e` is the array of a read, outside any lambda.
fn reads_only(e: &Expr, v: Local) -> bool {
    match e {
        Expr::Var(x) => *x != v,
        Expr::Builtin {
            op:
                Builtin::ArraySize
                | Builtin::ArrayGet
                | Builtin::ArrayGetOr
                | Builtin::ArrayLoadUnchecked,
            args,
            ..
        } => {
            let rest = if matches!(args.first(), Some(Expr::Var(x)) if *x == v) {
                &args[1..]
            } else {
                &args[..]
            };
            rest.iter().all(|a| reads_only(a, v))
        }
        Expr::Lambda { body, .. } => !mentions(body, v),
        _ => {
            let mut ok = true;
            e.for_each_child(&mut |c| ok &= reads_only(c, v));
            ok
        }
    }
}

/// Whether `v` occurs in `e`.
fn mentions(e: &Expr, v: Local) -> bool {
    if matches!(e, Expr::Var(x) if *x == v) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= mentions(c, v));
    found
}

#[cfg(test)]
mod tests {
    use emela_core::build::*;
    use emela_core::{Arm, CtorRef, EnumDef, Lit, Module, Pat, TypeId, VariantDef, VariantFields};

    use super::*;

    fn set(a: Expr, i: Expr, x: Expr) -> Expr {
        builtin_ty(Builtin::ArraySet, vec![TypeId::INT], vec![a, i, x])
    }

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
            let lp = Expr::Loop {
                vars: vec![a, n],
                inits: vec![var(a), int(0)],
                body: Box::new(if_(bool(true), var(a), recur)),
            };
            analyze(&lp).loop_flags(&lp).is_some_and(|fs| fs.len() == 1)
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
    fn nested_loop_and_exit_set_share_outer_flag() {
        let mut m = Module::new();
        let a0 = m.local("a0", TypeId::UNIT);
        let a1 = m.local("a1", TypeId::UNIT);
        let a2 = m.local("a2", TypeId::UNIT);
        let step = m.local("step", TypeId::INT);
        let j = m.local("j", TypeId::INT);

        // Inner loop like `attract`: writes on Recur AND writes on exit.
        let inner_exit = set(var(a2), int(0), int(99));
        let inner_recur_set = set(var(a2), var(j), int(42));
        let inner_loop = Expr::Loop {
            vars: vec![a2, j],
            inits: vec![var(a1), int(1)],
            body: Box::new(if_(
                bool(false),
                inner_exit,
                Expr::Recur(vec![inner_recur_set, int(2)]),
            )),
        };
        let outer = Expr::Loop {
            vars: vec![a1, step],
            inits: vec![var(a0), int(10)],
            body: Box::new(if_(
                bool(false),
                var(a1),
                Expr::Recur(vec![inner_loop, int(9)]),
            )),
        };
        let plan = analyze(&outer);
        let outer_flags = plan.loop_flags(&outer).expect("outer loop owns flag");
        assert_eq!(outer_flags.len(), 1);
        let flag = outer_flags[0];

        // Locate inner loop and its two Array.set nodes inside `outer`.
        let Expr::Loop { body, .. } = &outer else {
            unreachable!()
        };
        let Expr::If { else_, .. } = body.as_ref() else {
            unreachable!()
        };
        let Expr::Recur(args) = else_.as_ref() else {
            unreachable!()
        };
        let inner_ref = &args[0];
        assert!(
            plan.loop_flags(inner_ref).is_none(),
            "inner loop should borrow outer flag without declaring its own"
        );
        let Expr::Loop {
            body: inner_body, ..
        } = inner_ref
        else {
            unreachable!()
        };
        let Expr::If {
            then: exit_ref,
            else_: rec_ref,
            ..
        } = inner_body.as_ref()
        else {
            unreachable!()
        };
        let Expr::Recur(inner_args) = rec_ref.as_ref() else {
            unreachable!()
        };
        assert_eq!(
            plan.write_plan(exit_ref),
            Some(WritePlan::CheckAndPut(flag))
        );
        assert_eq!(
            plan.write_plan(&inner_args[0]),
            Some(WritePlan::CheckAndPut(flag))
        );
    }

    #[test]
    fn rejects_inner_loop_reading_outer_array_directly() {
        let mut m = Module::new();
        let a0 = m.local("a0", TypeId::UNIT);
        let a1 = m.local("a1", TypeId::UNIT);
        let a2 = m.local("a2", TypeId::UNIT);
        let j = m.local("j", TypeId::INT);

        // Unsound if inner borrows outer's flag: `inner` reads `a1` after mutating `a2`!
        let inner_loop = Expr::Loop {
            vars: vec![a2, j],
            inits: vec![var(a1), int(0)],
            body: Box::new(if_(
                bool(false),
                var(a2),
                Expr::Recur(vec![set(var(a2), int(0), read(a1, 0)), int(1)]),
            )),
        };
        let outer = Expr::Loop {
            vars: vec![a1],
            inits: vec![var(a0)],
            body: Box::new(if_(bool(false), var(a1), Expr::Recur(vec![inner_loop]))),
        };
        let plan = analyze(&outer);
        assert!(
            plan.loop_flags(&outer).is_none(),
            "outer must not share flag when inner reads outer var"
        );
    }

    #[test]
    fn rejects_borrowed_inner_loop_returning_unrelated_array() {
        let mut m = Module::new();
        let shared = m.local("shared", TypeId::UNIT);
        let a0 = m.local("a0", TypeId::UNIT);
        let a1 = m.local("a1", TypeId::UNIT);
        let a2 = m.local("a2", TypeId::UNIT);

        // Inner loop returns `shared` on exit: mutating it in outer would corrupt `shared`!
        let inner_loop = Expr::Loop {
            vars: vec![a2],
            inits: vec![var(a1)],
            body: Box::new(if_(
                bool(false),
                var(shared),
                Expr::Recur(vec![set(var(a2), int(0), int(1))]),
            )),
        };
        let outer = Expr::Loop {
            vars: vec![a1],
            inits: vec![var(a0)],
            body: Box::new(if_(bool(false), var(a1), Expr::Recur(vec![inner_loop]))),
        };
        let plan = analyze(&outer);
        assert!(plan.loop_flags(&outer).is_none());
    }

    #[test]
    fn packed_ctor_match_and_contained_inner_loop_preserve_ownership() {
        let mut m = Module::new();
        let step_enum = m.enums.alloc(EnumDef {
            name: "Step".to_owned(),
            params: 0,
            variants: vec![
                VariantDef {
                    name: "Next".to_owned(),
                    fields: VariantFields::Positional(1),
                    tys: vec![TypeId::UNIT],
                },
                VariantDef {
                    name: "Done".to_owned(),
                    fields: VariantFields::Positional(0),
                    tys: Vec::new(),
                },
            ],
            error: false,
            external: false,
        });
        let next_ctor = CtorRef {
            enum_id: step_enum,
            variant: 0,
        };
        let done_ctor = CtorRef {
            enum_id: step_enum,
            variant: 1,
        };

        let p0 = m.local("p0", TypeId::UNIT);
        let p = m.local("p", TypeId::UNIT);
        let cf_p = m.local("cf_p", TypeId::UNIT);
        let flips = m.local("flips", TypeId::INT);
        let np = m.local("np", TypeId::UNIT);
        let p_next = m.local("p_next", TypeId::UNIT);
        let f_res = m.local("f_res", TypeId::INT);

        // `count_flips`-like loop: copies `p` internally, returns Int, never escapes `p`.
        let count_flips = Expr::Loop {
            vars: vec![cf_p, flips],
            inits: vec![var(p), int(0)],
            body: Box::new(if_(
                bool(false),
                var(flips),
                Expr::Recur(vec![set(var(cf_p), int(0), int(1)), int(1)]),
            )),
        };
        // `next`-like loop returning `Next(set(np, 0, 2))` or `Done`.
        let next_loop = Expr::Loop {
            vars: vec![np],
            inits: vec![var(p)],
            body: Box::new(if_(
                bool(false),
                Expr::Ctor {
                    ctor: done_ctor,
                    ty_args: Vec::new(),
                    args: Vec::new(),
                },
                Expr::Ctor {
                    ctor: next_ctor,
                    ty_args: Vec::new(),
                    args: vec![set(var(np), int(0), int(2))],
                },
            )),
        };
        let match_next = Expr::Match {
            scrutinee: Box::new(next_loop),
            arms: vec![
                Arm {
                    pat: Pat::Ctor {
                        ctor: next_ctor,
                        fields: vec![Pat::Bind(p_next)],
                    },
                    guard: None,
                    body: Expr::Recur(vec![var(p_next)]),
                },
                Arm {
                    pat: Pat::Ctor {
                        ctor: done_ctor,
                        fields: Vec::new(),
                    },
                    guard: None,
                    body: Expr::Lit(Lit::Int(0)),
                },
            ],
        };
        let outer = Expr::Loop {
            vars: vec![p],
            inits: vec![var(p0)],
            body: Box::new(Expr::Let {
                var: f_res,
                value: Box::new(count_flips),
                body: Box::new(match_next),
            }),
        };

        let plan = analyze(&outer);
        let outer_flags = plan.loop_flags(&outer).expect("outer loop owns flag");
        assert_eq!(outer_flags.len(), 1);
        let Expr::Loop { body, .. } = &outer else {
            unreachable!()
        };
        let Expr::Let {
            value: cf_ref,
            body: match_ref,
            ..
        } = body.as_ref()
        else {
            unreachable!()
        };
        // `count_flips` must get its OWN separate flag (never mutates outer `p`!).
        let cf_flags = plan
            .loop_flags(cf_ref)
            .expect("count_flips gets its own fresh flag");
        assert_ne!(cf_flags[0], outer_flags[0]);
        // `next_loop` borrows `outer`'s flag (no fresh flag of its own).
        let Expr::Match { scrutinee, .. } = match_ref.as_ref() else {
            unreachable!()
        };
        assert!(plan.loop_flags(scrutinee).is_none());
    }
}
