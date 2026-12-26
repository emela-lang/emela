//! A tail call can go to a different copy of the same source function. If the copies form a
//! cycle, giving each one a loop of its own still consumes stack. Give the cycle one loop, with
//! a variant for each copy's arguments. For example, the loop for `swap(n - 1, b, a)` has arms
//! for `(Int, Int, String)` and `(Int, String, Int)`. Each arm passes the other variant to the
//! next iteration. The original functions remain entry points with their original signatures.

use la_arena::ArenaMap;
use rustc_hash::FxHashMap;

use super::{loopify_function, rewrite_tail, tail_calls};
use crate::build::{arm, call_suspends, ctor, match_, p_ctor, var};
use crate::ir::*;
use crate::opt::analysis::callgraph::CallGraph;

/// Find cycles of tail calls within the copies of a single function. A call out of the cycle
/// stays a call. Functions without any recursive tail calls need no rewriting.
pub(crate) fn loopify_copies(input: &Module, m: &mut Module, origins: &mut ArenaMap<FnId, FnId>) {
    let mut copies = CallGraph::default();
    for (id, f) in m.functions.iter() {
        if f.constant {
            continue;
        }
        tail_calls(&f.body, &mut |callee, _, arity| {
            if callee != id {
                let (Some(&a), Some(&b)) = (origins.get(id), origins.get(callee)) else {
                    return;
                };
                if !input.same_definition(a, b) {
                    return;
                }
            }
            let g = &m.functions[callee];
            if arity == g.params.len()
                && (f.ret, f.fails, f.suspends) == (g.ret, g.fails, g.suspends)
            {
                copies.callees.entry(id).or_default().push(callee);
            }
        });
    }
    for group in copies.sccs() {
        if let [id] = group[..] {
            if !copies.callees.get(&id).is_some_and(|cs| cs.contains(&id)) {
                continue;
            }
            if !m.functions[id].suspends {
                loopify_function(m, id);
                continue;
            }
        }
        share_loop(m, origins, &group);
    }
}

fn share_loop(m: &mut Module, origins: &mut ArenaMap<FnId, FnId>, group: &[FnId]) {
    let first = &m.functions[group[0]];
    let (ret, fails, suspends) = (first.ret, first.fails, first.suspends);
    let name = first.name.clone();
    let origin = first.origin.clone();
    let source = origins.get(group[0]).copied();
    let variants = group
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let fields = m.functions[f]
                .params
                .iter()
                .map(|&p| m.locals[p].ty)
                .collect();
            VariantDef::positional(&format!("Call{i}"), fields)
        })
        .collect();
    let enum_id = m.add_enum(EnumDef {
        name: format!("{name}: arguments"),
        params: 0,
        variants,
        error: false,
        external: false,
    });
    let state = m.enum_type(enum_id, Vec::new());
    let calls: FxHashMap<_, _> = group
        .iter()
        .enumerate()
        .map(|(variant, &f)| (f, CtorRef { enum_id, variant }))
        .collect();

    let driver = m.declare(&format!("{name}: loop"), false);
    if let Some(source) = source {
        origins.insert(driver, source);
    }
    m.functions[driver].origin = origin.clone();
    m.functions[driver].fails = fails;
    m.functions[driver].suspends = suspends;

    // A suspending call spends one unit of the fiber's budget ([task.basic]). Pass the next
    // arguments through a suspending call so this still happens, after evaluating them.
    let pass = suspends.then(|| {
        let f = m.declare(&format!("{name}: next"), false);
        if let Some(source) = source {
            origins.insert(f, source);
        }
        let arg = m.local("args", state);
        m.define(f, vec![arg], state, var(arg));
        m.functions[f].origin = origin;
        m.functions[f].suspends = true;
        f
    });

    let mut arms = Vec::new();
    for &id in group {
        // Move the original parameters into the pattern. Fresh parameters for the entry point
        // keep each local bound exactly once, including those captured in the original body.
        let func = &mut m.functions[id];
        let fields = func
            .params
            .iter_mut()
            .map(|p| {
                let old = *p;
                *p = m.locals.alloc(m.locals[old].clone());
                Pat::Bind(old)
            })
            .collect();
        let args = func.params.iter().copied().map(var).collect();
        let entry = Expr::Call {
            callee: Callee::Direct {
                f: driver,
                ty_args: Vec::new(),
            },
            args: vec![ctor(calls[&id], args)],
            fails,
            suspends,
        };
        let mut body = std::mem::replace(&mut func.body, entry);
        rewrite_tail(&mut body, &|callee, args| {
            let next = ctor(*calls.get(&callee)?, std::mem::take(args));
            let next = match pass {
                Some(f) => call_suspends(f, vec![next]),
                None => next,
            };
            Some(Expr::Recur(vec![next]))
        });
        arms.push(arm(p_ctor(calls[&id], fields), body));
    }

    let start = m.local("start", state);
    let current = m.local("args", state);
    let body = Expr::Loop {
        vars: vec![current],
        inits: vec![var(start)],
        body: Box::new(match_(var(current), arms)),
    };
    m.define(driver, vec![start], ret, body);
}
