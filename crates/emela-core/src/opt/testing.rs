//! Hand-built IR for the unit tests of the passes over arrays: a record around an array of Float,
//! as a vector of a library has it, and the shapes the array laws leave.

use crate::build::*;
use crate::intrinsics::Builtin;
use crate::ir::*;
use crate::opt::RuleStats;
use crate::opt::elementwise::Context;

/// A module with `type Vector(values: Array[Float])`, and builders for the expressions over it.
pub(in crate::opt) struct Arrays {
    pub m: Module,
    pub vector: CtorRef,
}

impl Arrays {
    pub fn new() -> Self {
        let mut m = Module::new();
        let floats = m.intern(Type::Array(TypeId::FLOAT));
        let enum_id = m.add_enum(EnumDef {
            name: "Vector".to_owned(),
            params: 0,
            variants: vec![VariantDef::named("Vector", vec![("values", floats)])],
            error: false,
            external: false,
        });
        let vector = CtorRef {
            enum_id,
            variant: 0,
        };
        Arrays { m, vector }
    }

    /// The type `Array[Float]`.
    pub fn floats(&mut self) -> TypeId {
        self.m.intern(Type::Array(TypeId::FLOAT))
    }

    /// The type `Vector`.
    pub fn vector_type(&mut self) -> TypeId {
        self.m.enum_type(self.vector.enum_id, Vec::new())
    }

    /// A local of type `Array[Float]`.
    pub fn array(&mut self, name: &str) -> Local {
        let ty = self.floats();
        self.m.local(name, ty)
    }

    /// A local of type `Vector`.
    pub fn record(&mut self, name: &str) -> Local {
        let ty = self.vector_type();
        self.m.local(name, ty)
    }

    /// A local of type Int.
    pub fn int(&mut self, name: &str) -> Local {
        self.m.local(name, TypeId::INT)
    }

    /// A local of type Float.
    pub fn number(&mut self, name: &str) -> Local {
        self.m.local(name, TypeId::FLOAT)
    }

    /// `let _ = value; body`, for a value of type `()`.
    pub fn then(&mut self, value: Expr, body: Expr) -> Expr {
        let unit = self.m.local("_", TypeId::UNIT);
        let_(unit, value, body)
    }

    /// `Vector(values: values)`.
    pub fn make(&self, values: Expr) -> Expr {
        ctor(self.vector, vec![values])
    }

    /// `v.values`.
    pub fn values(&self, v: Local) -> Expr {
        field(var(v), self.vector, 0)
    }

    /// `Array.size(a)`.
    pub fn size(&self, a: Expr) -> Expr {
        builtin_ty(Builtin::ArraySize, vec![TypeId::FLOAT], vec![a])
    }

    /// `ArrayLoadUnchecked(a, i)`.
    pub fn load(&self, a: Local, i: Local) -> Expr {
        builtin_ty(
            Builtin::ArrayLoadUnchecked,
            vec![TypeId::FLOAT],
            vec![var(a), var(i)],
        )
    }

    /// `(i >= 0) && (i < Array.size(a))`.
    pub fn test(&self, a: Local, i: Local) -> Expr {
        bin(
            BinOp::And,
            OpTy::Bool,
            bin(BinOp::Ge, OpTy::Int, var(i), int(0)),
            bin(BinOp::Lt, OpTy::Int, var(i), self.size(var(a))),
        )
    }

    /// `match Array.get(a, i) { Some(x) -> x; None -> panic(…) }`, as `array_get_match` leaves it.
    pub fn get(&mut self, a: Local, i: Local) -> Expr {
        let x = self.number("x");
        if_(
            self.test(a, i),
            let_(x, self.load(a, i), var(x)),
            panic("an index is out of range"),
        )
    }

    /// `ArrayMapRange(lo, hi, |i| body)` of Float elements.
    pub fn map_range(&mut self, lo: Expr, hi: Expr, i: Local, body: Expr) -> Expr {
        let f = self.m.func(FnType::pure(vec![TypeId::INT], TypeId::FLOAT));
        builtin_ty(
            Builtin::ArrayMapRange,
            vec![TypeId::FLOAT, f],
            vec![lo, hi, lambda(vec![i], f, body)],
        )
    }

    /// `Array.set(a, i, x)`.
    pub fn set(&self, a: Expr, i: Expr, x: Expr) -> Expr {
        builtin_ty(Builtin::ArraySet, vec![TypeId::FLOAT], vec![a, i, x])
    }

    /// Makes `body` the body of a function of `params` that returns `ret`.
    pub fn define(&mut self, name: &str, params: Vec<Local>, ret: TypeId, body: Expr) -> FnId {
        let f = self.m.declare(name, true);
        self.m.define(f, params, ret, body);
        f
    }

    /// Makes `body` the body of a function `f` of `params` and runs `pass` on it, twice: the second
    /// run must change nothing. The result must be well formed. Returns the first run's counters
    /// and the body.
    pub fn run(
        &mut self,
        params: Vec<Local>,
        ret: TypeId,
        body: Expr,
        pass: impl Fn(&mut Module, &mut Context, &mut Expr) -> RuleStats,
    ) -> (RuleStats, Expr) {
        let f = self.define("f", params, ret, body);
        let mut body = std::mem::replace(&mut self.m.functions[f].body, unit());
        let mut cx = Context::new(&self.m);
        let stats = pass(&mut self.m, &mut cx, &mut body);
        verify_body(&self.m, f, &body).expect("the pass made ill-formed IR");
        let once = body.clone();
        let again = pass(&mut self.m, &mut cx, &mut body);
        assert_eq!(again.applied, 0, "a second run changed something");
        assert_eq!(body, once, "a second run changed the body");
        (stats, body)
    }
}

/// `a + b` on Float.
pub(in crate::opt) fn add(a: Expr, b: Expr) -> Expr {
    bin(BinOp::Add, OpTy::Float, a, b)
}

pub(in crate::opt) fn panic(message: &str) -> Expr {
    builtin(Builtin::Panic, vec![string(message)])
}

/// `a == b` on Int.
pub(in crate::opt) fn eq(a: Expr, b: Expr) -> Expr {
    bin(BinOp::Eq, OpTy::Int, a, b)
}

/// `a != b` on Int.
pub(in crate::opt) fn ne(a: Expr, b: Expr) -> Expr {
    bin(BinOp::Ne, OpTy::Int, a, b)
}

/// `if test { () } else { panic("sizes differ") }`.
pub(in crate::opt) fn require(test: Expr) -> Expr {
    if_(test, unit(), panic("sizes differ"))
}
