//! What builds a body in Rust: tests. The compiler's bodies are made by its
//! stages (`pkg.tir.builder`).

use hd_base::{DefId, LocalId, NodeIdx, Range32, Symbol};
use hd_types::Ty;

#[cfg(test)]
use super::Coercion;
use super::{Body, BodyKind, Callee, NONE, Place, PlaceRoot, Providers, ReadMode, Ref, Tag, place};

#[derive(Clone, Copy, Debug)]
pub struct BlockMark(u32);

/// A body as it is built. Instructions are appended to the
/// columns; the open block's list lives on a scratch stack until it closes.
pub struct TirBuilder {
    body: Body,
    scratch: Vec<u32>,
    open: Vec<u32>,
}

impl TirBuilder {
    #[must_use]
    pub fn new(item: DefId, kind: BodyKind) -> Self {
        let mut body = Body::new(item, kind);
        body.sub_root.push(NONE);
        body.sub_params.push(Range32::default());
        body.sub_flags.push(0);
        Self {
            body,
            scratch: vec![],
            open: vec![],
        }
    }

    fn record(&mut self, words: &[u32]) -> u32 {
        let at = u32::try_from(self.body.extra.len()).expect("extra");
        self.body
            .extra
            .push(u32::try_from(words.len()).expect("record"));
        self.body.extra.extend_from_slice(words);
        at
    }

    fn push(&mut self, tag: Tag, a: u32, b: u32, ty: Ty, syn: NodeIdx) -> Ref {
        let i = u32::try_from(self.body.tags.len()).expect("insts");
        self.body.tags.push(tag);
        self.body.data.push([a, b]);
        self.body.ty.push(ty);
        self.body.syn.push(syn);
        if !self.open.is_empty() {
            self.scratch.push(i);
        }
        Ref(i)
    }

    /// The common argument/footer record of a call.
    pub fn call_args_record(&mut self, args: &[Ref], prov: Providers) -> u32 {
        let mut words = Self::refs(args);
        words.extend(match prov {
            Providers::None => [0, 0, 0],
            Providers::Pairs(r) => [1, r.start, r.len],
            Providers::Context(c) => [2, c.0, 0],
        });
        self.record(&words)
    }

    /// The place word of `p` ([`place`]): a bare local as itself, any
    /// other place as a new record. Instructions over one place may share
    /// the word.
    pub fn place(&mut self, p: &Place) -> u32 {
        if let (PlaceRoot::Local(l), []) = (p.root, p.proj.as_slice()) {
            assert!(l.raw() & place::BARE_LOCAL == 0, "local out of range");
            return l.raw() | place::BARE_LOCAL;
        }
        let words = p.words().unwrap_or_default();
        self.record(&words)
    }

    /// The body so far, to change in place.
    pub fn body_mut(&mut self) -> &mut Body {
        &mut self.body
    }

    /// A constant of the body's own column.
    pub fn const_value(&mut self, ty: Ty, bits: u64) -> Ref {
        let i = u32::try_from(self.body.consts.len()).expect("consts");
        self.body.consts.push((ty, bits));
        Ref::konst(i)
    }

    fn refs(rs: &[Ref]) -> Vec<u32> {
        rs.iter().map(|r| r.0).collect()
    }

    /// End of the body: the root block's instruction. The stages verify what
    /// they make (`pkg.tir.verify`); no one verifies this.
    #[must_use]
    pub fn finish(mut self, root: Ref) -> Body {
        self.body.sub_root[0] = root.0;
        self.body
    }
}

impl TirBuilder {
    pub fn local(&mut self, ty: Ty, name: Symbol, flags: u16, syn: NodeIdx) -> LocalId {
        let l = LocalId::from_raw(u32::try_from(self.body.local_ty.len()).expect("locals"));
        self.body.local_ty.push(ty);
        self.body.local_name.push(name);
        self.body.local_syn.push(syn);
        self.body.local_flags.push(flags);
        l
    }
    /// `Read mode [$l]`. Every read names its mark (invariant 26): the
    /// checker's own reads are `use` until it marks them, and any other
    /// body's say what the read does.
    pub fn get(&mut self, l: LocalId, mode: ReadMode, ty: Ty, syn: NodeIdx) -> Ref {
        let word = self.place(&Place::local(l));
        self.push(Tag::Read, word, mode as u32, ty, syn)
    }
    pub fn set(&mut self, l: LocalId, v: Ref, syn: NodeIdx) {
        let word = self.place(&Place::local(l));
        self.push(Tag::Store, word, v.0, Ty::VOID, syn);
    }
    pub fn prim(&mut self, op: u32, args: &[Ref], ty: Ty, syn: NodeIdx) -> Ref {
        let r = self.record(&Self::refs(args));
        self.push(Tag::Prim, op, r, ty, syn)
    }

    pub fn call(
        &mut self,
        callee: &Callee,
        args: &[Ref],
        prov: Providers,
        ty: Ty,
        syn: NodeIdx,
    ) -> Ref {
        let c = self.record(&callee.words());
        let a = self.call_args_record(args, prov);
        self.push(Tag::Call, c, a, ty, syn)
    }
    pub fn emit(&mut self, tag: Tag, a: u32, b: u32, ty: Ty, syn: NodeIdx) -> Ref {
        self.push(tag, a, b, ty, syn)
    }
    pub fn open_block(&mut self) -> BlockMark {
        self.open
            .push(u32::try_from(self.scratch.len()).expect("scratch"));
        BlockMark(u32::try_from(self.open.len()).expect("open"))
    }
    pub fn close_block(&mut self, m: BlockMark, tail: Option<Ref>, ty: Ty, syn: NodeIdx) -> Ref {
        assert_eq!(m.0 as usize, self.open.len(), "blocks close in order");
        let start = self.open.pop().expect("open block") as usize;
        let list: Vec<u32> = self.scratch.drain(start..).collect();
        let r = self.record(&list);
        self.push(Tag::Block, r, tail.map_or(NONE, |t| t.0), ty, syn)
    }
}

/// What this crate's own tests build bodies with.
#[cfg(test)]
impl TirBuilder {
    /// A record of values or blocks in `extra` (the `Values`/`Blocks`
    /// operand of `If` and others).
    pub(crate) fn refs_record(&mut self, refs: &[Ref]) -> u32 {
        let words: Vec<u32> = refs.iter().map(|r| r.0).collect();
        self.record(&words)
    }

    /// A record of plain numbers in `extra`, such as the spread positions
    /// of a `NewList`.
    pub(crate) fn words_record(&mut self, words: &[u32]) -> u32 {
        self.record(words)
    }

    pub(crate) fn coerce(
        &mut self,
        kind: Coercion,
        evidence: u32,
        v: Ref,
        to: Ty,
        syn: NodeIdx,
    ) -> Ref {
        let r = self.record(&[kind as u32, evidence]);
        self.push(Tag::Coerce, v.0, r, to, syn)
    }

    /// `Read mode [@def]`: top-level binding `def`, of type `ty`, read
    /// whole.
    pub(crate) fn read_global(&mut self, def: DefId, mode: ReadMode, ty: Ty, syn: NodeIdx) -> Ref {
        let word = self.place(&Place {
            root: PlaceRoot::Global(def, ty),
            proj: vec![],
        });
        self.push(Tag::Read, word, mode as u32, ty, syn)
    }
}
