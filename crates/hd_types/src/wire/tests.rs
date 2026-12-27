use super::{NONE, TableWriter, Tables, Told};
use crate::intern::{PathKind, PathTable, ShardedInterner};
use crate::pool::{InternPool, Ty, TyList, tag};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, PathId};

/// A run's tables, and the rows of its store by their tag.
#[derive(Default)]
struct Run {
    pool: InternPool,
    paths: PathTable,
    syms: ShardedInterner,
}

impl Run {
    fn ty(&self, tag: u8, words: &[u32]) -> Ty {
        let words: Vec<Ty> = words.iter().map(|&w| Ty(w)).collect();
        Ty(self.pool.intern(tag, &words))
    }

    fn list(&self, items: &[Ty]) -> u32 {
        self.pool.list(items).0
    }

    fn def(&self, name: &str) -> u32 {
        self.paths.item("app", "values", name).raw()
    }

    /// `name[args]`, a declared type.
    fn declared(&self, name: &str, args: &[Ty]) -> Ty {
        self.ty(tag::ADT, &[0, self.def(name), self.list(args)])
    }

    fn writer(&self) -> TableWriter<'_> {
        TableWriter::new(&self.pool, &self.paths, &self.syms)
    }

    fn read(&self, bytes: &[u8]) -> Option<Tables> {
        Tables::read(&mut Reader::new(bytes), &self.pool, &self.paths, &self.syms)
    }

    /// The tables of `types`, and the row of each.
    fn write(&self, types: &[Ty]) -> (Vec<u8>, Vec<u32>) {
        let mut tables = self.writer();
        let rows = types.iter().map(|&t| tables.ty(t)).collect();
        let mut w = Writer::default();
        tables.write(&mut w);
        (w.bytes, rows)
    }

    /// A type of each form, over the parts that hd's writer gives it.
    fn every_form(&self) -> Vec<Ty> {
        let (view, item) = (self.def("View"), self.def("Item"));
        let point = self.declared("Point", &[Ty::I32]);
        let param = self.ty(tag::PARAM, &[view, 1]);
        let row = self.ty(tag::ROW, &[2, point.0, param.0, item, 0]).0;
        let text = (self.paths).intern(PathId::NONE, PathKind::Text, "a \"name\"");
        let two = self.list(&[point, Ty::BOOL]);
        let of = |tag, t: Ty| self.ty(tag, &[t.0]);
        let function = self.ty(tag::FN, &[two, point.0, row, 1, 1, 2, 1]);
        vec![
            Ty::NEVER,
            self.ty(tag::POISON, &[]),
            point,
            param,
            function,
            self.ty(tag::TRAIT_VALUE, &[view, two, item, param.0]),
            self.ty(tag::ASSOC, &[item, view, point.0, two]),
            self.ty(tag::ROW_TY, &[row]),
            self.ty(tag::CONTEXT, &[row]),
            of(tag::REF, point),
            of(tag::REF_MUT, point),
            of(tag::CREF, point),
            of(tag::CREF_MUT, point),
            self.ty(tag::OPAQUE, &[view, 17, two, function.0, 1]),
            self.ty(tag::CONST, &[8, 4, 0]),
            self.ty(tag::CONST, &[7, 4, 0]),
            self.ty(tag::CONST, &[8, u32::MAX, u32::MAX]),
            self.ty(tag::CONST, &[13, text.raw(), 0]),
            self.ty(tag::ADT, &[1, NONE, two]),
            self.ty(tag::ADT, &[2, NONE, two]),
            self.ty(tag::ADT, &[3, NONE, two]),
            self.ty(tag::CLOSURE, &[view, 2, two, function.0, two, 3]),
            self.ty(tag::MARKER, &[5]),
        ]
    }
}

/// Another run, whose numbers are all others, reads each form as the type its
/// own rows make, and writes the same bytes.
#[test]
fn a_type_of_every_form_is_the_same_in_another_run() {
    let (one, other) = (Run::default(), Run::default());
    other.def("Unrelated");
    other.declared("Earlier", &[Ty::STRING, Ty::BOOL]);
    let types = one.every_form();
    let (bytes, rows) = one.write(&types);
    let tables = other.read(&bytes).expect("tables");
    let read: Vec<Ty> = rows.iter().filter_map(|&row| tables.ty(row)).collect();
    assert_ne!(read, types);
    assert_eq!(read, other.every_form());
    assert_eq!(other.write(&read), (bytes, rows));
    // No two forms are one type.
    let distinct: hd_base::HashSet<u32> = types.iter().map(|t| t.0).collect();
    assert_eq!(distinct.len(), types.len());
}

/// The format, by hand: path records, symbols, then tagged rows of words with
/// their length. No number of a run is in it.
#[test]
fn nested_rows_match_the_format_that_hd_reads() {
    let run = Run::default();
    let (point, bound) = (run.def("Point"), run.def("Bound"));
    let member = |name| (run.paths).intern(PathId::from_raw(bound), PathKind::Member, name);
    let (zulu, alpha) = (member("Zulu").raw(), member("Alpha").raw());
    let symbol = run.syms.intern("noteλ");
    let optional = run.ty(tag::REF, &[Ty::I32.0]);
    let adt = run.declared("Point", &[optional, Ty::BOOL]);
    let row = run.ty(tag::ROW, &[2, Ty::I32.0, Ty::BOOL.0, point, 2]).0;
    let result = run.ty(tag::ADT, &[3, NONE, run.list(&[Ty::I32, adt])]);
    let inputs = run.list(&[adt, optional]);
    let function = run.ty(tag::FN, &[inputs, result.0, row, 1]);
    let trait_value = run.ty(
        tag::TRAIT_VALUE,
        &[bound, TyList::EMPTY.0, alpha, optional.0, zulu, Ty::BOOL.0],
    );
    let mut tables = run.writer();
    assert_eq!(tables.sym(symbol), 0);
    assert_eq!(tables.ty(adt), 4);
    assert_eq!(tables.list(TyList(row)), 5);
    assert_eq!(tables.ty(function), 9);
    assert_eq!(tables.ty(trait_value), 11);
    let mut actual = Writer::default();
    tables.write(&mut actual);

    let mut expected = Writer::default();
    expected.u32(6);
    for (parent, kind, segment) in [
        (NONE, 0, "app"),
        (0, 1, "values"),
        (1, 2, "Point"),
        (1, 2, "Bound"),
        (3, 3, "Alpha"),
        (3, 3, "Zulu"),
    ] {
        expected.u32(parent);
        expected.u8(kind);
        expected.str(segment);
    }
    expected.u32(1);
    expected.str("noteλ");
    let rows: &[(u8, &[u32])] = &[
        (0, &[2]),                  // i32
        (21, &[0]),                 // &i32
        (0, &[11]),                 // bool
        (9, &[1, 2]),               // the arguments
        (28, &[0, 2, 3]),           // Point[&i32, bool]
        (14, &[2, 0, 2, 2, 2]),     // two keys and a row parameter
        (9, &[0, 4]),               // the fields: i32, and the rest
        (28, &[3, NONE, 6]),        // a tuple with a rest
        (9, &[4, 1]),               // a function's inputs, after its parts
        (8, &[8, 7, 5, 1]),         // the function
        (9, &[]),                   // no arguments
        (12, &[3, 10, 4, 1, 5, 2]), // the trait value and its two bindings
    ];
    expected.len_of(rows);
    for (tag, words) in rows {
        expected.u8(*tag);
        expected.len_of(words);
        for word in *words {
            expected.u32(*word);
        }
    }
    assert_eq!(actual.bytes, expected.bytes);
}

/// Bytes that no writer gives are a miss: a tag whose form is gone, a row of
/// too few words, and a word that names no earlier row.
#[test]
fn a_row_that_no_writer_gives_is_refused() {
    let run = Run::default();
    let table = |tag: u8, words: &[u32]| {
        let mut w = Writer::default();
        w.u32(0);
        w.u32(0);
        w.u32(1);
        w.u8(tag);
        w.len_of(words);
        for &word in words {
            w.u32(word);
        }
        run.read(&w.bytes)
    };
    assert!(table(tag::PRIM, &[2]).is_some());
    for gone in [3, 4, 5, 7, 10, 11, 17, 18, 19, 20, 27, 29, 33, 0x80] {
        for len in 0..7 {
            assert!(table(gone, &vec![0; len]).is_none(), "tag {gone}");
        }
    }
    assert!(table(tag::PRIM, &[]).is_none());
    assert!(table(tag::FN, &[0, 0, 0]).is_none());
    assert!(table(tag::ROW, &[3, 0]).is_none());
    assert!(table(tag::ROW, &[0, 0]).is_none());
    assert!(table(tag::REF, &[0]).is_none(), "a row names itself");
    assert!(table(tag::ADT, &[0, 0, 0]).is_none(), "no such path");
    assert!(table(tag::KNOWN, &[0]).is_none(), "nothing is known");
    let (bytes, _) = run.write(&run.every_form());
    for end in 0..bytes.len() {
        assert!(run.read(&bytes[..end]).is_none(), "cut at {end}");
    }
}

#[test]
fn path_storage_ignores_unrelated_interned_state() {
    let run = Run::default();
    let root = run.paths.intern(PathId::NONE, PathKind::Package, "app");
    let mut capacity = None;
    for total in [1_000, 10_000] {
        for n in 0..total {
            (run.paths).intern(PathId::NONE, PathKind::Package, &format!("other{n}"));
        }
        let mut writer = run.writer();
        assert_eq!(writer.path(root), 0);
        let actual = (
            writer.path_index.capacity(),
            writer.path_rows.capacity(),
            writer.path_walk.capacity(),
        );
        assert_eq!(*capacity.get_or_insert(actual), actual);
        assert_eq!(writer.path(PathId::NONE), NONE);
        assert_eq!(writer.def(DefId::NONE), NONE);
    }
}

/// A type nested 20,000 deep, through each kind of part that the writer nests
/// through, writes on a test thread's stack and reads back as itself.
#[test]
fn a_type_nested_twenty_thousand_deep_round_trips() {
    let run = Run::default();
    let (view, item) = (run.def("View"), run.def("Item"));
    let empty = TyList::EMPTY.0;
    let mut t = Ty::I32;
    for level in 0..20_000 {
        t = match level % 7 {
            0 => run.declared("Box", &[t]),
            1 => run.pool.tuple(&[Ty::BOOL, t]),
            2 => run.ty(tag::REF_MUT, &[t.0]),
            3 => run.ty(tag::FN, &[run.list(&[t]), Ty::BOOL.0, 17, 0]),
            4 => run.ty(tag::TRAIT_VALUE, &[view, run.list(&[t])]),
            5 => run.ty(tag::ASSOC, &[item, view, t.0, empty]),
            _ => run.ty(tag::OPAQUE, &[view, 3, run.list(&[t]), Ty::BOOL.0, 0]),
        };
    }
    let (bytes, rows) = run.write(&[t]);
    let read = run.read(&bytes).expect("tables");
    assert_eq!(read.ty(rows[0]), Some(t));
}

/// #2423: a type's rows take the same native stack at any depth. A cache
/// entry's type 64 levels deep took 672 bytes of stack per level (arm64,
/// release), so a checking thread's 96 KiB lost 43 of them.
#[test]
fn a_type_sixty_four_deep_writes_on_a_small_stack() {
    // cost: one thread, writing one type of 64 levels.
    std::thread::Builder::new()
        .stack_size(32 << 10)
        .spawn(|| {
            let run = Run::default();
            let mut t = Ty::I32;
            for _ in 0..64 {
                t = run.declared("List", &[t]);
            }
            let row = run.writer().ty(t);
            assert_eq!(row, 128, "each level is a row, and one for its list");
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

/// Two programs that talk tell each level of a nest once, whichever of them
/// names it first, and one that missed a table refuses the next.
#[test]
fn a_talk_tells_each_level_of_a_nest_once() {
    for depth in [8u32, 64] {
        let runs = [Run::default(), Run::default()];
        let mut told = [Told::default(), Told::default()];
        let mut level = Ty::STRING;
        let mut rows = 0;
        for turn in 0..depth as usize {
            let (from, to) = (turn % 2, 1 - turn % 2);
            let t = runs[from].pool.tuple(&[level, Ty::STRING]);
            let mut tables = runs[from].writer().telling(&told[from]);
            let row = tables.ty(t);
            rows += tables.ty_rows();
            let (bytes, made) = tables.finish();
            told[from].learn(&made);
            let read = |told: &mut Told| {
                let Run { pool, paths, syms } = &runs[to];
                Tables::read_told(&mut Reader::new(&bytes), pool, paths, syms, told)
            };
            let tables = read(&mut told[to]);
            level = tables.and_then(|t| t.ty(row)).expect("the reader's type");
            assert_eq!(read(&mut Told::default()).is_none(), turn > 0);
        }
        // A level is at most its type, its list, and the two it names.
        assert!(rows <= 4 * depth as usize, "{rows} rows at depth {depth}");
        assert_eq!(told[0].types().len(), told[1].types().len());
        let len = told[0].types().len();
        told[0].forget(1);
        assert_eq!((told[0].types().len(), len), (1, depth as usize + 1));
    }
}

/// #3342: an entry keyed on a type names that type's parts by position
/// ([`TableWriter::knowing`]). A nest's entries, one per level, each holding
/// the level below, write one row each at any depth.
#[test]
fn a_nest_named_by_its_known_parts_writes_a_row_per_entry() {
    let run = Run::default();
    let Run { pool, paths, syms } = &run;
    for depth in [8, 32] {
        let mut part = Ty::STRING;
        let mut rows = 0;
        for _ in 0..depth {
            let t = pool.tuple(&[part, Ty::STRING]);
            let mut known = vec![t];
            pool.parts(t, &mut Vec::new(), &mut known);
            let mut tables = run.writer().knowing(&known);
            let row = tables.ty(part);
            rows += tables.ty_rows();
            let mut w = Writer::default();
            tables.write(&mut w);
            let mut r = Reader::new(&w.bytes);
            let read = Tables::read_knowing(&mut r, pool, paths, syms, &known);
            assert_eq!(read.and_then(|t| t.ty(row)), Some(part), "depth {depth}");
            part = t;
        }
        assert_eq!(rows, depth, "one row per entry at depth {depth}");
    }
}
