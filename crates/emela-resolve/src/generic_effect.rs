//! Effects with type parameters, which are to be used only through capabilities and labels
//! (`[effect.decl]`): which effects these are, and the capability and the label that a help names in
//! place of their name.

use smol_str::SmolStr;

use crate::alias_name;
use crate::hir::{DefId, DefKind, Item, Program, Res, TypeId, TypeKind, TypeParam};

/// What a help names in place of an effect with type parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityExample {
    /// A parameter that takes a capability: `c: use State[Int]`.
    pub capability: SmolStr,
    /// The underlying effect of a label: `State[Int]`. `None` for a built-in effect, which cannot
    /// have labels (E4201).
    pub label: Option<SmolStr>,
}

impl CapabilityExample {
    /// ``take a capability, like `c: use State[Int]`, or declare a label, like `effect Hits of
    /// State[Int]` ``
    pub fn help(&self) -> String {
        let capability = format!("take a capability, like `{}`", self.capability);
        match &self.label {
            Some(label) => {
                format!("{capability}, or declare a label, like `effect Hits of {label}`")
            }
            None => capability,
        }
    }
}

impl Program {
    /// The type parameters of `def`, an effect. A label has none, and neither has another
    /// definition.
    fn effect_type_params(&self, def: DefId) -> &[TypeParam] {
        match self.item(def) {
            Some(Item::Effect(e)) => &e.type_params,
            _ => &[],
        }
    }

    /// Whether `def` is an effect with type parameters. A label is not one (`[effect.label]`).
    pub fn is_generic_effect(&self, def: DefId) -> bool {
        !self.effect_type_params(def).is_empty()
    }

    /// Whether `def` is the effect State of std (`[effect.state]`).
    pub fn is_std_state(&self, def: DefId) -> bool {
        self.std_def("State", "State") == Some(def)
    }

    /// What a help names in place of `effect`. `written` is the effect with type arguments, and
    /// whether they are concrete: the effect of a label has no type parameters
    /// (`[effect.label]`). It is `None` where they are not known.
    pub fn capability_example(
        &self,
        effect: DefId,
        written: Option<(SmolStr, bool)>,
    ) -> CapabilityExample {
        let name = &self.defs[effect].name;
        let params = self.effect_type_params(effect);
        if matches!(self.item(effect), Some(Item::Effect(e)) if e.is_intrinsic) {
            let effect = written.map_or_else(
                || {
                    let params: Vec<&str> = (params.iter())
                        .map(|p| self.defs[p.def].name.as_str())
                        .collect();
                    SmolStr::new(format!("{name}[{}]", params.join(", ")))
                },
                |(written, _)| written,
            );
            return CapabilityExample {
                capability: SmolStr::new(format!("{}: use {effect}", alias_name(name))),
                label: None,
            };
        }
        let example = if self.is_std_state(effect) {
            SmolStr::new_static("State[Int]")
        } else {
            SmolStr::new(format!("{name}[{}]", vec!["..."; params.len()].join(", ")))
        };
        let (capability, label) = match written {
            Some((written, true)) => (written.clone(), written),
            Some((written, false)) => (written, example),
            None => (example.clone(), example),
        };
        CapabilityExample {
            capability: SmolStr::new(format!("c: use {capability}")),
            label: Some(label),
        }
    }

    /// [`Self::capability_example`] for `effect` with the type arguments written after it.
    pub fn written_capability_example(&self, effect: DefId, args: &[TypeId]) -> CapabilityExample {
        let written = (!args.is_empty()).then(|| {
            let concrete = args.iter().all(|&a| self.is_concrete(a));
            (self.effect_as_written(effect, args), concrete)
        });
        self.capability_example(effect, written)
    }

    /// `State[Int]`, or `State` when no type arguments are written.
    pub fn effect_as_written(&self, effect: DefId, args: &[TypeId]) -> SmolStr {
        self.applied(Res::Def(effect), args).into()
    }

    fn applied(&self, res: Res, args: &[TypeId]) -> String {
        let name = match res {
            Res::Def(def) => self.defs[def].name.as_str(),
            Res::Local(_) | Res::Err => "_",
        };
        if args.is_empty() {
            return name.to_owned();
        }
        format!("{name}[{}]", self.types_as_written(args))
    }

    fn types_as_written(&self, types: &[TypeId]) -> String {
        let types: Vec<String> = types.iter().map(|&t| self.type_as_written(t)).collect();
        types.join(", ")
    }

    fn type_as_written(&self, ty: TypeId) -> String {
        let errors = |set: &crate::hir::ErrorSet| {
            let items: Vec<String> = (set.items.iter())
                .map(|&(res, _)| self.applied(res, &[]))
                .collect();
            match items.is_empty() {
                true => "{}".to_owned(),
                false => items.join(" | "),
            }
        };
        let effects = |set: &crate::hir::EffectSet| {
            let items: Vec<String> = (set.items.iter())
                .map(|e| self.applied(e.res, &e.args))
                .collect();
            match items.is_empty() {
                true => "{}".to_owned(),
                false => format!("{{ {} }}", items.join(", ")),
            }
        };
        match &self.types[ty].kind {
            TypeKind::Path { res, args } => self.applied(*res, args),
            TypeKind::SelfType => "Self".to_owned(),
            TypeKind::Unit => "()".to_owned(),
            TypeKind::Tuple(items) => format!("({})", self.types_as_written(items)),
            TypeKind::Fn {
                params,
                ret,
                fails,
                uses,
            } => {
                let mut out = format!("fn({})", self.types_as_written(params));
                if let Some(ret) = ret {
                    out += &format!(" -> {}", self.type_as_written(*ret));
                }
                if let Some(fails) = fails {
                    out += &format!(" fails {}", errors(fails));
                }
                if let Some(uses) = uses {
                    out += &format!(" uses {}", effects(uses));
                }
                out
            }
            TypeKind::Cap(caps) => {
                let caps: Vec<String> = (caps.iter())
                    .map(|e| self.applied(e.res, &e.args))
                    .collect();
                format!("use {}", caps.join(" + "))
            }
            TypeKind::ErrorSet(set) => errors(set),
            TypeKind::EffectSet(set) => effects(set),
            TypeKind::Missing => "...".to_owned(),
        }
    }

    /// Whether no type parameter is written in `ty`.
    fn is_concrete(&self, ty: TypeId) -> bool {
        let all = |types: &[TypeId]| types.iter().all(|&t| self.is_concrete(t));
        let named =
            |res: Res| !matches!(res, Res::Def(d) if self.defs[d].kind == DefKind::TypeParam);
        let errors = |set: &crate::hir::ErrorSet| set.items.iter().all(|&(res, _)| named(res));
        let effects =
            |refs: &[crate::hir::EffectRef]| refs.iter().all(|e| named(e.res) && all(&e.args));
        match &self.types[ty].kind {
            TypeKind::Path { res, args } => named(*res) && all(args),
            TypeKind::SelfType => false,
            TypeKind::Unit | TypeKind::Missing => true,
            TypeKind::Tuple(items) => all(items),
            TypeKind::Fn {
                params,
                ret,
                fails,
                uses,
            } => {
                all(params)
                    && ret.is_none_or(|t| self.is_concrete(t))
                    && fails.as_ref().is_none_or(errors)
                    && uses.as_ref().is_none_or(|u| effects(&u.items))
            }
            TypeKind::Cap(caps) => effects(caps),
            TypeKind::ErrorSet(set) => errors(set),
            TypeKind::EffectSet(set) => effects(&set.items),
        }
    }
}
