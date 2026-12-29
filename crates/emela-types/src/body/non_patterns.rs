//! The types of the expressions that are written where a binding has its pattern (E1111,
//! [`Program::non_patterns`]), for the editor.
//!
//! No body has these expressions: they would add their E, their R and their constraints on types
//! to what is reported of the rest. They are inferred once the program has its types, and what is
//! wrong in them is not reported.
//!
//! [`Program::non_patterns`]: emela_resolve::hir::Program::non_patterns

use emela_resolve::hir::{DefId, ExprId, PatId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{BodyInfer, BodyTypes, resolve_all};
use crate::check::program_types::ProgramTypes;

impl BodyInfer<'_> {
    /// Keeps those of the left side `pat` in the definition being inferred.
    pub(super) fn find_non_patterns(&mut self, pat: PatId) {
        if let Some(def) = self.current
            && let Some(exprs) = self.program.non_patterns.get(pat)
        {
            self.non_patterns.extend(exprs.iter().map(|&e| (def, e)));
        }
    }

    /// Infers `exprs`, each in its definition, with the types that the variables of these
    /// definitions have in `types`. The result has only the types and what they decide, without
    /// anything of `types`.
    pub(crate) fn infer_non_patterns(
        mut self,
        mut exprs: Vec<(DefId, ExprId)>,
        types: &ProgramTypes,
    ) -> BodyTypes {
        // The variables of the groups mean nothing here, and sets are not solved: a set variable
        // without a solution is empty.
        self.ctx.set_row_solution(FxHashMap::default());
        let defs: FxHashSet<DefId> = exprs.iter().map(|&(def, _)| def).collect();
        for (local, def) in types.local_owner.iter() {
            if defs.contains(def)
                && let Some(ty) = types.locals.get(local)
            {
                let ty = self.ctx.resolve(&ty.vars_to_error());
                self.locals.insert(local, ty);
            }
        }

        while let Some((def, expr)) = exprs.pop() {
            self.enter(def);
            self.infer_expr(expr);
            // Those of the bindings inside it, whose variables have types now.
            exprs.append(&mut self.non_patterns);
        }
        self.check_numbers();
        self.finish_diverts();

        resolve_all(&mut self.ctx, &mut self.exprs);
        resolve_all(&mut self.ctx, &mut self.pats);
        for ty in self.type_args.values_mut().flatten() {
            self.ctx.resolve_in_place(ty);
        }
        for row in self.type_rows.values_mut().flatten() {
            self.ctx.resolve_row_in_place(row);
        }
        let mut body = BodyTypes {
            exprs: self.exprs,
            pats: self.pats,
            fields: self.fields,
            calls: self.calls,
            type_args: self.type_args,
            type_rows: self.type_rows,
            pat_fields: self.pat_fields,
            ops: self.ops,
            members: self.member_opens,
            methods: self.methods,
            ..BodyTypes::default()
        };
        for (local, def) in self.local_owner {
            if let Some(ty) = self.locals.get(local) {
                body.locals.insert(local, self.ctx.resolve(ty));
            }
            body.local_owner.insert(local, def);
        }
        body
    }
}
