//! Language intrinsic operation metadata shared by the front end and backends.

// The language's compiler-supplied operations, decoded at their declaration.
// rustc likewise carries IntrinsicDef through metadata to code generation.
macro_rules! builtin_ops {
    ($($op:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum BuiltinOp { $($op),+ }

        impl BuiltinOp {
            // cost: one fixed match at the declaration; no path decoding at uses.
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$op),)+ _ => None }
            }
            pub fn from_byte(code: u8) -> Option<Self> {
                const ALL: &[BuiltinOp] = &[$(BuiltinOp::$op),+];
                ALL.get(usize::from(code)).copied()
            }
        }
    };
}

builtin_ops! {
    Add => "add", Sub => "sub", Mul => "mul", Div => "div", Rem => "rem",
    Neg => "neg", BitAnd => "bit_and", BitOr => "bit_or", BitXor => "bit_xor",
    Not => "not", Shl => "shl", Shr => "shr", Eq => "eq", Cmp => "cmp",
    PartialCmp => "partial_cmp", Abs => "abs", Trunc => "trunc", Floor => "floor",
    Ceil => "ceil", RoundTiesEven => "round_ties_even", Sqrt => "sqrt",
    Copysign => "copysign", RuntimeType => "runtime_type",
}
