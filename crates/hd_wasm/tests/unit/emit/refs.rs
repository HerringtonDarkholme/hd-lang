mod tests {
    use hd_base::{DefId, LocalId};
    use hd_tir::ir::{BodyKind, Place, TirBuilder};
    use hd_wasm::testing::emit::refs::bare_local;

    #[test]
    fn bare_local_decodes_canonical_whole_locals() {
        let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        for local in [0, 7, 1024] {
            let word = builder.place(&Place::local(LocalId::from_raw(local)));
            assert_eq!(bare_local(builder.body(), word), LocalId::from_raw(local));
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn bare_local_rejects_other_place_encodings() {
        // Imported here: the test exists only with debug assertions, so the
        // release test build would warn about them at module level.
        use hd_tir::ir::{PlaceRoot, Proj, Ref, place};
        let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let record_local = builder.words_record(&[place::ROOT_LOCAL, 7]);
        let projected = builder.place(&Place {
            root: PlaceRoot::Local(LocalId::from_raw(7)),
            proj: vec![Proj::Field(0)],
        });
        let value = builder.place(&Place {
            root: PlaceRoot::Value(Ref(0)),
            proj: vec![],
        });
        for word in [record_local, projected, value, place::BARE_LOCAL - 1] {
            assert!(std::panic::catch_unwind(|| bare_local(builder.body(), word)).is_err());
        }
    }
}
