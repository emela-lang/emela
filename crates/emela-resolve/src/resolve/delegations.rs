//! The parameters of the fns of impls and handlers written `fn name by e` (`[trait.impl]`,
//! `[effect.handler]`), which come from the declaration of the function or operation. They are
//! added once every item is lowered, since the declaration can come later or be in another module.

use la_arena::ArenaMap;
use rowan::TextRange;
use smol_str::SmolStr;

use super::Resolver;
use crate::builtins::prelude_trait_fn_params;
use crate::hir::{
    Arg, DefId, DefKind, Delegation, Expr, ExprId, ExprKind, Item, LocalData, LocalId, LocalKind,
    Param, Program, Res, Span,
};

impl Resolver<'_> {
    /// Records into [`Program::delegations`] a body lowered as a call without arguments.
    pub(super) fn add_delegation(&mut self, call: ExprId, self_local: Option<LocalId>) {
        let delegation = Delegation {
            self_local,
            takes_self: false,
        };
        self.program.delegations.insert(call, delegation);
    }

    /// Gives each fn written `by e` the parameters of its declaration, and its body the same
    /// arguments. One whose declaration was not found (reported) keeps none.
    pub(super) fn declare_delegations(&mut self) {
        let mut items = std::mem::take(&mut self.program.items);
        let mut declared: ArenaMap<ExprId, Vec<SmolStr>> = ArenaMap::default();
        for (_, item) in items.iter() {
            let fns: Vec<(Option<ExprId>, Res)> = match item {
                Item::Impl(i) => i.fns.iter().map(|f| (f.body, f.trait_fn)).collect(),
                Item::Handler(h) => h.ops.iter().map(|o| (o.body, o.op)).collect(),
                _ => continue,
            };
            for (body, declaration) in fns {
                if let (Some(body), Res::Def(def)) = (body, declaration)
                    && self.program.delegations.contains_idx(body)
                    && let Some(names) = declared_params(&self.program, items.get(def), def)
                {
                    declared.insert(body, names);
                }
            }
        }
        for (_, item) in items.iter_mut() {
            let fns: Vec<(Option<ExprId>, &mut Vec<Param>)> = match item {
                Item::Impl(i) => i.fns.iter_mut().map(|f| (f.body, &mut f.params)).collect(),
                Item::Handler(h) => h.ops.iter_mut().map(|o| (o.body, &mut o.params)).collect(),
                _ => continue,
            };
            for (body, params) in fns {
                if let Some(body) = body
                    && let Some(names) = declared.remove(body)
                {
                    *params = self.delegated_params(body, names);
                }
            }
        }
        self.program.items = items;
    }

    /// Makes the parameters `names` of the fn whose body is the delegation `body`, and passes them
    /// to its call.
    fn delegated_params(&mut self, body: ExprId, names: Vec<SmolStr>) -> Vec<Param> {
        let span = self.program.exprs[body].span;
        let empty = Span {
            range: TextRange::empty(span.range.start()),
            ..span
        };
        let mut params = Vec::with_capacity(names.len());
        let mut passed = Vec::with_capacity(names.len());
        for name in names {
            let delegation = &mut self.program.delegations[body];
            // `self` is reserved, so only the parameter `self` has this name.
            let local = match delegation.self_local {
                Some(local) if name == "self" => {
                    delegation.takes_self = true;
                    local
                }
                _ => self.program.locals.alloc(LocalData {
                    name,
                    kind: LocalKind::PatParam,
                    span: empty,
                }),
            };
            params.push(Param {
                local,
                ty: None,
                borrowed: None,
            });
            let value = self.program.exprs.alloc(Expr {
                kind: ExprKind::Path(Res::Local(local)),
                span,
            });
            passed.push(Arg {
                label: None,
                value,
                punned: false,
            });
        }
        if let ExprKind::Call { args, .. } = &mut self.program.exprs[body].kind {
            *args = passed;
        }
        params
    }
}

/// The names of the parameters that `def`, a function of a trait or an operation of an effect,
/// declares in `item`.
fn declared_params(program: &Program, item: Option<&Item>, def: DefId) -> Option<Vec<SmolStr>> {
    let sig = match item {
        Some(Item::TraitFn(f)) => &f.sig,
        Some(Item::Op(o)) => &o.sig,
        None if program.defs[def].kind == DefKind::TraitFn => {
            let names = prelude_trait_fn_params(&program.defs[def].name)?;
            return Some(names.iter().map(|&n| n.into()).collect());
        }
        _ => return None,
    };
    let name = |p: &Param| program.locals[p.local].name.clone();
    Some(sig.params.iter().map(name).collect())
}

/// Before signatures are lowered, `Show.show` is known from the Prelude.
/// An effect operation with the same name has no fallback signature.
#[test]
fn a_missing_operation_signature_does_not_borrow_a_prelude_parameter() {
    use crate::{MemoryFs, NoBuiltins, collect_modules};
    use std::path::Path;

    let fs = MemoryFs::new(["src/main.emel"]);
    let (modules, errors) = collect_modules(&fs, Path::new("src"), false);
    assert!(errors.is_empty());
    let main = modules.iter().next().unwrap().0;
    let mut resolver = Resolver::new(&modules, &NoBuiltins);
    resolver.add_module(main);
    let file = emela_syntax::parse("effect Screen { fn show(value: Int) -> () }\n");
    resolver.collect(main, &file.tree());
    let program = &resolver.program;
    let params = |kind| {
        let (id, _) = program
            .defs
            .iter()
            .find(|(_, d)| d.kind == kind && d.name == "show")
            .unwrap();
        declared_params(program, program.item(id), id)
    };
    assert_eq!(params(DefKind::TraitFn).unwrap(), ["self"]);
    assert_eq!(params(DefKind::Op), None);
}
