use hd_base::{
    DefId, PathId,
    wire::{Reader, Writer},
    work,
};
use hd_types::intern::{PathKind, PathTable, ShardedInterner};
use hd_types::{
    InternPool,
    wire::{TableWriter, Tables},
};

fn hashes() -> u64 {
    work::totals()
        .into_iter()
        .find_map(|(name, count)| (name == "hashes").then_some(count))
        .unwrap_or_default()
}

#[test]
fn path_tables_reserve_only_the_referenced_chain_and_memoize_shared_parents() {
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let root = paths.intern(PathId::NONE, PathKind::Package, "app");
    let mut chain = vec![root];
    for _ in 0..20_000 {
        let parent = chain.last().copied().unwrap_or(root);
        chain.push(paths.intern(parent, PathKind::Module, "nested"));
    }
    work::start();
    for length in [17, 65, chain.len()] {
        let selected = &chain[..length];
        let leaf = selected[length - 1];
        let mut writer = TableWriter::new(&pool, &paths, &syms);
        let before = hashes();
        assert_eq!(writer.path(leaf) as usize, length - 1);
        assert_eq!(
            hashes() - before,
            length as u64,
            "one insertion hash per segment, no rehashing"
        );
        assert_eq!(writer.paths().collect::<Vec<_>>(), selected);
        let before = hashes();
        for &path in selected {
            writer.path(path);
        }
        assert_eq!(
            hashes() - before,
            length as u64,
            "one lookup per memoized path"
        );
        let mut encoded = Writer::default();
        writer.write(&mut encoded);
        let decoded = Tables::read(&mut Reader::new(&encoded.bytes), &pool, &paths, &syms);
        for (&path, row) in selected.iter().zip(0u32..) {
            assert_eq!(
                decoded.as_ref().and_then(|tables| tables.def(row)),
                Some(DefId::from_raw(path.raw()))
            );
        }
    }
    let mut leaves = Vec::new();
    for branch in 0..1_000 {
        let mut path = paths.intern(root, PathKind::Module, &format!("branch{branch}"));
        for _ in 1..20 {
            path = paths.intern(path, PathKind::Module, "nested");
        }
        leaves.push(path);
    }
    let mut wide = TableWriter::new(&pool, &paths, &syms);
    let before = hashes();
    for &path in &leaves {
        wide.path(path);
    }
    let inserted = 20_001;
    assert_eq!(wide.paths().count(), inserted);
    assert!(hashes() - before <= 6 * inserted as u64 + leaves.len() as u64);
    let before = hashes();
    for &path in &leaves {
        wide.path(path);
    }
    assert_eq!(hashes() - before, leaves.len() as u64);
}
