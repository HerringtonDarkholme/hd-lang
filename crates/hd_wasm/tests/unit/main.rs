//! `hd_wasm`'s unit tests, over the `testing` facade (`src/testing.rs`):
//! one module per source module they test, at the same path, so each
//! test keeps its name.

mod emission;
mod type_names;

mod layout_origin_tests {
    use hd_base::{FileId, Limit, NotImplemented, Span, Stage};
    use hd_wasm::testing::locate_instance_layout_error;

    #[test]
    fn instance_layout_uses_origin_and_keeps_failure_as_a_note() {
        let user = Span {
            file: FileId::from_raw(1),
            lo: 10,
            hi: 20,
        };
        let declaration = Span {
            file: FileId::from_raw(2),
            lo: 30,
            hi: 40,
        };
        let error = || NotImplemented::limit(Stage::Emit, Limit::ValueSize, "large value");
        let located = locate_instance_layout_error(error(), || Some(user), || Some(declaration));
        assert_eq!(located.span, Some(user));
        assert_eq!(located.layout_span, Some(declaration));
        assert_eq!(located.what, "large value");
        assert_eq!(located.limit, Some(Limit::ValueSize));
        let fallback = locate_instance_layout_error(error(), || None, || Some(declaration));
        assert_eq!(fallback.span, Some(declaration));
        assert_eq!(fallback.layout_span, None);
        let missing = locate_instance_layout_error(error(), || None, || None);
        assert_eq!(missing, error());
        let inner = error().at(declaration);
        assert_eq!(
            locate_instance_layout_error(
                inner.clone(),
                || panic!("already located"),
                || panic!("already located")
            ),
            inner
        );
        let bug = NotImplemented::bug(Stage::Emit, "internal check");
        assert_eq!(
            locate_instance_layout_error(
                bug.clone(),
                || panic!("not layout"),
                || panic!("not layout")
            ),
            bug
        );
    }
}
