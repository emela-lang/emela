//! Values: the right-hand side of a `let`.

use super::*;

impl Emitter<'_> {
    pub(super) fn value(&mut self, cx: &mut Cx<'_>, dst: Option<VarId>, value: &Value) {
        let f = cx.f;
        match value {
            Value::Const(c) => {
                let w = self.static_const(c);
                let c = self.constant(c);
                Self::assign(cx, dst, &c);
                if let Some(d) = dst
                    && !cx.static_vars.contains_key(&d)
                {
                    cx.static_vars.insert(d, w);
                    cx.static_trail.push(d);
                }
            }
            Value::Prim { op, ty, args } => {
                let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
                let e = prim(*op, *ty, &a);
                Self::assign(cx, dst, &e);
            }
            Value::Call { callee, args, .. } => self.call(cx, dst, callee, args),
            Value::Builtin { op, args } => self.builtin(cx, dst, *op, args),
            Value::Make { ctor, args } => {
                let core = self.core();
                let def = &core.enums[ctor.enum_id];
                if enum_repr(core, ctor.enum_id) == Repr::I32 {
                    Self::assign(cx, dst, &ctor.variant.to_string());
                    if let Some(d) = dst
                        && !cx.static_vars.contains_key(&d)
                    {
                        cx.static_vars
                            .insert(d, StaticWord::I32(ctor.variant as i32));
                        cx.static_trail.push(d);
                    }
                    return;
                }
                // A record held by value is a struct, without an allocation.
                if let Some(i) = dst.and_then(|d| self.values.index(f.vars[d].ty)) {
                    self.aggregate(cx, dst, i, args);
                    return;
                }
                let is_error = def.error;
                let key = DescKey {
                    tag: ctor.variant as u32,
                    enum_id: if is_error {
                        ix(ctor.enum_id) as i32
                    } else {
                        -1
                    },
                    name: def.variants[ctor.variant].name.clone(),
                    show: if is_error {
                        self.error_shows.get(&ctor.enum_id).copied()
                    } else {
                        None
                    },
                    refs: Self::refs_of(f, args),
                    value_size: 0,
                };
                let desc = self.desc(key.clone());
                if args.is_empty() {
                    let n = self.nullary_id(desc);
                    Self::assign(cx, dst, &format!("((em_ref)&em_n{n})"));
                    if let Some(d) = dst
                        && !cx.static_vars.contains_key(&d)
                    {
                        cx.static_vars
                            .insert(d, StaticWord::Ref(StaticRef::Nullary(n)));
                        cx.static_trail.push(d);
                    }
                } else if !is_error
                    && cx.cell.is_none()
                    && let Some(d) = dst
                    && let Some(words) = args
                        .iter()
                        .map(|a| self.static_word_of(cx, a))
                        .collect::<Option<Vec<_>>>()
                {
                    let n = self.static_obj(StaticDesc::User(desc), words);
                    Self::assign(cx, Some(d), &format!("((em_ref)&em_o{n})"));
                    if let std::collections::hash_map::Entry::Vacant(e) = cx.static_vars.entry(d) {
                        e.insert(StaticWord::Ref(StaticRef::Obj(n)));
                        cx.static_trail.push(d);
                    }
                } else {
                    self.alloc(cx, dst, desc, Some(&key), None, args);
                }
            }
            Value::Field { base, index, .. } | Value::TupleGet { base, index } => {
                let Some(d) = dst else { return };
                if let Some(i) = self.values.index(f.vars[*base].ty) {
                    // A record or tuple held by value: its member, no pointer.
                    let member = self.values.get(i).member(*index).to_owned();
                    cx.w.assign(&var(d), &format!("{}.{member}", var(*base)));
                    if !self.values.get(i).has_refs {
                        cx.agg_field_reads.insert(d, (*base, *index));
                    }
                    return;
                }
                match self.ct(f.vars[d].ty) {
                    CTy::Scalar(r) => {
                        cx.w.assign(&var(d), &slot(&var(*base), *index, r));
                    }
                    // The field of an enum value, which holds a box of the value.
                    CTy::Agg(i) => {
                        let e = self.unboxed(i, &slot(&var(*base), *index, Repr::Ref));
                        cx.w.assign(&var(d), &e);
                    }
                }
            }
            Value::Tag(v) => {
                let e = if self.values.index(f.vars[*v].ty).is_some() {
                    // A record has one constructor.
                    "0".to_owned()
                } else if f.vars[*v].repr == Repr::Ref {
                    format!("(int32_t){}", call("em_tag", [var(*v)]))
                } else {
                    var(*v)
                };
                Self::assign(cx, dst, &e);
            }
            Value::Tuple(elems) => {
                if let Some(i) = dst.and_then(|d| self.values.index(f.vars[d].ty)) {
                    self.aggregate(cx, dst, i, elems);
                    return;
                }
                let key = DescKey {
                    tag: 0,
                    enum_id: -1,
                    name: "tuple".into(),
                    show: None,
                    refs: Self::refs_of(f, elems),
                    value_size: 0,
                };
                let desc = self.desc(key.clone());
                if !elems.is_empty()
                    && cx.cell.is_none()
                    && let Some(d) = dst
                    && let Some(words) = elems
                        .iter()
                        .map(|a| self.static_word_of(cx, a))
                        .collect::<Option<Vec<_>>>()
                {
                    let n = self.static_obj(StaticDesc::User(desc), words);
                    Self::assign(cx, Some(d), &format!("((em_ref)&em_o{n})"));
                    if let std::collections::hash_map::Entry::Vacant(e) = cx.static_vars.entry(d) {
                        e.insert(StaticWord::Ref(StaticRef::Obj(n)));
                        cx.static_trail.push(d);
                    }
                } else {
                    self.alloc(cx, dst, desc, Some(&key), None, elems);
                }
            }
            Value::List { elems, tail } => {
                let Some(d) = dst else {
                    self.internal(format!("list without a destination in {}", f.name));
                    return;
                };
                if elems.is_empty() && tail.is_none() {
                    cx.w.assign(&var(d), "NULL");
                    if let std::collections::hash_map::Entry::Vacant(e) = cx.static_vars.entry(d) {
                        e.insert(StaticWord::Ref(StaticRef::Null));
                        cx.static_trail.push(d);
                    }
                    return;
                }
                if cx.cell.is_none() {
                    let static_tail = match tail {
                        None => Some(StaticRef::Null),
                        Some(t) => match self.static_word_of(cx, t) {
                            Some(StaticWord::Ref(r)) => Some(r),
                            _ => None,
                        },
                    };
                    if let Some(mut acc) = static_tail
                        && let Some(words) = elems
                            .iter()
                            .map(|e| self.static_word_of(cx, e))
                            .collect::<Option<Vec<_>>>()
                    {
                        for (e, w) in elems.iter().zip(words).rev() {
                            let desc = if Self::operand_repr(f, e) == Repr::Ref {
                                StaticDesc::ConsRef
                            } else {
                                StaticDesc::ConsVal
                            };
                            let n = self.static_obj(desc, vec![w, StaticWord::Ref(acc)]);
                            acc = StaticRef::Obj(n);
                        }
                        let expr = match acc {
                            StaticRef::Null => "NULL".to_owned(),
                            StaticRef::Lit(k) => format!("((em_ref)&em_s{k})"),
                            StaticRef::Nullary(k) => format!("((em_ref)&em_n{k})"),
                            StaticRef::Closure(k) => format!("((em_ref)&em_k{k})"),
                            StaticRef::Obj(k) => format!("((em_ref)&em_o{k})"),
                        };
                        cx.w.assign(&var(d), &expr);
                        if let std::collections::hash_map::Entry::Vacant(e) =
                            cx.static_vars.entry(d)
                        {
                            e.insert(StaticWord::Ref(acc));
                            cx.static_trail.push(d);
                        }
                        return;
                    }
                }
                let tail_str = match tail {
                    Some(t) => self.operand(t),
                    None => "NULL".to_owned(),
                };
                if let Some(cell) = cx.cell.take()
                    && let Some((last, prefix)) = elems.split_last()
                {
                    let r = Self::operand_repr(f, last) == Repr::Ref;
                    let target_desc = if r {
                        CellDesc::ConsRef
                    } else {
                        CellDesc::ConsVal
                    };
                    let desc_expr = if r {
                        "&em_desc_cons_ref"
                    } else {
                        "&em_desc_cons_val"
                    };
                    let flag = if r { "true" } else { "false" };
                    if let Some(info) = cx.cells.get(&cell).cloned() {
                        let same_desc = info.desc.as_ref() == Some(&target_desc);
                        let k0_kept = info.kept_boxed.contains(&0);
                        let k1_kept = info.kept_boxed.contains(&1);
                        let k0_unchanged = if let Operand::Var(x) = last
                            && cx.view_source.get(x) == Some(&(info.src, 0))
                        {
                            match self.ct(f.vars[*x].ty) {
                                CTy::Scalar(_) => same_desc && !k0_kept,
                                CTy::Agg(_) => k0_kept,
                            }
                        } else {
                            false
                        };
                        let k1_unchanged = if let Some(Operand::Var(x)) = tail
                            && cx.view_source.get(x) == Some(&(info.src, 1))
                        {
                            match self.ct(f.vars[*x].ty) {
                                CTy::Scalar(_) => same_desc && !k1_kept,
                                CTy::Agg(_) => false,
                            }
                        } else {
                            false
                        };
                        if !info.kept_boxed.is_empty()
                            || (same_desc && (k0_unchanged || k1_unchanged))
                        {
                            debug_assert!(info.kept_boxed.iter().all(|&k| k < 2));
                            let target = var(d);
                            let c = var(cell);
                            let w0 = self.word(f, last);
                            let w1 = word_of(Repr::Ref, &tail_str);
                            cx.w.if_begin(&call("EM_LIKELY", [format!("{c} != NULL")]));
                            cx.w.assign(&target, &c);
                            if !same_desc {
                                cx.w.assign(&format!("{target}->hdr.u.h.aux"), "0");
                                cx.w.assign(&format!("{target}->hdr.desc"), desc_expr);
                            }
                            if !k0_unchanged {
                                if k0_kept {
                                    cx.w.stmt(&call(
                                        "em_drop_block",
                                        [slot(&target, 0, Repr::Ref)],
                                    ));
                                }
                                set_slot(&mut cx.w, &target, "0", &w0);
                            }
                            if !k1_unchanged {
                                if k1_kept {
                                    cx.w.stmt(&call(
                                        "em_drop_block",
                                        [slot(&target, 1, Repr::Ref)],
                                    ));
                                }
                                set_slot(&mut cx.w, &target, "1", &w1);
                            }
                            cx.w.else_begin();
                            cx.w.assign(&target, &call("em_alloc", [desc_expr, "2"]));
                            set_slot(&mut cx.w, &target, "0", &w0);
                            set_slot(&mut cx.w, &target, "1", &w1);
                            cx.w.end();
                            for e in prefix.iter().rev() {
                                let r = Self::operand_repr(f, e) == Repr::Ref;
                                let w = self.word(f, e);
                                let flag = if r { "true" } else { "false" };
                                let new = call("em_cons", [w, flag.to_owned(), var(d)]);
                                cx.w.assign(&var(d), &new);
                            }
                            return;
                        }
                    }
                    cx.w.assign(&var(d), &tail_str);
                    let w0 = self.word(f, last);
                    let new = call("em_cons_in", [var(cell), w0, flag.to_owned(), var(d)]);
                    cx.w.assign(&var(d), &new);
                    for e in prefix.iter().rev() {
                        let r = Self::operand_repr(f, e) == Repr::Ref;
                        let w = self.word(f, e);
                        let flag = if r { "true" } else { "false" };
                        let new = call("em_cons", [w, flag.to_owned(), var(d)]);
                        cx.w.assign(&var(d), &new);
                    }
                    return;
                }
                cx.w.assign(&var(d), &tail_str);
                for e in elems.iter().rev() {
                    let r = Self::operand_repr(f, e) == Repr::Ref;
                    let w = self.word(f, e);
                    let flag = if r { "true" } else { "false" };
                    let new = call("em_cons", [w, flag.to_owned(), var(d)]);
                    cx.w.assign(&var(d), &new);
                }
            }
            Value::ListIsEmpty(v) => Self::assign(cx, dst, &format!("({} == NULL)", var(*v))),
            Value::ListHead(v) => {
                if let Some(d) = dst {
                    match self.ct(f.vars[d].ty) {
                        CTy::Scalar(r) => {
                            cx.w.assign(&var(d), &slot(&var(*v), 0, r));
                        }
                        CTy::Agg(i) => {
                            let e = self.unboxed(i, &slot(&var(*v), 0, Repr::Ref));
                            cx.w.assign(&var(d), &e);
                        }
                    }
                }
            }
            Value::ListTail(v) => Self::assign(cx, dst, &slot(&var(*v), 1, Repr::Ref)),
            Value::FnRef(_) | Value::Closure(_) => {
                self.internal(format!("unconverted closure in {}", f.name));
            }
            Value::MakeClosure { function, captures } => {
                let fname = names::placeholder(ix(*function));
                if captures.is_empty() {
                    let n = self.static_closure_id(*function);
                    Self::assign(cx, dst, &format!("((em_ref)&em_k{n})"));
                    if let Some(d) = dst
                        && !cx.static_vars.contains_key(&d)
                    {
                        cx.static_vars
                            .insert(d, StaticWord::Ref(StaticRef::Closure(n)));
                        cx.static_trail.push(d);
                    }
                    return;
                }
                let args: Vec<Operand> = captures.iter().map(|&c| Operand::Var(c)).collect();
                let mut refs = vec![false];
                refs.extend(Self::refs_of(f, &args));
                let desc = self.desc(DescKey {
                    tag: 0,
                    enum_id: -1,
                    name: display_name(&self.m.functions[*function].name).to_owned(),
                    show: None,
                    refs,
                    value_size: 0,
                });
                self.alloc(
                    cx,
                    dst,
                    desc,
                    None,
                    Some(format!("(em_word){{.fn = (em_fnptr){fname}}}")),
                    &args,
                );
            }
            Value::EnvGet { env, index } => {
                if let Some(d) = dst {
                    match self.ct(f.vars[d].ty) {
                        CTy::Scalar(r) => {
                            cx.w.assign(&var(d), &slot(&var(*env), index + 1, r));
                        }
                        CTy::Agg(i) => {
                            let from = slot(&var(*env), index + 1, Repr::Ref);
                            let e = self.unboxed(i, &from);
                            cx.w.assign(&var(d), &e);
                        }
                    }
                }
            }
            Value::EvLookup { ev, effect } => {
                let e = call("em_ev_lookup", [var(*ev), ix(*effect).to_string()]);
                Self::assign(cx, dst, &e);
            }
            Value::EvExtend { base, bindings } => {
                let Some(d) = dst else {
                    self.internal(format!("evidence without a destination in {}", f.name));
                    return;
                };
                // The empty table is `NULL`, which `em_ev_new`, `em_ev_lookup`, `em_dup` and
                // `em_drop` accept, so passing it (to a function value whose R needs no table)
                // allocates nothing.
                if base.is_none() && bindings.is_empty() {
                    cx.w.assign(&var(d), "NULL");
                    return;
                }
                let base = base.map_or_else(|| "NULL".to_owned(), var);
                let n = bindings.len();
                cx.w.assign(&var(d), &call("em_ev_new", [base, n.to_string()]));
                for (i, (effect, h)) in bindings.iter().enumerate() {
                    cx.w.stmt(&call(
                        "em_ev_set",
                        [
                            var(d),
                            n.to_string(),
                            i.to_string(),
                            ix(*effect).to_string(),
                            var(*h),
                        ],
                    ));
                }
            }
            Value::Handler { name, ops, .. } => {
                let mut refs = vec![false];
                refs.extend(std::iter::repeat_n(true, ops.len()));
                let desc = self.desc(DescKey {
                    tag: 0,
                    enum_id: -1,
                    name: name.clone(),
                    show: None,
                    refs,
                    value_size: 0,
                });
                let args: Vec<Operand> = ops.iter().map(|&o| Operand::Var(o)).collect();
                self.alloc(cx, dst, desc, None, Some("(em_word){.i = 0}".into()), &args);
            }
            Value::Fiber { op, args, .. } => self.fiber(cx, dst, *op, args),
            Value::IsError { error, enum_id } => Self::assign(
                cx,
                dst,
                &call("em_is_error", [var(*error), ix(*enum_id).to_string()]),
            ),
            Value::AsError { error, .. } => Self::assign(cx, dst, &var(*error)),
            Value::Runtime { op, args } => {
                let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
                let e = match op {
                    RuntimeOp::ShowString => call("em_show_string", &a[..1]),
                    // The parts are a compound literal, so that one String is allocated for
                    // all of them (see `em_string_concat`); it lives until the end of the
                    // enclosing block, which is longer than the call.
                    RuntimeOp::Concat => call(
                        "em_string_concat",
                        [
                            format!("(const em_ref[]){{{}}}", a.join(", ")),
                            a.len().to_string(),
                        ],
                    ),
                    RuntimeOp::DebugPrint => call("em_debug_print", &a[..1]),
                    RuntimeOp::Defect => call("em_raise", &a[..1]),
                    RuntimeOp::DefectAt => call("em_raise_at", &a[..2]),
                    RuntimeOp::DefectTake => call("em_defect_take", [""; 0]),
                    RuntimeOp::DefectResume => call("em_defect_resume", &a[..1]),
                    RuntimeOp::Hold => call("em_hold", [""; 0]),
                    RuntimeOp::Unhold => call("em_unhold", [""; 0]),
                    RuntimeOp::Released => call("em_released", &a[..2]),
                    RuntimeOp::ReleaseFailed => call("em_release_failed", &a[..2]),
                    RuntimeOp::ReleaseRaised => call("em_release_raised", &a[..1]),
                    RuntimeOp::Release => unreachable!("releases end before the Heap IR"),
                    RuntimeOp::Point => call("em_point", [""; 0]),
                    RuntimeOp::ArrayOwn => call("em_array_own", &a[..1]),
                    RuntimeOp::ArrayNew => {
                        let desc = self.array_of(dst.map(|d| f.vars[d].ty));
                        let count = call("em_range_size", &a[..2]);
                        call("em_array_new", [count, desc])
                    }
                };
                Self::assign(cx, dst, &e);
            }
            Value::Coerce(v) => {
                let Some(d) = dst else { return };
                let (from, to) = (self.ct(f.vars[*v].ty), self.ct(f.vars[d].ty));
                if from == to {
                    cx.w.assign(&var(d), &var(*v));
                    return;
                }
                match (from, to) {
                    // A value held by value, boxed for `Any`: the box of the value inside the
                    // box of `Any`, whose descriptor owns slot 0 so dropping the `Any` releases
                    // it. The LIR reference counting treats this conversion as a view of the
                    // by-value source, whose drop the C backend does not emit; the per-conversion
                    // view slot holds the creation reference until this conversion runs again,
                    // its source ends, or the function returns.
                    (CTy::Agg(i), CTy::Scalar(Repr::Ref)) => {
                        let boxed = self.box_of(&var(*v), i);
                        let e = call("em_box_ref", [word_of(Repr::Ref, &boxed)]);
                        if let Some(slot) = cx.view_slot.take() {
                            let local = view_slot(slot);
                            cx.w.stmt(&call("em_drop", [local.clone()]));
                            cx.w.assign(&var(d), &e);
                            cx.w.assign(&local, &var(d));
                        } else {
                            cx.w.assign(&var(d), &e);
                        }
                    }
                    (CTy::Scalar(Repr::Ref), CTy::Agg(i)) => {
                        let e = self.unboxed(i, &slot(&var(*v), 0, Repr::Ref));
                        cx.w.assign(&var(d), &e);
                    }
                    (CTy::Scalar(a), CTy::Scalar(b)) => {
                        let e = if b == Repr::Ref {
                            call("em_box", [word_of(a, &var(*v))])
                        } else {
                            slot(&var(*v), 0, b)
                        };
                        cx.w.assign(&var(d), &e);
                    }
                    _ => self.internal(format!("a conversion from a value in {}", f.name)),
                }
            }
        }
    }
}
