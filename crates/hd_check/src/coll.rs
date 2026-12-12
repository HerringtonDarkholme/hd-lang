//! Fresh values and writable places: whether a value is one an
//! expression made itself, and whether a place may be written
//! (`types.coll.writable`), judged without reporting.

use hd_base::LocalId;
use hd_tir::ir::{IntrinsicOp, Ref, Tag};

use crate::access::Projection;
use crate::body::Ck;

impl Ck<'_, '_> {
    /// Whether `r` is a value the expression made itself, which no place
    /// holds: a literal, a constructor, a call's result, a copy.
    pub(crate) fn is_fresh(&mut self, r: Ref) -> bool {
        let Some(i) = r.as_inst() else {
            return true;
        };
        let (tag, data) = {
            let body = self.b.body_mut();
            (body.tags[i.0 as usize], body.data[i.0 as usize])
        };
        match tag {
            Tag::NewStruct | Tag::CopyStruct | Tag::NewVariant => true,
            Tag::NewTuple | Tag::Closure | Tag::Prim => true,
            Tag::Call | Tag::DefaultCall => true,
            Tag::CallValue | Tag::Ref | Tag::RefDyn | Tag::RefIdentity => true,
            Tag::Intrinsic => IntrinsicOp::from_u32(data[0]) == Some(IntrinsicOp::Item),
            // A row adapter allocates its own closure environment.
            Tag::Coerce if self.b.body().row_adaptation(i.0 as usize).is_some() => true,
            Tag::Coerce => self.is_fresh(Ref(data[0])),
            _ => false,
        }
    }

    /// Whether top-level binding `def` is a `let mut` binding, of this
    /// module's init or an earlier one.
    fn global_mutable(&self, def: hd_base::DefId) -> bool {
        self.cx.init.borrow().global_mutable(&self.cx.names, def)
    }

    /// Whether the value `br` reads a place a change may write through
    /// (`types.coll.writable`), judged without reporting: a `let mut`
    /// local or `mut` parameter, a writable top-level binding, a value
    /// read through `&mut`, an element of a writable list or a value of a
    /// writable map, or a struct field of any of these.
    pub(crate) fn place_writable_quiet(&mut self, br: Ref) -> bool {
        let mut cur = br;
        for _ in 0..64 {
            let Some(i) = cur.as_inst() else {
                return false;
            };
            let ct = self.b.ty_of(cur);
            let (tag, data) = {
                let body = self.b.body_mut();
                (body.tags[i.0 as usize], body.data[i.0 as usize])
            };
            if let Some(Projection::Field(inner)) = self.projection(cur) {
                let it = self.b.ty_of(inner);
                // A struct field or a tuple element is part of its
                // value's place; another value's struct field is writable
                // when that value is read through `&mut`.
                if !self.is_value_record_ty(it) {
                    return self.is_struct_ty(ct)
                        && self.read_through(inner).is_some_and(|(_, m, _)| m);
                }
                cur = inner;
                continue;
            }
            if let Some((list, _)) = self.element_of(cur) {
                cur = list;
                continue;
            }
            match tag {
                Tag::Coerce if self.b.body().row_adaptation(i.0 as usize).is_none() => {
                    cur = Ref(data[0]);
                }
                Tag::Read if let Some(l) = self.b.body_mut().local_read(i.0 as usize) => {
                    return self.mut_locals.contains(l);
                }
                Tag::Read if let Some(def) = self.b.body_mut().global_read(i.0 as usize) => {
                    return self.global_mutable(def);
                }
                Tag::Read => {
                    return self.read_through(cur).is_some_and(|(_, m, _)| m);
                }
                _ => return false,
            }
        }
        false
    }

    /// The read a place `r` starts at, through field and element steps,
    /// plain coercions and an intrinsic's first operand. Each step goes to
    /// an operand, which comes before its user, so the walk ends.
    fn place_root(&mut self, r: Ref) -> Option<Ref> {
        let mut cur = r;
        loop {
            let i = cur.as_inst()?;
            let (tag, data) = {
                let body = self.b.body_mut();
                (body.tags[i.0 as usize], body.data[i.0 as usize])
            };
            if let Some(Projection::Field(base)) = self.projection(cur) {
                cur = base;
                continue;
            }
            if let Some((list, _)) = self.element_of(cur) {
                cur = list;
                continue;
            }
            match tag {
                Tag::Coerce if self.b.body().row_adaptation(i.0 as usize).is_none() => {
                    cur = Ref(data[0]);
                }
                Tag::Intrinsic => cur = Ref(*self.b.body_mut().record(data[1]).first()?),
                Tag::Read => return Some(cur),
                _ => return None,
            }
        }
    }

    /// The local a place `r` starts at, when it starts at one: the binding
    /// a fix-it makes writable.
    pub(crate) fn place_root_local(&mut self, r: Ref) -> Option<LocalId> {
        let root = self.place_root(r)?.as_inst()?;
        self.b.body_mut().local_read(root.0 as usize)
    }
}
