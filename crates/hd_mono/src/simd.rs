//! The reference body of a `std.simd` operation on float lanes (SIMD.md,
//! stage 8 lowers them): its `Vector` or lane-wise `Prim` stays the call
//! of the declaration it came from. Collection follows that call where it
//! scans the operation, and `simd_legalize` writes it. Cost: one type test
//! per vector operation, and a table row.

use hd_base::DefId;
use hd_tir::ir::{PrimOp, Tag, VecOp};
use hd_types::{AdtId, InternPool, Prim, Ty, TyData, TyList};

use crate::ProgramEnv;

const SIMD: &str = "impl[T < Lane, N < const usize] Simd[T, N]";
const MASK: &str = "impl[T < Lane, N < const usize] Mask[T, N]";
const COMPARES: [&str; 8] = [
    "simd_eq", "simd_ne", "simd_lt", "simd_le", "simd_gt", "simd_ge", "simd_min", "simd_max",
];

/// Instruction `tag` with operation word `word`, operand types `args` and
/// result type `ret`: the reference item and its type arguments when a
/// `Simd` among them has float lanes.
#[must_use]
pub fn float_reference(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    (tag, word): (Tag, u32),
    args: &[Ty],
    ret: Ty,
) -> Option<(DefId, TyList)> {
    let lanes = |t: Ty| match pool.get(t) {
        TyData::Adt(AdtId::Declared(d), xs) if env.vector(d).is_some() => {
            Some((d, pool.list_items(xs).to_vec()))
        }
        _ => None,
    };
    let float = |t: Ty| {
        lanes(t).is_some_and(|(d, xs)| {
            env.vector(d) == Some(crate::layout::Vector::Simd)
                && matches!(
                    xs.first().map(|&l| pool.get(l)),
                    Some(TyData::Prim(Prim::F32 | Prim::F64))
                )
        })
    };
    if !args.iter().chain([&ret]).any(|&t| float(t)) {
        return None;
    }
    let simd = |m: &'static str| (SIMD.to_owned(), m);
    let op =
        |bound: &str, tr: &str| format!("impl[T < {bound}, N < const usize] {tr} for Simd[T, N]");
    let (owner, member) = match (tag, word) {
        // A `Vector`'s member is its key's; a constant has no body.
        (Tag::Vector, _) => match VecOp::from_u32(word)? {
            VecOp::Const | VecOp::Piece | VecOp::Join => return None,
            v => simd(v.key().trim_start_matches("simd_")),
        },
        (Tag::Prim, _) => match PrimOp::from_u32(word)? {
            PrimOp::Add => (op("Lane", "Add"), "add"),
            PrimOp::Sub => (op("Lane", "Sub"), "sub"),
            PrimOp::Mul => (op("Lane", "Mul"), "mul"),
            PrimOp::Div => (op("Lane", "Div"), "div"),
            PrimOp::Neg => (op("SignedLane", "Neg"), "neg"),
            PrimOp::Conv => simd("cast"),
            PrimOp::Select => (MASK.to_owned(), "select"),
            // The compares and `simd_min`, `simd_max`: method and key alike.
            p => simd(
                COMPARES
                    .into_iter()
                    .find(|k| PrimOp::from_simd_key(k) == Some(p))?,
            ),
        },
        _ => return None,
    };
    let from_ret = matches!(member, "splat" | "load");
    let receiver = if from_ret { ret } else { *args.first()? };
    let (_, mut targs) = lanes(receiver)?;
    // `cast[U]` and `bitcast[U, M]` take the result's lane, and count.
    if member == "cast" {
        targs.extend(lanes(ret)?.1.first());
    } else if member == "bitcast" {
        targs.extend(lanes(ret)?.1);
    }
    Some((env.simd_item(&owner, member)?, pool.list(&targs)))
}
