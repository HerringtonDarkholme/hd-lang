//! Which atomic instruction is which operation on how many bytes.

use wasmparser::{MemArg, Operator};

use crate::types::ValType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Load,
    Store,
    Add,
    Sub,
    And,
    Or,
    Xor,
    Swap,
    /// Compare and exchange.
    Exchange,
}

const OPS: [Op; 9] = [
    Op::Load,
    Op::Store,
    Op::Add,
    Op::Sub,
    Op::And,
    Op::Or,
    Op::Xor,
    Op::Swap,
    Op::Exchange,
];

impl Op {
    /// The operation and the bytes as code passes them to
    /// [`crate::builtin`]'s function.
    pub fn kind(self, bytes: u8) -> i64 {
        i64::from(self as u8) << 8 | i64::from(bytes)
    }

    pub fn from_kind(kind: u64) -> Option<(Op, u64)> {
        let op = OPS.get(usize::try_from(kind >> 8).ok()?)?;
        Some((*op, kind & 0xFF))
    }
}

pub fn operator(operator: &Operator<'_>) -> Option<(MemArg, ValType, Op, u8)> {
    use Operator as O;
    use ValType::{I32, I64};
    macro_rules! table {
        ($($name:ident $ty:ident $op:ident $bytes:literal)*) => {
            match operator {
                $(O::$name { memarg } => (*memarg, $ty, Op::$op, $bytes),)*
                _ => return None,
            }
        };
    }
    Some(table! {
        I32AtomicLoad I32 Load 4
        I32AtomicLoad8U I32 Load 1
        I32AtomicLoad16U I32 Load 2
        I64AtomicLoad I64 Load 8
        I64AtomicLoad8U I64 Load 1
        I64AtomicLoad16U I64 Load 2
        I64AtomicLoad32U I64 Load 4
        I32AtomicStore I32 Store 4
        I32AtomicStore8 I32 Store 1
        I32AtomicStore16 I32 Store 2
        I64AtomicStore I64 Store 8
        I64AtomicStore8 I64 Store 1
        I64AtomicStore16 I64 Store 2
        I64AtomicStore32 I64 Store 4
        I32AtomicRmwAdd I32 Add 4
        I32AtomicRmw8AddU I32 Add 1
        I32AtomicRmw16AddU I32 Add 2
        I64AtomicRmwAdd I64 Add 8
        I64AtomicRmw8AddU I64 Add 1
        I64AtomicRmw16AddU I64 Add 2
        I64AtomicRmw32AddU I64 Add 4
        I32AtomicRmwSub I32 Sub 4
        I32AtomicRmw8SubU I32 Sub 1
        I32AtomicRmw16SubU I32 Sub 2
        I64AtomicRmwSub I64 Sub 8
        I64AtomicRmw8SubU I64 Sub 1
        I64AtomicRmw16SubU I64 Sub 2
        I64AtomicRmw32SubU I64 Sub 4
        I32AtomicRmwAnd I32 And 4
        I32AtomicRmw8AndU I32 And 1
        I32AtomicRmw16AndU I32 And 2
        I64AtomicRmwAnd I64 And 8
        I64AtomicRmw8AndU I64 And 1
        I64AtomicRmw16AndU I64 And 2
        I64AtomicRmw32AndU I64 And 4
        I32AtomicRmwOr I32 Or 4
        I32AtomicRmw8OrU I32 Or 1
        I32AtomicRmw16OrU I32 Or 2
        I64AtomicRmwOr I64 Or 8
        I64AtomicRmw8OrU I64 Or 1
        I64AtomicRmw16OrU I64 Or 2
        I64AtomicRmw32OrU I64 Or 4
        I32AtomicRmwXor I32 Xor 4
        I32AtomicRmw8XorU I32 Xor 1
        I32AtomicRmw16XorU I32 Xor 2
        I64AtomicRmwXor I64 Xor 8
        I64AtomicRmw8XorU I64 Xor 1
        I64AtomicRmw16XorU I64 Xor 2
        I64AtomicRmw32XorU I64 Xor 4
        I32AtomicRmwXchg I32 Swap 4
        I32AtomicRmw8XchgU I32 Swap 1
        I32AtomicRmw16XchgU I32 Swap 2
        I64AtomicRmwXchg I64 Swap 8
        I64AtomicRmw8XchgU I64 Swap 1
        I64AtomicRmw16XchgU I64 Swap 2
        I64AtomicRmw32XchgU I64 Swap 4
        I32AtomicRmwCmpxchg I32 Exchange 4
        I32AtomicRmw8CmpxchgU I32 Exchange 1
        I32AtomicRmw16CmpxchgU I32 Exchange 2
        I64AtomicRmwCmpxchg I64 Exchange 8
        I64AtomicRmw8CmpxchgU I64 Exchange 1
        I64AtomicRmw16CmpxchgU I64 Exchange 2
        I64AtomicRmw32CmpxchgU I64 Exchange 4
    })
}
