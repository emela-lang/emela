//! Items without a name that provide an effect with type parameters by name (W4102,
//! `[effect.decl]`, `[effect.with]`, `[effect.layer]`).
//!
//! Whether an item is reported depends only on the names that are resolved; the message also shows
//! the type arguments that inference finds. What `check/by_name.rs` reports is the use of such an
//! effect by name.

use emela_resolve::alias_name;
use emela_resolve::hir::{DefId, DefModule, ExprKind, Item, MemberKind, Res, Span, WithItem};
use smol_str::SmolStr;

use super::BodyInfer;
use super::with::item_with_params;
use crate::decl::layer::{handler_tags, member_as_written};
use crate::decl::traits::in_core;
use crate::diagnostic::{Diagnostic, DiagnosticKind, GenericEffectProvided, ProvidedInstead};
use crate::ty::{Tag, Ty};

impl BodyInfer<'_> {
    /// Reports the items of the `with`s and the layers of the group. The bundled sources provide
    /// State by name until the next minor version, and what they do is not the program's.
    pub(super) fn check_provided_by_name(&mut self) {
        let program = self.program;
        let mut found = Vec::new();
        for (expr, insts) in self.item_insts.iter() {
            let with = &program.exprs[expr];
            let ExprKind::With { handlers, .. } = &with.kind else {
                continue;
            };
            if in_core(program, &DefModule::Source(with.span.module)) {
                continue;
            }
            for (item, inst) in handlers.iter().zip(insts) {
                if item.bind.is_some() || item.of_for {
                    continue;
                }
                if item.by.is_some() {
                    if let Res::Def(x) = item.res
                        && program.is_generic_effect(x)
                    {
                        let example = program.written_capability_example(x, &item.ty_args);
                        let instead = ProvidedInstead::Capability {
                            label: example.label,
                        };
                        let effect = program.effect_as_written(x, &item.ty_args);
                        self.diags
                            .push(provided(program, item.span, x, effect, instead));
                    }
                    continue;
                }
                let (tags, opened) = match (self.member_item(item), item.res) {
                    (Some(member), _) => {
                        let tags = match &inst.member {
                            Some(opened) => opened.effects.clone(),
                            None => self.member_tags(member),
                        };
                        (tags, self.member_with_args(item, member))
                    }
                    (None, Res::Def(h)) if matches!(program.item(h), Some(Item::Handler(_))) => (
                        handler_tags(self.sigs, self.ty_table, h, &inst.args),
                        item_with_params(program, h),
                    ),
                    _ => continue,
                };
                if let Some(tag) = self.generic(tags) {
                    let (name, item_) =
                        if program.is_std_state(tag.def) && opened.starts_with("State(") {
                            ("count".into(), SmolStr::new_static("State(0)"))
                        } else {
                            (alias_name(&program.defs[tag.def].name), opened)
                        };
                    let instead = ProvidedInstead::Named { name, item: item_ };
                    found.push((item.span, tag, inst.owner, instead));
                }
            }
        }
        for ((layer, insts), (_, members)) in self.layer_insts.iter().zip(&self.layer_members) {
            let Some(Item::Layer(item)) = program.item(*layer) else {
                continue;
            };
            if in_core(program, &program.defs[*layer].module) {
                continue;
            }
            for ((m, inst), opened) in item.members.iter().zip(insts).zip(members) {
                let tags = match (opened, m.res) {
                    (Some(opened), _) => opened.effects.clone(),
                    (None, Res::Def(def)) => match program.item(def) {
                        Some(Item::Handler(_)) => {
                            handler_tags(self.sigs, self.ty_table, def, &inst.args)
                        }
                        Some(Item::Member(_)) => self.member_tags(def),
                        _ => continue,
                    },
                    _ => continue,
                };
                if let Some(tag) = self.generic(tags) {
                    found.push((m.span, tag, None, ProvidedInstead::LayerParameter));
                }
            }
        }
        for (span, tag, owner, instead) in found {
            let tag = tag.map_args(|a| self.ctx.resolve(a));
            let is_known = tag.args.iter().all(|a| {
                let mut known = self.ctx.free_vars(a).is_empty();
                a.visit(&mut |t| known &= !matches!(t, Ty::Error));
                known
            });
            let effect = if is_known {
                self.show_tag_in(&tag, owner)
            } else {
                program.defs[tag.def].name.clone()
            };
            self.diags
                .push(provided(program, span, tag.def, effect, instead));
        }
    }

    /// The first effect with type parameters.
    fn generic(&self, tags: Vec<Tag>) -> Option<Tag> {
        (tags.into_iter()).find(|t| self.program.is_generic_effect(t.def))
    }

    /// The effects of the declaration of `member`, whose type arguments are not known.
    fn member_tags(&self, member: DefId) -> Vec<Tag> {
        let Some(Item::Member(m)) = self.program.item(member) else {
            return Vec::new();
        };
        (m.effects.iter())
            .filter_map(|e| match e.res {
                Res::Def(d) => Some(Tag::with_args(d, vec![Ty::Error; e.args.len()])),
                _ => None,
            })
            .collect()
    }

    /// `item`, which opens `member`, with the parentheses that it has.
    fn member_with_args(&self, item: &WithItem, member: DefId) -> SmolStr {
        let written = member_as_written(self.program, item);
        match self.program.item(member) {
            Some(Item::Member(m)) if m.kind == MemberKind::Static => written,
            Some(Item::Member(m)) if m.sig.params.is_empty() => {
                SmolStr::new(format!("{written}()"))
            }
            _ => SmolStr::new(format!("{written}(...)")),
        }
    }
}

fn provided(
    program: &emela_resolve::hir::Program,
    span: Span,
    def: DefId,
    effect: SmolStr,
    instead: ProvidedInstead,
) -> Diagnostic {
    Diagnostic {
        span: Some(span),
        kind: DiagnosticKind::GenericEffectProvided(Box::new(GenericEffectProvided {
            effect,
            instead,
            is_state: program.is_std_state(def),
        })),
    }
}
