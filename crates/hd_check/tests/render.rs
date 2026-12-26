//! The TIR view (`src/render.rs`).

use hd_base::NodeIdx;
use hd_check::render;
use hd_iface::{KnownItems, Names};
use hd_intern::{PathTable, ShardedInterner};
use hd_tir::ir::{BodyKind, IntrinsicOp, Place, PlaceRoot, Proj, Tag, TirBuilder, local_flags};
use hd_tir::wire::{read_body, write_body};
use hd_types::{InternPool, Ty};

fn record(b: &mut TirBuilder, words: &[u32]) -> u32 {
    let extra = &mut b.body_mut().extra;
    let at = u32::try_from(extra.len()).expect("a small body");
    extra.push(u32::try_from(words.len()).expect("a small record"));
    extra.extend_from_slice(words);
    at
}

/// A body prints the same built fresh and decoded from its wire form,
/// which compacts `extra` and so moves every record: a `CellFlag`'s
/// place, a provider's key type and a function value's item print by
/// what they name, never by an `extra` offset.
#[test]
fn a_body_prints_the_same_fresh_and_decoded() {
    let (pool, paths, syms) = (
        InternPool::new(),
        PathTable::new(),
        ShardedInterner::default(),
    );
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let f = paths.item("app", "main", "f");
    let g = paths.item("app", "main", "g");
    let mut b = TirBuilder::new(f, BodyKind::Fn);
    let n = NodeIdx::from_raw(0);
    let block = b.open_block();
    let x = b.local(Ty::I32, syms.intern("x"), local_flags::PARAM, n);
    // A record nothing reaches: the wire form drops it.
    record(&mut b, &[7, 7, 7]);
    let at = b.place(&Place {
        root: PlaceRoot::Local(x),
        proj: vec![Proj::Deref, Proj::Field(1)],
    });
    let word = b.const_value(Ty::I32, u64::from(at));
    let args = record(&mut b, &[word.0]);
    b.emit(
        Tag::Intrinsic,
        IntrinsicOp::CellFlag as u32,
        args,
        Ty::BOOL,
        n,
    );
    let key = record(&mut b, &[Ty::STRING.0]);
    b.emit(Tag::ProviderGet, key, hd_tir::ir::NONE, Ty::STRING, n);
    let item = record(&mut b, &[g.raw()]);
    let targs = record(&mut b, &[pool.list(&[Ty::I32]).0]);
    b.emit(Tag::ItemRef, item, targs, Ty::I32, n);
    let root = b.close_block(block, None, Ty::VOID, n);
    let fresh = b.finish(root, &[]).expect("verifies");
    let bytes = write_body(&fresh, &pool, &paths, &syms).expect("wire");
    let decoded = read_body(&bytes, &pool, &paths, &syms).expect("read");
    assert_ne!(
        decoded.cell_flag_place(0).map(|(_, word)| word),
        Some(at),
        "the dropped record moved the place"
    );
    let view = |body| render(&names, body, &|_, _| None);
    let shown = view(&fresh);
    assert_eq!(shown, view(&decoded));
    for line in [
        "CellFlag [*$0 .1]",
        "ProviderGet string",
        "ItemRef app/main/g [i32]",
    ] {
        assert!(shown.contains(line), "{line}:\n{shown}");
    }
}
