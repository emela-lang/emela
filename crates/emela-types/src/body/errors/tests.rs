use super::*;
use crate::body::HandlerFacts;
use crate::decl::builtin::Builtins;
use emela_resolve::{MemoryFs, ModuleName, NoBuiltins, collect_modules, resolve};
use la_arena::ArenaMap;
use std::path::Path;

/// Check the solved error set in isolation (`[effect.escape]`, `[task.group]`).
/// The capability is nested in an error tag. A task that also captures it
/// directly can trigger a separate check, masking an error in this one.
#[test]
fn an_error_set_at_an_item_may_record_only_earlier_items() {
    let src = r#"@intrinsic
pub effect Tasks[E, R] {
  fn start(f: fn() -> () fails E uses R) -> ()
}
@intrinsic
pub handler Tasks[E, R]: Tasks[E, R]
error Saved(t: use Tasks[{}, {}])

fn f() {
  with first = Tasks(), second = Tasks() { () }
}
"#;
    let (mut modules, errors) =
        collect_modules(&MemoryFs::new(["src/main.emel"]), Path::new("src"), true);
    assert_eq!(errors, []);
    let (module, _) = modules.add_core(ModuleName::parse("Std.Task"), "task.emel".into());
    let parsed = emela_syntax::parse(src);
    assert_eq!(parsed.diagnostics(), []);
    let mut trees = ArenaMap::default();
    trees.insert(module, parsed.tree());
    let (p, errors) = resolve(&modules, &trees, &NoBuiltins);
    assert_eq!(errors, []);
    let (with, handlers) = p
        .exprs
        .iter()
        .find_map(|(id, e)| match &e.kind {
            ExprKind::With { handlers, .. } => Some((id, handlers)),
            _ => None,
        })
        .unwrap();
    let tasks = p.std_def("Task", "Tasks").unwrap();
    let error = p.std_def("Task", "Saved").unwrap();
    let types = crate::check_program(&p);
    assert_eq!(types.diags, []);
    let builtins = Builtins::new(&p);
    let closed = FxHashMap::default();
    let facts = HandlerFacts {
        uses: &types.handler_uses,
        fails: &types.handler_fails,
        layer_ty_args: &types.layer_ty_args,
        layer_members: &types.layer_members,
        layer_cap_args: &types.layer_cap_args,
    };
    let mut infer = BodyInfer::new(
        &p,
        &types.ty_table,
        &types.sigs,
        facts,
        &closed,
        &builtins,
        &types.traits,
    );
    let v = infer.ctx.new_row_var_at(handlers[1].span);
    infer.item_set_vars.insert(v, (with, 1));
    infer.ctx.enter_scope(with);
    infer.ctx.exit_scope();
    for (item, name) in [(0, "first"), (1, "second")] {
        let cap = CapElem {
            id: CapId::Item { with, item },
            name: name.into(),
            tag: Tag::new(tasks),
        };
        let caps = Row::from_elems([RowElem::Cap(cap)]);
        let saved = Tag::with_args(error, vec![Ty::Set(SetKind::Caps, caps)]);
        infer.ctx.set_row_solution(
            [(v, Row::from_elems([RowElem::Tag(saved)]))]
                .into_iter()
                .collect(),
        );
        infer.check_leaks();
        if item == 0 {
            assert_eq!(infer.diags, []);
        } else {
            assert_eq!(infer.diags.len(), 1, "{:?}", infer.diags);
            let DiagnosticKind::CapabilityLeak { cap, made_at, .. } = &infer.diags[0].kind else {
                panic!("expected a capability leak, got {:?}", infer.diags);
            };
            assert_eq!(cap, name);
            assert_eq!(*made_at, Some(handlers[1].span));
        }
    }
}
