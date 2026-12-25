//! The open drop of a cell's content, for the release shim of the cell's
//! layout (`hd_layout::shims`). The ownership stage elaborates a body's own
//! drops (`selfhost/src/own/elaborate.hd`); a cell's flags are slots of its
//! layout, which every body that shares the cell reads.

use hd_base::NodeIdx;
use hd_types::Ty;

use crate::ir::{Body, IntrinsicOp, NONE, Ref, Tag, place, u32_of};

/// The parts of a type the open drop descends into
/// ([`super::OwnCx::drop_parts`]).
pub(crate) type Parts<'a> = dyn Fn(Ty, Option<u32>, &mut Vec<Ty>) -> bool + 'a;

/// The rows being written, for the cell at parameter local `x`.
struct Shim<'a> {
    b: &'a mut Body,
    x: u32,
    parts: &'a Parts<'a>,
    /// Whether a cell's node of a type has drop slots under it
    /// ([`super::OwnCx::counted`]): one with no counted or local reference
    /// and no hook is one slot, as `hd_wasm`'s cell layout lays it out.
    opens: &'a dyn Fn(Ty) -> bool,
}

impl Shim<'_> {
    fn row(&mut self, tag: Tag, data: [u32; 2], ty: Ty) -> u32 {
        let b = &mut *self.b;
        b.tags.push(tag);
        b.data.push(data);
        b.ty.push(ty);
        b.syn.push(NodeIdx::NONE);
        if !b.anchors.is_empty() {
            b.anchors.push(NONE);
        }
        u32_of(b.len() - 1)
    }

    fn block(&mut self, list: &[u32]) -> u32 {
        let list = self.b.push_record(list);
        self.row(Tag::Block, [list, NONE], Ty::VOID)
    }

    /// The parts the open drop descends into, as their steps and type: a
    /// struct's or tuple's fields, or each variant's payload fields.
    fn children(&self, ty: Ty) -> Vec<(Vec<u32>, Ty)> {
        let (mut fields, mut out) = (Vec::new(), Vec::new());
        if (self.parts)(ty, None, &mut fields) {
            out.extend(
                (0u32..)
                    .zip(fields)
                    .map(|(f, t)| (vec![place::PROJ_FIELD | f], t)),
            );
            return out;
        }
        for v in 0u32.. {
            if !(self.parts)(ty, Some(v), &mut fields) {
                break;
            }
            let variant = |(f, t)| (vec![place::PROJ_VARIANT | v, place::PROJ_FIELD | f], t);
            out.extend((0u32..).zip(fields.drain(..)).map(variant));
        }
        out
    }

    /// The open drop of the place at `steps`, of type `ty`, whose drop
    /// slots say, per node, whether it and all under it are whole
    /// ([`IntrinsicOp::CellFlag`]).
    fn open(&mut self, steps: &mut Vec<u32>, ty: Ty) -> Vec<u32> {
        let mut path = vec![place::ROOT_LOCAL, self.x];
        path.extend(&*steps);
        let word = self.b.push_record(&path);
        self.b.consts.push((Ty::I32, u64::from(word)));
        let args = self
            .b
            .push_record(&[Ref::konst(u32_of(self.b.consts.len() - 1)).0]);
        let whole = self.row(
            Tag::Intrinsic,
            [IntrinsicOp::CellFlag as u32, args],
            Ty::BOOL,
        );
        let leaf = self.row(Tag::Drop, [word, super::reason::LAST_USE], Ty::VOID);
        let mut parts = Vec::new();
        if (self.opens)(ty) {
            for (step, t) in self.children(ty) {
                let n = steps.len();
                steps.extend(step);
                parts.extend(self.open(steps, t));
                steps.truncate(n);
            }
        }
        let then = self.block(&[leaf]);
        let other = if parts.is_empty() {
            NONE
        } else {
            self.block(&parts)
        };
        let arms = self.b.push_record(&[then, other]);
        vec![whole, self.row(Tag::If, [whole, arms], Ty::VOID)]
    }
}

/// The root block of a cell's release, in `b`, whose parameter local `x`
/// is the address of a `ty` with its drop slots after it: the open drop of
/// `*x` over them (`hd_layout::shims`, [`IntrinsicOp::CellFlag`]).
pub fn cell_drop(b: &mut Body, x: u32, ty: Ty, parts: &Parts, opens: &dyn Fn(Ty) -> bool) -> u32 {
    let mut shim = Shim { b, x, parts, opens };
    let list = shim.open(&mut vec![place::PROJ_DEREF], ty);
    shim.block(&list)
}
