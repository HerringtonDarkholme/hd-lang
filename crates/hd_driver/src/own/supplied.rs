//! The bodies the compiler supplies that the driver's own passes read: a
//! generated traversal of `Structure` with its handle factories, and a
//! method of std's remote `Stub`. The optimizer's stage writes them
//! (`pkg.program.written`), one job a family, kept for the program.

use std::sync::Arc;

use hd_base::{DefId, HashMap, NotImplemented, PathId, Stage, StageResult};
use hd_intern::PathKind;
use hd_tir::ir::Body;
use hd_types::Ty;

use super::super::opt_stage::{Made, WRITE};
use super::super::{Env, SuppliedFamily, lock};

/// What a hidden method that the generator wrote holds, which its name alone
/// says (`pkg.structure.methods.generated_body`): no program writes one, so
/// a `Structure` written by hand is never taken for a generated one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeneratedBody {
    Build,
    Describe,
    Facts,
    Walk,
    /// The handle of a variant, or of a member of one.
    Handle,
    /// The directory of the variants, or of the members of one.
    Directory,
}

impl Env<'_> {
    /// What the hidden method `def` holds; `None` for any other item.
    pub(crate) fn generated_body(&self, def: DefId) -> Option<GeneratedBody> {
        let paths = &self.run.paths;
        let name = paths.segment(PathId::from_raw(def.raw()));
        let mut words = name.strip_prefix("structure ")?.split(' ');
        Some(match words.next()? {
            "build" => GeneratedBody::Build,
            "describe" => GeneratedBody::Describe,
            "facts" => GeneratedBody::Facts,
            "walk" => GeneratedBody::Walk,
            "handle" => GeneratedBody::Handle,
            "choices" | "members" => GeneratedBody::Directory,
            _ => return None,
        })
    }

    pub(crate) fn generated_structure_walk(&self, def: DefId) -> bool {
        self.generated_body(def) == Some(GeneratedBody::Walk)
    }

    pub(crate) fn generated_structure_build(&self, def: DefId) -> bool {
        self.generated_body(def) == Some(GeneratedBody::Build)
    }

    pub(crate) fn facts_factory(&self, def: DefId) -> bool {
        self.generated_body(def) == Some(GeneratedBody::Facts)
    }

    /// The method of `Structure` whose family holds the supplied `method`:
    /// itself, or one that calls that factory of the tuples'.
    fn supplied_root(&self, method: DefId) -> Option<DefId> {
        let names = self.run.names();
        let st = self.run.known.structure;
        let parent = names.paths.parent(PathId::from_raw(method.raw())).raw();
        if parent == st.raw() {
            return Some(method);
        }
        if parent != names.member(st, PathKind::Hidden, "structure tuple").raw() {
            return None;
        }
        let root = match self.generated_body(method)? {
            GeneratedBody::Handle => "walk",
            GeneratedBody::Directory => "build",
            _ => return None,
        };
        Some(names.member(st, PathKind::Member, root))
    }

    /// The family that `method` at `self_ty` belongs to, written once; both
    /// specialization and collection read it. Its index makes a factory
    /// found directly independent of the call that specialization removed.
    pub(crate) fn raw_supplied_family(
        &self,
        method: DefId,
        self_ty: Ty,
    ) -> StageResult<Option<Arc<SuppliedFamily>>> {
        let known = lock(&self.p.supplied_families)
            .get(&(method, self_ty))
            .cloned();
        if let Some(result) = known.as_ref().and_then(|cell| cell.get()) {
            return result.clone();
        }
        let names = self.run.names();
        let owner = names.paths.parent(PathId::from_raw(method.raw()));
        let owner = DefId::from_raw(owner.raw());
        let (root, stub) = if self.stub_answers(owner, self_ty) {
            (method, Some(owner))
        } else if let Some(root) = self.supplied_root(method) {
            (root, None)
        } else {
            return Ok(None);
        };
        let cell = {
            let mut families = lock(&self.p.supplied_families);
            let cell = families.entry((root, self_ty)).or_default().clone();
            families.insert((method, self_ty), cell.clone());
            cell
        };
        cell.get_or_init(|| self.written_family(root, self_ty, stub))
            .clone()
    }

    /// One job of the stage: the family of `method` at `self_ty`, a method of
    /// `Structure`, or of the remote trait `stub`.
    fn written_family(
        &self,
        method: DefId,
        self_ty: Ty,
        stub: Option<DefId>,
    ) -> StageResult<Option<Arc<SuppliedFamily>>> {
        let failed = |why: &str| {
            let name = self.run.names().path(method);
            NotImplemented::bug(
                Stage::Collect,
                format!("the `opt` stage did not write {name}: {why}"),
            )
        };
        let mut asked = Ok(());
        let made = self.talk(
            |w| {
                w.u8(WRITE);
                let mut tables = self.blank(w);
                let row = tables.def(method);
                let ty = tables.ty(self_ty).map_err(|e| e.to_string());
                let of = stub.map_or(hd_tir::ir::NONE, |t| tables.def(t));
                w.tell(tables.finish());
                w.u32(row);
                w.u32(ty?);
                w.u32(of);
                Ok(())
            },
            // It asks of declarations alone, so an answer starts no job.
            &mut |request, notes, told| {
                if !request.starts_with("record ") {
                    asked = Err(failed("it asked of more than declarations"));
                }
                self.noted_answer(request, notes, told)
            },
            |r, told| {
                if r.u8() == 0 {
                    return Some(None);
                }
                let (pool, paths, syms) = self.tables();
                let mut bodies = Vec::new();
                for _ in 0..r.count() {
                    bodies.push(hd_tir::wire::read_told_body(r, pool, paths, syms, told)?);
                }
                let t = self.read_told(r, told)?;
                let mut returns = Vec::new();
                for _ in 1..bodies.len() {
                    returns.push((t.def(r.u32())?, t.ty(r.u32())?));
                }
                Some(Some((bodies, returns)))
            },
        );
        asked?;
        let made = match made {
            Ok(Made::Done(made)) => made,
            Ok(Made::Refused(why)) | Err(why) => return Err(failed(&why)),
        };
        let Some((bodies, returns)) = made else {
            return Ok(None);
        };
        lock(&self.p.supplied_rets)
            .extend((returns.into_iter()).map(|(def, ty)| (def, self.low(ty))));
        let first = bodies.first().ok_or_else(|| failed("it gave no body"))?;
        // Hash the traversal once. Serializing the full target type in every
        // individual factory would multiply work for wide tuples.
        let (pool, paths, syms) = self.tables();
        let bytes = hd_tir::wire::write_body(first, pool, paths, syms)?;
        let index: HashMap<_, _> = (bodies.iter().enumerate())
            .map(|(at, body): (usize, &Body)| (body.item, at))
            .collect();
        Ok(Some(Arc::new(SuppliedFamily {
            hash: hd_tir::wire::tir_hash(&bytes),
            inlineable: hd_opt::inline::bounded_inline_metadata(first).is_some(),
            index,
            bodies,
        })))
    }
}
