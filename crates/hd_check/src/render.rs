//! A readable rendering of a checked body, for golden tests and the stage
//! fixtures' `tir` view: items, types and fields by their names, so the
//! text does not depend on run IDs or on the order fields are declared in;
//! a `Block` shows its result, not the list of its instructions.

use std::fmt::Write as _;

use hd_resolve::{Names, show_ty_within};
use hd_tir::Body;
use hd_tir::ir::ReadMode;
use hd_tir::ir::{Callee, Coercion, NONE, Op, Ref, Tag, slots};
use hd_types::{Ty, TyList};

/// Bytes past which a type prints cut: past any type a reader compares, and
/// a bound on a doubled type's text, which doubles at each level.
const TYPE_BYTES: usize = 1000;

fn ty(names: &Names<'_>, t: Ty) -> String {
    show_ty_within(names, t, TYPE_BYTES)
}

fn list(names: &Names<'_>, l: TyList) -> String {
    names
        .pool
        .list_items(l)
        .iter()
        .copied()
        .map(|t| ty(names, t))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A string constant in quotes: only what would break the line or the
/// quotes, and other control characters, are escaped, so the text does
/// not depend on a Unicode version's printable set.
fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' | '"' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn value(names: &Names<'_>, b: &Body, w: u32) -> String {
    if w == NONE {
        return "-".into();
    }
    let r = Ref(w);
    if r.as_inst().is_some() {
        return format!("%{w}");
    }
    let Some(&(t, bits)) = b.consts.get((w & !Ref::CONST_BIT) as usize) else {
        return "?const".into();
    };
    if t == Ty::STRING {
        let s = usize::try_from(bits)
            .ok()
            .and_then(|i| b.strings.get(i))
            .map_or("?", |s| s.as_ref());
        return quoted(s);
    }
    // A float by its value, not its bits.
    match names.pool.get(t) {
        hd_types::TyData::Prim(hd_types::Prim::F64) => format!("{:?}:f64", f64::from_bits(bits)),
        hd_types::TyData::Prim(hd_types::Prim::F32) => {
            format!(
                "{:?}:f32",
                f32::from_bits(u32::try_from(bits).unwrap_or_default())
            )
        }
        _ => format!("{bits}:{}", ty(names, t)),
    }
}

/// A `Coerce` record: the kind by name, then the evidence word.
fn coercion(names: &Names<'_>, b: &Body, word: u32) -> String {
    let r = b.record(word);
    let kinds = [
        Coercion::Never,
        Coercion::Weaken,
        Coercion::Variance,
        Coercion::WrapSome,
        Coercion::RowSubsume,
        Coercion::RowAdapt,
        Coercion::ClosureToFn,
        Coercion::Supertrait,
        Coercion::SuspendFnToCtor,
        Coercion::Identity,
        Coercion::RefToTraitValue,
        Coercion::RefAsProvider,
        Coercion::ProviderAsRef,
    ];
    let kind = r
        .first()
        .and_then(|&k| kinds.iter().find(|c| **c as u32 == k))
        .map_or_else(|| "?kind".to_owned(), |c| format!("{c:?}"));
    let evidence = r.get(1).map_or("-".to_owned(), |&e| {
        if r.first() == Some(&(Coercion::RowAdapt as u32)) {
            names
                .pool
                .list_items(hd_types::TyList(e))
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| format!("{} <- {}", ty(names, pair[0]), ty(names, pair[1])))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            value(names, b, e)
        }
    });
    format!("[{kind} {evidence}]")
}

/// The name and type of field `k` of a value of type `t`, when `t` has
/// named fields: what [`render`] prints a field by.
pub type FieldNames<'a> = dyn Fn(Ty, u32) -> Option<(String, Ty)> + 'a;

/// Field `k` of a value of type `t`: `.name`, or `.k` when `t` names none
/// (a tuple).
fn field(fields: &FieldNames<'_>, t: Ty, k: u32) -> String {
    match fields(t, k) {
        Some((name, _)) => format!(".{name}"),
        None => format!(".{k}"),
    }
}

/// The type a dereference of a value of type `t` reaches: a reference's
/// referent. The checker dereferences only references; a malformed body
/// keeps `t`, so the dump still prints.
fn deref_ty(names: &Names<'_>, t: Ty) -> Ty {
    match names.pool.get(t) {
        hd_types::TyData::Ref { inner, .. } => inner,
        _ => t,
    }
}

/// A place operand (`hd_tir::ir::place`), as `[*$0 .x [%5]]`: fields by
/// name under the type each step reaches, variants by number.
fn place(names: &Names<'_>, b: &Body, word: u32, fields: &FieldNames<'_>) -> String {
    use hd_tir::ir::{PlaceRoot, Proj};
    let Some(p) = b.decode_place(word) else {
        return "?place".into();
    };
    let (root, mut at) = match p.root {
        PlaceRoot::Local(l) => (format!("${}", l.raw()), b.local_ty.get(l.idx()).copied()),
        PlaceRoot::Global(d, t) => (format!("@{}", names.path(d)), Some(t)),
        PlaceRoot::Value(r) => (value(names, b, r.0), b.value_ty(r.0)),
        PlaceRoot::Ptr(r) => (format!("ptr {}", value(names, b, r.0)), None),
    };
    let lead = p.proj.iter().take_while(|x| **x == Proj::Deref).count();
    let mut out = format!("[{}{root}", "*".repeat(lead));
    for (k, step) in p.proj.iter().enumerate() {
        match *step {
            Proj::Deref => {
                if k >= lead {
                    out.push_str(" *");
                }
                at = at.map(|t| deref_ty(names, t));
            }
            Proj::Field(f) => {
                out.push(' ');
                match at {
                    Some(t) => out.push_str(&field(fields, t, f)),
                    None => {
                        let _ = write!(out, ".{f}");
                    }
                }
                at = at.and_then(|t| fields(t, f)).map(|(_, ft)| ft);
            }
            Proj::Variant(v) => {
                let _ = write!(out, " as #{v}");
                at = None;
            }
        }
    }
    out.push(']');
    out
}

/// A local's flags by name, as ` [param read]`; empty when none is set.
fn local_flag_names(flags: u16) -> String {
    use hd_tir::ir::local_flags as f;
    let names: Vec<&str> = [
        (f::PARAM, "param"),
        (f::SHORT, ":="),
        (f::READ, "read"),
        (f::ASSIGNED, "assigned"),
        (f::MUTATED, "mutated"),
        (f::CAPTURED, "captured"),
        (f::CAPTURED_ASSIGNED, "captured-assigned"),
        (f::NOT_YET, "not-yet"),
        (f::VIEW, "view"),
    ]
    .into_iter()
    .filter(|(bit, _)| flags & bit != 0)
    .map(|(_, name)| name)
    .collect();
    if names.is_empty() {
        String::new()
    } else {
        format!(" [{}]", names.join(" "))
    }
}

/// One line per local, sub-body and instruction, then the ownership
/// columns when the body has them. `fields` names the fields of a type.
#[must_use]
pub fn render(names: &Names<'_>, b: &Body, fields: &FieldNames<'_>) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "{} ({:?})", names.path(b.item), b.kind);
    for i in 0..b.local_ty.len() {
        let _ = writeln!(
            o,
            "  local ${i} {}: {}{}",
            names.text(b.local_name[i]),
            ty(names, b.local_ty[i]),
            local_flag_names(b.local_flags[i])
        );
    }
    for s in 1..b.sub_root.len() {
        let caps: Vec<String> = b
            .cap_local
            .iter()
            .zip(&b.cap_mode)
            .map(|(l, m)| format!("${} {m:?}", l.raw()))
            .collect();
        let _ = writeln!(
            o,
            "  sub {s} root %{} captures [{}]",
            b.sub_root[s],
            caps.join(" ")
        );
    }
    // An instruction that no block lists and no instruction reads is not
    // computed: it is not shown.
    let mut read = vec![false; b.len()];
    for &r in &b.sub_root {
        if let Some(x) = read.get_mut(r as usize) {
            *x = true;
        }
    }
    if let Some(x) = read.last_mut() {
        *x = true;
    }
    // Operands come before their readers, so one pass from the end finds
    // every instruction a shown one reads.
    for i in (0..b.len()).rev() {
        if !read[i] {
            continue;
        }
        // Share the operand schema with ownership and renumbering: footer
        // kinds, key types and range offsets are never instruction reads.
        slots(b, i, |_, word, _| {
            if Ref(word).as_inst().is_some()
                && let Some(x) = read.get_mut(word as usize)
            {
                *x = true;
            }
        });
    }
    for (i, &shown) in read.iter().enumerate() {
        if !shown {
            continue;
        }
        let tag = b.tags[i];
        let [a, w] = b.data[i];
        let mut ops = Vec::new();
        if tag.is_call() {
            let words = b.record(a);
            match Callee::from_words(words) {
                Some(Callee::Item { def, targs }) => {
                    ops.push(format!("{}[{}]", names.path(def), list(names, targs)));
                }
                Some(Callee::TraitMethod {
                    trait_,
                    method,
                    self_ty,
                    targs,
                    choice,
                }) => {
                    let _ = trait_;
                    ops.push(format!(
                        "{} for {} [{}] via {:?}",
                        names.path(method),
                        ty(names, self_ty),
                        list(names, targs),
                        choice.0
                    ));
                }
                None => ops.push("?callee".into()),
            }
            let vals: Vec<String> = b.call_args(i).iter().map(|x| value(names, b, *x)).collect();
            ops.push(format!("({})", vals.join(", ")));
        } else if tag == Tag::CopyStruct {
            // `base` with each replaced field `.name = value`.
            ops.push(value(names, b, a));
            let t = b.value_ty(a);
            let pairs: Vec<String> = b
                .record(w)
                .chunks(2)
                .map(|p| match (p, t) {
                    ([k, v], Some(t)) => {
                        format!("{} = {}", field(fields, t, *k), value(names, b, *v))
                    }
                    _ => "?".to_owned(),
                })
                .collect();
            ops.push(format!("[{}]", pairs.join(", ")));
        } else if matches!(tag, Tag::Read | Tag::Ref) {
            // `Ref mut [$0]`, `Read [*$0 .x]`; a read mode other than the
            // checker's `use` before the place, as `Read copy [$1]`.
            let mode = match tag {
                Tag::Ref => {
                    let words = [
                        (hd_tir::ir::ref_word::TAKES, "take"),
                        (hd_tir::ir::ref_word::MUT, "mut"),
                        (hd_tir::ir::ref_word::LOCAL, "local"),
                        (hd_tir::ir::ref_word::FRAME, "frame"),
                        (hd_tir::ir::ref_word::LENT, "lent"),
                        (hd_tir::ir::ref_word::PROMOTED, "promoted"),
                    ];
                    let mode: Vec<&str> = words
                        .iter()
                        .filter(|(bit, _)| w & bit != 0)
                        .map(|(_, name)| *name)
                        .collect();
                    (!mode.is_empty()).then(|| mode.join(" "))
                }
                Tag::Read => hd_tir::ir::ReadMode::from_u32(w)
                    .filter(|m| *m != ReadMode::Use)
                    .map(|m| format!("{m:?}").to_lowercase()),
                _ => None,
            };
            ops.extend(mode);
            ops.push(place(names, b, a, fields));
        } else if matches!(tag, Tag::Retain | Tag::Release)
            && let Some(info) = hd_tir::ir::count::Info::read(b, i)
        {
            use hd_tir::ir::count::Part;
            ops.push(value(names, b, a));
            ops.push(format!("{:?}", info.at));
            match info.part {
                Part::Result => {}
                Part::Local(l) => ops.push(format!("local ${l}")),
                Part::Referent(l) => ops.push(format!("referent ${l}")),
                Part::Captures => ops.push("captures".into()),
                Part::Arguments => ops.push("arguments".into()),
                Part::Results => ops.push("results".into()),
                Part::DynamicReceiver => ops.push("dynamic receiver".into()),
                Part::Row => ops.push("row".into()),
                Part::Child => ops.push("child".into()),
                Part::Waker => ops.push("waker".into()),
                Part::Operand(n) => ops.push(format!("operand {n}")),
            }
            ops.push(format!("#{}", info.reason));
        } else if tag == Tag::Block {
            // A block's result; its instructions are the lines above.
            ops.push(value(names, b, w));
        } else {
            for (side, (word, op)) in [(a, tag.operands().0), (w, tag.operands().1)]
                .into_iter()
                .enumerate()
            {
                match op {
                    Op::None => {}
                    Op::Value | Op::Inst | Op::Block => ops.push(value(names, b, word)),
                    Op::Label => ops.push(format!("L{word}")),
                    Op::Place => ops.push(place(names, b, word, fields)),
                    // A `Prim`'s or an `Intrinsic`'s operation by name.
                    Op::Meta
                        if tag == Tag::Prim
                            && let Some(op) = hd_tir::ir::PrimOp::from_u32(word) =>
                    {
                        ops.push(format!("{op:?}"));
                        if hd_tir::ir::PrimOp::nonneg(word) {
                            ops.push("nonneg".into());
                        }
                        if hd_tir::ir::PrimOp::exact(word) {
                            ops.push("exact".into());
                        }
                    }
                    Op::Meta
                        if tag == Tag::Intrinsic
                            && let Some(op) = hd_tir::ir::IntrinsicOp::from_u32(word) =>
                    {
                        ops.push(format!("{op:?}"));
                    }
                    Op::Meta
                        if tag == Tag::Vector
                            && let Some(op) = hd_tir::ir::VecOp::from_u32(word) =>
                    {
                        ops.push(op.key().trim_start_matches("simd_").to_owned());
                        if hd_tir::ir::VecOp::unchecked(word) {
                            ops.push("unchecked".into());
                        }
                    }
                    // A provider's key type and a function value's item:
                    // IDs in a one-word record, never its `extra` offset.
                    Op::Meta if side == 0 && tag == Tag::ProviderGet => {
                        ops.push(
                            b.record(word)
                                .first()
                                .map_or_else(|| "?".into(), |&t| ty(names, Ty(t))),
                        );
                    }
                    Op::Meta if side == 0 && tag == Tag::ItemRef => {
                        ops.push(b.record(word).first().map_or_else(
                            || "?item".into(),
                            |&d| names.path(hd_base::DefId::from_raw(d)),
                        ));
                    }
                    Op::Meta if matches!(tag, Tag::Return | Tag::LoanClose) && word == NONE => {}
                    Op::Meta
                        if tag == Tag::LoanClose && word == hd_tir::ir::loan_word::TRANSFER =>
                    {
                        ops.push("transfer".into());
                    }
                    Op::Meta if tag == Tag::LoanBegin && word == hd_tir::ir::loan_word::RESULT => {
                        ops.push("result".into());
                    }
                    Op::Meta if tag == Tag::Return && word == hd_tir::ir::return_word::BORROWED => {
                        ops.push("borrowed".into());
                    }
                    Op::Meta => ops.push(format!("#{word}")),
                    Op::Values | Op::Blocks | Op::Record => {
                        if word == NONE {
                            ops.push("-".into());
                        } else if side == 1
                            && matches!(tag, Tag::CallValue | Tag::AwaitValue | Tag::DefaultCall)
                        {
                            let args = b.call_args(i);
                            // A stored suspension keeps its argument-free form.
                            if tag != Tag::AwaitValue || !args.is_empty() {
                                let vals: Vec<String> =
                                    args.iter().map(|x| value(names, b, *x)).collect();
                                ops.push(format!("[{}]", vals.join(" ")));
                            }
                        } else if tag == Tag::ItemRef {
                            let targs = b
                                .record(word)
                                .first()
                                .map_or_else(|| "?".into(), |&l| list(names, TyList(l)));
                            ops.push(format!("[{targs}]"));
                        } else if let Some((_, at)) = b.cell_flag_place(i) {
                            // The drop slot's place, never its `extra` offset.
                            ops.push(place(names, b, at, fields));
                        } else if tag == Tag::Closure {
                            // The sub-body header already lists captures. The
                            // closure record has no value operands to print.
                        } else if tag == Tag::Coerce {
                            ops.push(coercion(names, b, word));
                        } else if tag == Tag::DefaultCall && side == 0 {
                            // The default's body and the callee's type arguments.
                            let r = b.record(word);
                            let args: Vec<String> = names
                                .pool
                                .list_items(TyList(r[1]))
                                .iter()
                                .map(|t| ty(names, *t))
                                .collect();
                            ops.push(format!(
                                "[{} [{}]]",
                                names.path(hd_base::DefId::from_raw(r[0])),
                                args.join(" ")
                            ));
                        } else if matches!(tag, Tag::With | Tag::ContextNew) && side == 0 {
                            // Each provider's trait, then its value.
                            let r = b.record(word);
                            let pairs: Vec<String> = r
                                .chunks(2)
                                .map(|p| {
                                    format!("{} {}", ty(names, Ty(p[0])), value(names, b, p[1]))
                                })
                                .collect();
                            ops.push(format!("[{}]", pairs.join(" ")));
                        } else if tag == Tag::SwitchTag {
                            // Variant numbers stay numbers.
                            let r = b.record(word);
                            let vals: Vec<String> = r
                                .iter()
                                .enumerate()
                                .map(|(k, x)| {
                                    let number = k % 2 == 0 && k + 1 < r.len();
                                    if number {
                                        format!("#{x}")
                                    } else {
                                        value(names, b, *x)
                                    }
                                })
                                .collect();
                            ops.push(format!("[{}]", vals.join(" ")));
                        } else {
                            let vals: Vec<String> =
                                b.record(word).iter().map(|x| value(names, b, *x)).collect();
                            ops.push(format!("[{}]", vals.join(" ")));
                        }
                    }
                }
            }
        }
        // A call a release build may lower as a tail call (`Body::tail_calls`).
        if b.tail_calls
            .binary_search(&u32::try_from(i).unwrap_or(NONE))
            .is_ok()
        {
            ops.push("tail".into());
        }
        let _ = writeln!(
            o,
            "  %{i} = {} {} : {}",
            tag.name(),
            ops.join(" "),
            ty(names, b.ty[i])
        );
    }
    // The ownership passes' exit set, per sub-body (`Body::exit_drops`).
    for s in 0..b.sub_root.len() {
        let locals: Vec<String> = b
            .exit_drops
            .iter()
            .filter(|(sub, _)| sub.idx() == s)
            .map(|(_, l)| format!("${}", l.raw()))
            .collect();
        if !locals.is_empty() {
            let _ = writeln!(o, "  exit sub {s} drops [{}]", locals.join(" "));
        }
    }
    // The exit chains, per sub-body: each node's block and the one it runs
    // next, then each way in and its node (`Body::exit_tree`).
    for s in 0..b.sub_root.len() {
        let block = |k: u32| {
            (b.exit_tree.get(k as usize))
                .map_or_else(|| "out".to_string(), |n| format!("%{}", n[1]))
        };
        let nodes: Vec<String> = (0u32..)
            .zip(&b.exit_tree)
            .filter(|(_, n)| n[0] as usize == s)
            .map(|(k, n)| format!("{} -> {}", block(k), block(n[2])))
            .collect();
        if nodes.is_empty() {
            continue;
        }
        let _ = writeln!(o, "  exit sub {s} nodes: {}", nodes.join(", "));
        let entries: Vec<String> = (b.exits.iter())
            .filter(|e| {
                b.exit_tree
                    .get(e.1 as usize)
                    .is_some_and(|n| n[0] as usize == s)
            })
            .map(|&(x, k)| format!("%{x} -> {}", block(k)))
            .collect();
        let _ = writeln!(o, "  exit sub {s} entries: {}", entries.join(", "));
    }
    // Where each local lives, per sub-body (`Body::storage`).
    for s in 0..b.sub_root.len() {
        let locals: Vec<String> = b
            .storage
            .iter()
            .filter(|(sub, _, _)| sub.idx() == s)
            .map(|(_, l, k)| format!("${} {}", l.raw(), k.name()))
            .collect();
        if !locals.is_empty() {
            let _ = writeln!(o, "  storage sub {s}: {}", locals.join(", "));
        }
    }
    // Each suspension point's cancel block (`Body::cancel`), when it
    // releases anything.
    for &(at, blk) in &b.cancel {
        let values: Vec<String> = b
            .record(b.data[blk as usize][0])
            .iter()
            .map(|&s| format!("%{}", b.data[s as usize][0]))
            .collect();
        if !values.is_empty() {
            let _ = writeln!(o, "  cancel %{at} releases [{}]", values.join(" "));
        }
    }
    o
}
