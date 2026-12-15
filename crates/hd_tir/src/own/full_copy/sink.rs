//! Semantic certificates for an ordinary terminal byte append (#2998).
//!
//! Like LLVM `MemCpyOpt` call-slot optimization, this describes effects, not
//! method spellings. A caller supplies already-proved callee actions and the
//! concrete byte-buffer type fact. Unknown effects or control stay unknown.
//! The expression DAG and block index are built once: expected O(rows +
//! operand/place words), with no recursive evaluation or per-use body walk.

use crate::ir::{Body, LocalStores, NONE, PrimOp, Proj, Ref, Root, Tag, Topology};
use hd_base::{HashMap, StableHasher};
use hd_types::{Prim, Ty};

#[cfg(test)]
thread_local! { static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
fn charge() {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + 1));
}

/// Contracts are about formal arguments in their declaration order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Action {
    #[default]
    Other,
    /// (receiver, text): append all text once, preserving the old prefix.
    Append,
    /// (text) -> byte length; (text) -> first byte address.
    Length,
    Base,
    /// (destination, source, bytes): copy exactly bytes, with no publication.
    Copy,
    /// Byte pointer offset, and fresh (capacity, size, alignment) allocation.
    Offset,
    Allocate,
    Size {
        bytes: u64,
    },
    Align {
        bytes: u64,
    },
    Panic,
    /// Read a descriptor member; never mutate or escape its receiver.
    Capacity {
        field: u32,
    },
    /// (buffer, byte index) -> pointer into buffer's pointer member.
    At {
        pointer: u32,
    },
    /// (capacity) -> fresh byte buffer with these pointer/capacity members.
    New {
        pointer: u32,
        capacity: u32,
    },
    /// (a, b) -> exact a+b, panicking before overflow.
    CheckedSum,
    /// (receiver, extra): preserve prefix and length, ensure enough capacity.
    Grow {
        storage: u32,
        length: u32,
    },
    /// (receiver, extra) -> writable room at its current length.
    Spare {
        storage: u32,
        length: u32,
    },
    /// (receiver, count): increase only the initialized length by count.
    Advance {
        length: u32,
    },
}

impl Action {
    pub fn write_digest(self, h: &mut StableHasher) {
        let (tag, a, b) = match self {
            Self::Other => (0, 0, 0),
            Self::Append => (1, 0, 0),
            Self::Length => (2, 0, 0),
            Self::Base => (3, 0, 0),
            Self::Copy => (4, 0, 0),
            Self::Offset => (5, 0, 0),
            Self::Allocate => (6, 0, 0),
            Self::Size { bytes } => (7, bytes, 0),
            Self::Align { bytes } => (8, bytes, 0),
            Self::Panic => (9, 0, 0),
            Self::Capacity { field } => (10, field.into(), 0),
            Self::At { pointer } => (11, pointer.into(), 0),
            Self::New { pointer, capacity } => (12, pointer.into(), capacity.into()),
            Self::CheckedSum => (13, 0, 0),
            Self::Grow { storage, length } => (14, storage.into(), length.into()),
            Self::Spare { storage, length } => (15, storage.into(), length.into()),
            Self::Advance { length } => (16, length.into(), 0),
        };
        h.u8(tag);
        h.u64(a);
        h.u64(b);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Expr {
    Unknown(usize),
    Param(usize),
    Local(usize),
    Const(Ty, u64),
    Field(usize, u32),
    Op(u32, Vec<usize>),
    Call(Action, Vec<usize>),
    Record(Vec<usize>),
}

struct Facts<'a> {
    b: &'a Body,
    topo: Topology,
    nodes: Vec<Expr>,
    ids: HashMap<Expr, usize>,
    values: Vec<usize>,
    params: Vec<u32>,
    calls: Vec<(usize, Action, Vec<usize>)>,
    stores: Vec<(usize, usize, usize)>,
    invalid: bool,
}
impl<'a> Facts<'a> {
    fn intern(&mut self, expr: Expr) -> usize {
        charge();
        if let Some(&id) = self.ids.get(&expr) {
            return id;
        }
        let id = self.nodes.len();
        self.nodes.push(expr.clone());
        self.ids.insert(expr, id);
        id
    }
    fn value(&mut self, word: u32) -> usize {
        if let Some(i) = Ref(word).as_inst() {
            return self
                .values
                .get(i.0 as usize)
                .copied()
                .unwrap_or_else(|| self.intern(Expr::Unknown(i.0 as usize)));
        }
        match word
            .checked_sub(Ref::CONST_BIT)
            .and_then(|k| self.b.consts.get(k as usize))
            .copied()
        {
            Some((ty, bits)) => self.intern(Expr::Const(ty, bits)),
            None => self.intern(Expr::Unknown(usize::MAX)),
        }
    }
    fn place(&mut self, word: u32, locals: &[usize]) -> usize {
        let p = self.b.view(word);
        let mut base = match p.root {
            Root::Local(l) => locals[l as usize],
            Root::Value(v) | Root::Const(v) => self.value(v),
            _ => return self.intern(Expr::Unknown(usize::MAX)),
        };
        let mut dereferenced = false;
        let mut projected = false;
        for step in p.steps(self.b) {
            charge();
            match step {
                Proj::Deref if !dereferenced && !projected => {
                    dereferenced = true;
                }

                Proj::Field(k) => {
                    projected = true;
                    base = self.intern(Expr::Field(base, k));
                }
                _ => return self.intern(Expr::Unknown(usize::MAX)),
            }
        }
        base
    }
    fn new(b: &'a Body, call: &impl Fn(usize) -> Action) -> Self {
        let mut f = Self {
            b,
            topo: Topology::new(b),
            nodes: Vec::new(),
            ids: HashMap::default(),
            values: Vec::with_capacity(b.len()),
            params: crate::own::params(b),
            calls: Vec::new(),
            stores: Vec::new(),
            invalid: false,
        };
        let sets = LocalStores::new(b);
        let mut locals: Vec<_> = (0..b.local_ty.len())
            .map(|k| f.intern(Expr::Local(k)))
            .collect();
        for k in 0..f.params.len() {
            let l = f.params[k] as usize;
            locals[l] = f.intern(Expr::Param(k));
        }
        // Place roots and SSA operands precede their users. Mutable scalar
        // locals keep an identity rather than pretending a loop executes once.
        let scopes = b.scope_forwarders(|| {});
        for i in 0..b.len() {
            charge();
            let [a, w] = b.data[i];
            let expr = match b.tags[i] {
                Tag::Read | Tag::Ref => {
                    let id = f.place(a, &locals);
                    f.values.push(id);
                    continue;
                }
                Tag::Store => {
                    let dst = f.place(a, &locals);
                    let v = f.value(w);
                    f.stores.push((i, dst, v));
                    if let Some((l, true)) = b.stored_local(i) {
                        if b.local_flags[l.idx()] & crate::ir::local_flags::PARAM != 0 {
                            f.invalid = true;
                        }
                        if sets.unique(l.idx()).is_some() {
                            locals[l.idx()] = v;
                        }
                    }
                    Expr::Unknown(i)
                }
                Tag::Coerce if b.same_value_coercion(i) => {
                    let id = f.value(a);
                    f.values.push(id);
                    continue;
                }
                Tag::Scope if scopes[i] != NONE => {
                    let id = f.value(scopes[i]);
                    f.values.push(id);
                    continue;
                }
                Tag::Block if w != NONE => {
                    let id = f.value(w);
                    f.values.push(id);
                    continue;
                }
                Tag::Prim => Expr::Op(a, b.record(w).iter().map(|&v| f.value(v)).collect()),
                Tag::Call => {
                    if !matches!(b.call_providers(i), crate::ir::Providers::None) {
                        f.invalid = true;
                    }
                    let action = call(i);
                    let args = b
                        .call_args(i)
                        .iter()
                        .map(|&v| f.value(v))
                        .collect::<Vec<_>>();
                    f.calls.push((i, action, args.clone()));
                    Expr::Call(action, args)
                }
                Tag::NewStruct | Tag::NewTuple => {
                    Expr::Record(b.record(w).iter().map(|&v| f.value(v)).collect())
                }
                Tag::Block | Tag::If | Tag::Loop | Tag::Break | Tag::Return => Expr::Unknown(i),
                _ => {
                    f.invalid = true;
                    Expr::Unknown(i)
                }
            };
            let id = f.intern(expr);
            f.values.push(id);
        }
        f
    }
    fn param(&self, id: usize, k: usize) -> bool {
        self.nodes[id] == Expr::Param(k)
    }
    fn constant(&self, id: usize, n: u64) -> bool {
        matches!(self.nodes[id],Expr::Const(_,v) if v==n)
    }
    fn unsigned_constant(&self, id: usize) -> Option<u64> {
        match self.nodes[id] {
            Expr::Const(ty, bits) if ty == Ty::prim(Prim::Usize) && u32::try_from(bits).is_ok() => {
                Some(bits)
            }
            _ => None,
        }
    }
    fn field(&self, id: usize, k: usize) -> Option<u32> {
        match self.nodes[id] {
            Expr::Field(base, f) if self.param(base, k) => Some(f),
            _ => None,
        }
    }
    fn op(&self, id: usize, op: PrimOp) -> Option<&[usize]> {
        match &self.nodes[id] {
            Expr::Op(p, args) if *p == op as u32 => Some(args),
            _ => None,
        }
    }
    fn call(&self, id: usize, action: Action) -> Option<&[usize]> {
        match &self.nodes[id] {
            Expr::Call(a, args) if *a == action => Some(args),
            _ => None,
        }
    }
    fn returned(&self) -> Option<usize> {
        let root = *self.b.sub_root.first()? as usize;
        let w = self.b.data[root][1];
        Ref(w).as_inst().map(|i| self.values[i.0 as usize])
    }
    fn condition(&self, branch: usize) -> Option<usize> {
        // A literal condition is a constant reference, not an instruction.
        let row = Ref(self.b.data[branch][0]).as_inst()?;
        self.values.get(row.0 as usize).copied()
    }
    fn effect_rows(&self) -> Vec<usize> {
        self.calls
            .iter()
            .filter(|(_, a, _)| {
                !matches!(
                    a,
                    Action::Length
                        | Action::Base
                        | Action::Size { .. }
                        | Action::Align { .. }
                        | Action::Capacity { .. }
                        | Action::At { .. }
                        | Action::Offset
                )
            })
            .map(|(i, _, _)| *i)
            .chain(
                self.stores
                    .iter()
                    .filter(|(_, d, _)| !matches!(self.nodes[*d], Expr::Local(_)))
                    .map(|(i, _, _)| *i),
            )
            .collect()
    }
    fn root_stmt(&self, i: usize) -> bool {
        self.b
            .sub_root
            .first()
            .is_some_and(|&root| self.topo.blk[i] == root)
    }
    fn plain(&self) -> bool {
        !self.invalid
            && !self
                .b
                .tags
                .iter()
                .any(|t| matches!(t, Tag::If | Tag::Loop | Tag::Return | Tag::Break))
    }
    fn single_field_receiver(&self, id: usize) -> bool {
        self.param(id, 0) || self.field(id, 0).is_some()
    }
}

/// Classify one immutable checked body, bottom-up over previously proved calls.
/// Unknown calls, aliases, control or storage are never upgraded by spelling.
#[must_use]
pub fn classify(
    body: &Body,
    call: impl Fn(usize) -> Action,
    buffer: impl Fn(Ty) -> bool,
) -> Action {
    let f = Facts::new(body, &call);
    let &[root] = body.sub_root.as_slice() else {
        return Action::Other;
    };
    if f.invalid || body.kind != crate::ir::BodyKind::Fn || !body.cap_local.is_empty() {
        return Action::Other;
    }
    // A direct forwarding wrapper preserves the raw copy contract only
    // when all three arguments pass through unchanged and in order.
    if f.params.len() == 3
        && body.ty[root as usize] == Ty::VOID
        && f.plain()
        && f.stores.is_empty()
        && no_records(&f)
        && only_ops(&f, &[])
        && let [(row, Action::Copy, args)] = f.calls.as_slice()
        && f.root_stmt(*row)
        && args.len() == f.params.len()
        && args.iter().enumerate().all(|(k, &id)| f.param(id, k))
        && body.ty[*row] == Ty::VOID
    {
        return Action::Copy;
    }
    // A forwarding layer may lend a mutable field instead of its whole receiver.
    if f.params.len() == 2 && no_records(&f) && f.plain() && f.effect_rows().len() == 1 {
        if f.b.ty[root as usize] == Ty::VOID
            && f.b.local_ty[f.params[1] as usize] == Ty::STRING
            && only_ops(&f, &[])
            && let Some((append, Action::Append, args)) =
                f.calls.iter().find(|(_, a, _)| *a == Action::Append)
            && f.root_stmt(*append)
            && matches!(args.as_slice(),[recv,text] if f.single_field_receiver(*recv)&&f.param(*text,1))
        {
            return Action::Append;
        }
        if f.b.local_ty[f.params[1] as usize] == Ty::prim(Prim::Usize)
            && only_ops(&f, &[PrimOp::Add])
            && let [(row, dst, value)] = f.stores.as_slice()
            && f.root_stmt(*row)
            && let Some(length) = f.field(*dst, 0)
            && f.op(*value, PrimOp::Add)
                .is_some_and(|a| matches!(a,[old,n] if old==dst&&f.param(*n,1)))
        {
            return Action::Advance { length };
        }
    }
    if no_records(&f)
        && f.plain()
        && only_ops(&f, &[])
        && f.effect_rows().is_empty()
        && f.params.len() == 1
        && f.b.ty[root as usize] == Ty::prim(Prim::Usize)
        && buffer(body.local_ty[f.params[0] as usize])
        && let Some(value) = f.returned()
        && let Some(field) = f.field(value, 0)
    {
        return Action::Capacity { field };
    }
    if f.plain()
        && only_ops(&f, &[])
        && let Some(value) = f.returned()
    {
        if no_records(&f)
            && f.params.len() == 2
            && f.effect_rows().is_empty()
            && let Some(args) = f.call(value, Action::Offset)
            && let [base, index] = args
            && f.param(*index, 1)
            && let Some(pointer) = f.field(*base, 0)
            && buffer(body.local_ty[f.params[0] as usize])
        {
            return Action::At { pointer };
        }
        if buffer(body.ty[root as usize])
            && let Expr::Record(parts) = &f.nodes[value]
        {
            let mut pointer = None;
            let mut capacity = None;
            for (k, &part) in parts.iter().enumerate() {
                if f.param(part, 0) {
                    capacity = Some(crate::ir::u32_of(k));
                    continue;
                }
                if let Expr::Record(fields) = &f.nodes[part]
                    && let [address] = fields.as_slice()
                    && let Some(args) = f.call(*address, Action::Allocate)
                    && matches!(args,[n,size,align] if f.param(*n,0)
                        && (f.constant(*size,1)||matches!(f.nodes[*size],Expr::Call(Action::Size{bytes:1},_)))
                        && (f.constant(*align,1)||matches!(f.nodes[*align],Expr::Call(Action::Align{bytes:1},_))))
                {
                    pointer = Some(crate::ir::u32_of(k));
                }
            }
            if let (Some(pointer), Some(capacity)) = (pointer, capacity)
                && f.b
                    .tags
                    .iter()
                    .filter(|&&t| matches!(t, Tag::NewStruct | Tag::NewTuple))
                    .count()
                    == 2
                && f.params.len() == 1
                && f.b.local_ty[f.params[0] as usize] == Ty::prim(Prim::Usize)
                && f.effect_rows().len() == 1
                && f.calls.iter().all(|(r, _, _)| f.root_stmt(*r))
            {
                return Action::New { pointer, capacity };
            }
        }
    }
    classify_control(&f)
}

// Control certificates are kept separate from the expression census. Each
// recognized operation must account for every effect in its original block.
fn classify_control(f: &Facts<'_>) -> Action {
    if !no_records(f) {
        return Action::Other;
    }
    if let Some(a) = checked_sum(f) {
        return a;
    }
    if let Some(a) = append(f) {
        return a;
    }
    if let Some(a) = spare(f) {
        return a;
    }
    if let Some(a) = grow(f) {
        return a;
    }
    Action::Other
}

fn no_records(f: &Facts<'_>) -> bool {
    !f.b.tags
        .iter()
        .any(|t| matches!(t, Tag::NewStruct | Tag::NewTuple))
}
fn call_args<'a>(f: &'a Facts<'_>, action: Action) -> Option<(usize, &'a [usize])> {
    let mut found = f.calls.iter().filter(|(_, a, _)| *a == action);
    let (row, _, args) = found.next()?;
    found.next().is_none().then_some((*row, args.as_slice()))
}
fn field_of(f: &Facts<'_>, id: usize, base: usize, field: u32) -> bool {
    f.nodes[id] == Expr::Field(base, field)
}
fn address(f: &Facts<'_>, id: usize, base: usize) -> bool {
    field_of(f, id, base, 0)
}
fn row_value(f: &Facts<'_>, row: usize) -> usize {
    f.values[row]
}
fn void_return_block(f: &Facts<'_>, block: u32) -> bool {
    if block == NONE || f.b.tags.get(block as usize) != Some(&Tag::Block) {
        return false;
    }
    let stmts = f.b.record(f.b.data[block as usize][0]);
    matches!(stmts,[r] if f.b.tags[*r as usize]==Tag::Return&&f.b.data[*r as usize][0]==NONE)
}
fn ifs<'a>(f: &'a Facts<'_>) -> impl Iterator<Item = usize> + 'a {
    (0..f.b.len()).filter(|&i| f.b.tags[i] == Tag::If)
}
fn single_if(f: &Facts<'_>) -> Option<usize> {
    let mut x = ifs(f);
    let i = x.next()?;
    x.next().is_none().then_some(i)
}
fn only_ops(f: &Facts<'_>, ops: &[PrimOp]) -> bool {
    f.b.tags
        .iter()
        .enumerate()
        .all(|(i, t)| *t != Tag::Prim || ops.iter().any(|op| *op as u32 == f.b.data[i][0]))
}
fn calls_are(f: &Facts<'_>, roles: &[usize]) -> bool {
    f.calls.iter().all(|(row, _, _)| roles.contains(row))
}
fn root_rows(f: &Facts<'_>, rows: &[usize]) -> bool {
    rows.iter().all(|&r| f.root_stmt(r))
}
fn checked_sum(f: &Facts<'_>) -> Option<Action> {
    if f.params.len() != 2
        || f.params
            .iter()
            .any(|&l| f.b.local_ty[l as usize] != Ty::prim(Prim::Usize))
        || !f.stores.is_empty()
        || f.b.tags.contains(&Tag::Loop)
        || !only_ops(f, &[PrimOp::Not, PrimOp::Sub, PrimOp::Gt, PrimOp::Add])
    {
        return None;
    }
    let result = f.returned()?;
    if f.b
        .tags
        .iter()
        .enumerate()
        .filter(|(i, t)| **t == Tag::Prim && f.b.data[*i][0] == PrimOp::Add as u32)
        .count()
        != 1
    {
        return None;
    }
    let [left, right] = *f.op(result, PrimOp::Add)? else {
        return None;
    };
    if !f.param(left, 0) || !f.param(right, 1) {
        return None;
    }
    let branch = single_if(f)?;
    let cond = f.condition(branch)?;
    let [n, remaining] = *f.op(cond, PrimOp::Gt)? else {
        return None;
    };
    let [max, used] = *f.op(remaining, PrimOp::Sub)? else {
        return None;
    };
    let max_ok = f.constant(max, u64::from(u32::MAX))
        || f.op(max, PrimOp::Not)
            .is_some_and(|a| matches!(a,[v] if f.constant(*v,0)));
    if !max_ok || n != right || used != left {
        return None;
    }
    let (panic, _) = call_args(f, Action::Panic)?;
    let arms = f.b.record(f.b.data[branch][1]);
    if f.b
        .tags
        .iter()
        .any(|t| matches!(t, Tag::Return | Tag::Break))
        || !calls_are(f, &[panic])
        || !f.root_stmt(branch)
        || !matches!(arms,[yes,no] if *no==NONE&&f.topo.blk[panic]==*yes)
    {
        return None;
    }
    Some(Action::CheckedSum)
}
fn append(f: &Facts<'_>) -> Option<Action> {
    if f.b.ty[f.b.sub_root[0] as usize] != Ty::VOID
        || f.params.len() != 2
        || f.b.local_ty[f.params[1] as usize] != Ty::STRING
        || f.b.tags.contains(&Tag::Loop)
        || !only_ops(f, &[PrimOp::Eq])
        || f.stores
            .iter()
            .any(|(_, d, _)| !matches!(f.nodes[*d], Expr::Local(_)))
    {
        return None;
    }
    let (length, args) = call_args(f, Action::Length)?;
    if !matches!(args,[text] if f.param(*text,1)) {
        return None;
    }
    let length_value = row_value(f, length);
    let (base, args) = call_args(f, Action::Base)?;
    if !matches!(args,[text] if f.param(*text,1)) {
        return None;
    }
    let (reserve,storage,len)=f.calls.iter().find_map(|(r,a,args)|match a{
        Action::Spare{storage,length} if matches!(args.as_slice(),[recv,n] if f.param(*recv,0)&&*n==length_value)=>Some((*r,*storage,*length)),_=>None})?;
    let (copy, args) = call_args(f, Action::Copy)?;
    if !matches!(args,[dst,src,n] if address(f,*dst,row_value(f,reserve))&&address(f,*src,row_value(f,base))&&*n==length_value)
    {
        return None;
    }
    let (advance, args) = call_args(f, Action::Advance { length: len })?;
    if !matches!(args,[recv,n] if f.param(*recv,0)&&*n==length_value)
        || reserve >= copy
        || copy >= advance
        || !calls_are(f, &[length, base, reserve, copy, advance])
        || !root_rows(f, &[length, base, reserve, copy, advance])
    {
        return None;
    }
    let branch = single_if(f)?;
    let arms = f.b.record(f.b.data[branch][1]);
    let cond = f.condition(branch)?;
    if !matches!(f.op(cond,PrimOp::Eq),Some([n,z]) if *n==length_value&&f.constant(*z,0))
        || !matches!(arms,[yes,no] if *no==NONE&&void_return_block(f,*yes))
        || length >= branch
        || branch >= reserve
        || !f.root_stmt(branch)
    {
        return None;
    }
    let early = f.b.record(f.b.data[branch][1])[0];
    if f.b
        .tags
        .iter()
        .enumerate()
        .any(|(i, t)| *t == Tag::Break || (*t == Tag::Return && f.topo.blk[i] != early))
    {
        return None;
    }
    let _ = storage;
    Some(Action::Append)
}
fn spare(f: &Facts<'_>) -> Option<Action> {
    if f.params.len() != 2
        || f.b.local_ty[f.params[1] as usize] != Ty::prim(Prim::Usize)
        || !f.stores.is_empty()
        || f.b
            .tags
            .iter()
            .any(|t| matches!(t, Tag::Loop | Tag::Return | Tag::Break))
        || !only_ops(f, &[PrimOp::Sub, PrimOp::Gt])
    {
        return None;
    }
    let (grow,storage,length)=f.calls.iter().find_map(|(r,a,args)|match a{
        Action::Grow{storage,length} if matches!(args.as_slice(),[recv,n] if f.param(*recv,0)&&f.param(*n,1))=>Some((*r,*storage,*length)),_=>None})?;
    let (capacity, cap_args) = f.calls.iter().find_map(|(r, a, args)| {
        matches!(a, Action::Capacity { .. }).then_some((*r, args.as_slice()))
    })?;
    if !matches!(cap_args,[recv] if f.field(*recv,0)==Some(storage)) {
        return None;
    }
    let branch = single_if(f)?;
    let cond = f.condition(branch)?;
    let [extra, space] = *f.op(cond, PrimOp::Gt)? else {
        return None;
    };
    let [cap, used] = *f.op(space, PrimOp::Sub)? else {
        return None;
    };
    if !f.param(extra, 1) || cap != row_value(f, capacity) || f.field(used, 0) != Some(length) {
        return None;
    }
    let arms = f.b.record(f.b.data[branch][1]);
    if !matches!(arms,[yes,no] if *no==NONE&&f.topo.blk[grow]==*yes) {
        return None;
    }
    let returned = f.returned()?;
    let (at, args) = f
        .calls
        .iter()
        .find_map(|(r, a, args)| matches!(a, Action::At { .. }).then_some((*r, args.as_slice())))?;
    if !matches!(args,[recv,index] if f.field(*recv,0)==Some(storage)&&f.field(*index,0)==Some(length))
        || returned != row_value(f, at)
        || !calls_are(f, &[capacity, grow, at])
        || capacity >= branch
        || branch >= at
        || !root_rows(f, &[capacity, branch, at])
    {
        return None;
    }
    Some(Action::Spare { storage, length })
}

fn grow(f: &Facts<'_>) -> Option<Action> {
    if f.params.len() != 2
        || f.b.local_ty[f.params[1] as usize] != Ty::prim(Prim::Usize)
        || !only_ops(f, &[PrimOp::Eq, PrimOp::Lt, PrimOp::Gt, PrimOp::Mul])
    {
        return None;
    }
    let (need, sum_args) = call_args(f, Action::CheckedSum)?;
    let [used, extra] = sum_args else {
        return None;
    };
    let length = f.field(*used, 0)?;
    if !f.param(*extra, 1) {
        return None;
    }
    let (cap_row, storage) = f.calls.iter().find_map(|(r, a, args)| match a {
        Action::Capacity { .. } if args.len() == 1 => {
            f.field(args[0], 0).map(|storage| (*r, storage))
        }
        _ => None,
    })?;
    if storage == length {
        return None;
    }
    let (new, pointer, capacity, new_args) = f.calls.iter().find_map(|(r, a, args)| match a {
        Action::New { pointer, capacity } => Some((*r, *pointer, *capacity, args.as_slice())),
        _ => None,
    })?;
    let [cap] = new_args else {
        return None;
    };
    let Expr::Local(cap_local) = f.nodes[*cap] else {
        return None;
    };
    let cap = *cap;
    let mut loops = (0..f.b.len()).filter(|&i| f.b.tags[i] == Tag::Loop);
    let lp = loops.next()?;
    if loops.next().is_some() {
        return None;
    }
    if need >= cap_row || cap_row >= lp || lp >= new || !root_rows(f, &[need, cap_row, lp, new]) {
        return None;
    }
    let mut growth = None;
    let mut initial = None;
    let mut positive = None;
    let mut overflow = None;
    for &(row, dst, value) in &f.stores {
        if dst != cap {
            continue;
        }
        if value == row_value(f, cap_row) && row < lp {
            initial = Some(row);
        } else if f.unsigned_constant(value).is_some_and(|n|n>0) && row < lp {
            positive = Some(row);
        } else if value == row_value(f, need) && f.topo.loop_of[row] == crate::ir::u32_of(lp) {
            overflow = Some(row);
        } else if f
            .op(value, PrimOp::Mul)
            .is_some_and(|a| matches!(a,[x,factor] if *x==cap&&f.unsigned_constant(*factor).is_some_and(|n|n>=2)))
            && f.topo.loop_of[row] == crate::ir::u32_of(lp)
        {
            growth = Some(row);
        } else {
            return None;
        }
    }
    let (initial, positive, growth, overflow) = (initial?, positive?, growth?, overflow?);
    let product = Ref(f.b.data[growth][1]).as_inst()?.0 as usize;
    let (_, _, grown) = *f.stores.iter().find(|(row, _, _)| *row == growth)?;
    let [_, factor] = f.op(grown, PrimOp::Mul)? else {
        return None;
    };
    let factor = f.unsigned_constant(*factor)?;
    if f.b
        .tags
        .iter()
        .enumerate()
        .any(|(i, t)| *t == Tag::Prim && f.b.data[i][0] == PrimOp::Mul as u32 && i != product)
    {
        return None;
    }

    let mut seed_if = None;
    let mut limit_if = None;
    let mut loop_if = None;
    for branch in ifs(f) {
        let cond = f.condition(branch)?;
        if matches!(f.op(cond,PrimOp::Eq),Some([c,z]) if *c==cap&&f.constant(*z,0))
            && f.topo.blk[positive] == *f.b.record(f.b.data[branch][1]).first()?
        {
            seed_if = Some(branch);
        } else if matches!(f.op(cond,PrimOp::Gt),Some([c,half]) if *c==cap&&f.unsigned_constant(*half).is_some_and(|limit|limit<=u64::from(u32::MAX)/factor))
            && f.topo.blk[overflow] == *f.b.record(f.b.data[branch][1]).first()?
        {
            limit_if = Some(branch);
        } else if matches!(f.op(cond,PrimOp::Lt),Some([c,n]) if *c==cap&&*n==row_value(f,need)) {
            loop_if = Some(branch);
        }
    }
    let (seed_if, limit_if, loop_if) = (seed_if?, limit_if?, loop_if?);
    if !(initial < seed_if && seed_if < lp && limit_if < growth) {
        return None;
    }
    let grow_arm = *f.b.record(f.b.data[loop_if][1]).first()?;
    let exit_arm = *f.b.record(f.b.data[loop_if][1]).get(1)?;
    let limit_arm = *f.b.record(f.b.data[limit_if][1]).first()?;
    // Every loop path either exits or executes safe geometric growth. A
    // positive capacity times a factor >=2 reaches the bound within the
    // address bit width; above the safe multiplication limit it sets need.
    if f.topo.blk[loop_if] != f.b.data[lp][0]
        || f.topo.blk[growth] != grow_arm
        || f.topo.blk[limit_if] != grow_arm
        || !block_breaks(f, exit_arm, lp)
        || !block_breaks(f, limit_arm, lp)
        || !f.root_stmt(seed_if)
    {
        return None;
    }
    let (copy, args) = call_args(f, Action::Copy)?;
    let [dst, src, n] = args else {
        return None;
    };
    if *n != *used {
        return None;
    }
    let mut fresh_at = None;
    let mut old_at = None;
    for &(row, action, ref args) in &f.calls {
        if action == (Action::At { pointer })
            && matches!(args.as_slice(),[owner,index] if *owner==row_value(f,new)&&f.constant(*index,0))
        {
            fresh_at = Some(row);
        }
        if matches!(action, Action::At { .. })
            && matches!(args.as_slice(),[owner,index] if f.field(*owner,0)==Some(storage)&&f.constant(*index,0))
        {
            old_at = Some(row);
        }
    }
    let (fresh_at, old_at) = (fresh_at?, old_at?);
    if !address(f, *dst, row_value(f, fresh_at)) || !address(f, *src, row_value(f, old_at)) {
        return None;
    }
    let publish = f.stores.iter().find_map(|&(r, d, v)| {
        (f.field(d, 0) == Some(storage) && v == row_value(f, new)).then_some(r)
    })?;
    if new >= fresh_at
        || fresh_at >= copy
        || old_at >= copy
        || copy >= publish
        || !f.root_stmt(publish)
    {
        return None;
    }
    // A conditional prefix copy is skipped only for an empty prefix.
    let copy_guard = if f.root_stmt(copy) {
        None
    } else {
        let block = f.topo.blk[copy];
        let branch = *f.topo.owner.get(block as usize)? as usize;
        if f.b.tags.get(branch) != Some(&Tag::If) {
            return None;
        }
        let cond = f.condition(branch)?;
        let Some([n, zero]) = f.op(cond, PrimOp::Gt) else {
            return None;
        };
        if *n != *used
            || !f.constant(*zero, 0)
            || !matches!(f.b.record(f.b.data[branch][1]), [yes, no] if *yes == block && *no == NONE)
            || !f.root_stmt(branch)
        {
            return None;
        }
        Some(branch)
    };
    if ifs(f).any(|r| r != seed_if && r != limit_if && r != loop_if && Some(r) != copy_guard) {
        return None;
    }
    if f.b.tags.iter().enumerate().any(|(r, t)| {
        *t == Tag::Return
            || (*t == Tag::Break
                && (f.b.label_inst.get(f.b.data[r][0] as usize) != Some(&crate::ir::u32_of(lp))
                    || (f.topo.blk[r] != exit_arm && f.topo.blk[r] != limit_arm)))
    }) {
        return None;
    }
    if !matches!(f.b.record(f.b.data[seed_if][1]), [_, no] if *no == NONE)
        || !matches!(f.b.record(f.b.data[limit_if][1]), [_, no] if *no == NONE)
    {
        return None;
    }
    // The only nonlocal mutation is publication of the new allocation.
    if f.stores
        .iter()
        .any(|&(r, d, _)| !matches!(f.nodes[d], Expr::Local(_)) && r != publish)
        || !calls_are(f, &[need, cap_row, new, fresh_at, old_at, copy])
    {
        return None;
    }
    // Account by semantic role, not by a fixed body size. A second
    // initializer, reset, or update has no admitted role.
    if f.stores
        .iter()
        .any(|&(row, d, _)| d == cap && ![initial, positive, growth, overflow].contains(&row))
    {
        return None;
    }
    let _ = (cap_local, capacity);
    Some(Action::Grow { storage, length })
}
fn block_breaks(f: &Facts<'_>, block: u32, lp: usize) -> bool {
    if block == NONE {
        return false;
    }
    let mut breaks = 0;
    for &row in f.b.record(f.b.data[block as usize][0]) {
        let i = row as usize;
        if f.b.tags[i] == Tag::Break {
            if f.b.label_inst.get(f.b.data[i][0] as usize) != Some(&crate::ir::u32_of(lp)) {
                return false;
            }
            breaks += 1;
        } else if !matches!(f.b.tags[i], Tag::Read | Tag::Store | Tag::Block) {
            return false;
        }
    }
    breaks == 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Place, PlaceRoot, ReadMode, TirBuilder, local_flags};
    use hd_base::{DefId, NodeIdx, Symbol};
    const AT: NodeIdx = NodeIdx::NONE;
    fn forwarding(extra: bool, swapped: bool) -> Body {
        wrapper(extra, swapped, Ty::VOID)
    }
    fn wrapper(extra: bool, swapped: bool, result: Ty) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let root = b.open_block();
        let recv = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
        let text = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, AT);
        let field = b.place(&Place {
            root: PlaceRoot::Local(recv),
            proj: vec![Proj::Deref, Proj::Field(7)],
        });
        let r = b.emit(Tag::Ref, field, crate::ir::ref_word::MUT, Ty::I32, AT);
        let t = b.get(text, ReadMode::Copy, Ty::STRING, AT);
        let args = if swapped { vec![t, r] } else { vec![r, t] };
        let c = crate::ir::Callee::Item {
            def: DefId::from_raw(9),
            targs: hd_types::TyList::EMPTY,
        };
        b.call(&c, &args, crate::ir::Providers::None, Ty::VOID, AT);
        if extra {
            b.call(&c, &args, crate::ir::Providers::None, Ty::VOID, AT);
        }
        let tail = (result != Ty::VOID).then(|| b.const_value(result, 7));
        let root = b.close_block(root, tail, result, AT);
        b.finish(root, &[]).expect("forwarder")
    }
    #[test]
    fn literal_branch_does_not_prove_an_overflow_guard() {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let root = b.open_block();
        let size = Ty::prim(Prim::Usize);
        let args = [0, 1].map(|_| {
            let param = b.local(size, Symbol::NONE, local_flags::PARAM, AT);
            b.get(param, ReadMode::Copy, size, AT)
        });
        let test = b.const_value(Ty::BOOL, 0);
        let yes = b.open_block();
        let yes = b.close_block(yes, None, Ty::VOID, AT);
        let arms = b.refs_record(&[yes, Ref(NONE)]);
        b.emit(Tag::If, test.0, arms, Ty::VOID, AT);
        let sum = b.prim(PrimOp::Add as u32, &args, size, AT);
        let root = b.close_block(root, Some(sum), size, AT);
        let body = b.finish(root, &[]).unwrap();
        assert_eq!(classify(&body, |_| Action::Other, |_| false), Action::Other);
    }

    #[test]
    fn a_copy_wrapper_must_preserve_all_operands_in_order() {
        for (order, expected) in [
            ([0, 1, 2], Action::Copy),
            ([1, 0, 2], Action::Other),
            ([0, 1, 1], Action::Other),
            ([0, 2, 1], Action::Other),
        ] {
            let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
            let root = b.open_block();
            let ty = Ty::prim(Prim::Usize);
            let inputs = [0, 1, 2].map(|_| {
                let local = b.local(ty, Symbol::NONE, local_flags::PARAM, AT);
                b.get(local, ReadMode::Copy, ty, AT)
            });
            let c = crate::ir::Callee::Item {
                def: DefId::from_raw(19),
                targs: hd_types::TyList::EMPTY,
            };
            b.call(
                &c,
                &order.map(|k| inputs[k]),
                crate::ir::Providers::None,
                Ty::VOID,
                AT,
            );
            let root = b.close_block(root, None, Ty::VOID, AT);
            let body = b.finish(root, &[]).expect("copy wrapper");
            assert_eq!(classify(&body, |_| Action::Copy, |_| false), expected);
        }
    }

    #[test]
    fn forwarding_requires_one_ordered_append_and_no_unknown_effect() {
        assert_eq!(
            classify(
                &wrapper(false, false, Ty::I32),
                |_| Action::Append,
                |_| false
            ),
            Action::Other
        );
        assert_eq!(
            classify(&forwarding(false, false), |_| Action::Append, |_| false),
            Action::Append
        );
        assert_eq!(
            classify(&forwarding(true, false), |_| Action::Append, |_| false),
            Action::Other
        );
        assert_eq!(
            classify(&forwarding(false, true), |_| Action::Append, |_| false),
            Action::Other
        );
        assert_eq!(
            classify(&forwarding(false, false), |_| Action::Other, |_| false),
            Action::Other
        );
    }
    #[test]
    fn unknown_call_census_is_linear_and_a_result_is_not_an_append() {
        let trial = |width| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let c = crate::ir::Callee::Item {
                def: DefId::from_raw(10),
                targs: hd_types::TyList::EMPTY,
            };
            for _ in 0..width {
                b.call(&c, &[], crate::ir::Providers::None, Ty::VOID, AT);
            }
            let root = b.close_block(block, None, Ty::VOID, AT);
            let body = b.finish(root, &[]).expect("unknown calls");
            WORK.with(|w| w.set(0));
            assert_eq!(classify(&body, |_| Action::Other, |_| false), Action::Other);
            WORK.with(std::cell::Cell::get)
        };
        let small = trial(100);
        let large = trial(1000);
        assert!(small > 0 && large <= 11 * small, "{small} -> {large}");
    }
    #[test]
    fn captured_or_suspending_storage_and_exposed_pointer_paths_are_not_forwarders() {
        let mut body = forwarding(false, false);
        body.cap_local.push(hd_base::LocalId::from_raw(0));
        assert_eq!(
            classify(&body, |_| Action::Append, |_| false),
            Action::Other
        );
        let mut body = forwarding(false, false);
        let at = body
            .tags
            .iter()
            .position(|&t| t == Tag::Call)
            .expect("call");
        body.tags[at] = Tag::CallValue;
        assert_eq!(
            classify(&body, |_| Action::Append, |_| false),
            Action::Other
        );
    }
}
