//! `hd_wasm`'s unit tests, over the `testing` facade (`src/testing.rs`):
//! one module per source module they test, at the same path, so each
//! test keeps its name.

mod boundary;
mod bulk;
mod collection;
mod count_tests;
mod cycle_graph;
mod emit;
mod module;
mod opt;
mod rt;
mod static_data;
mod tables;
mod tail;
mod task;
mod tests;
mod type_names;
mod verify;
mod views;
mod wide;

mod layout_error_location_tests {
    use hd_base::{FileId, NotImplemented, Span, Stage};
    use hd_wasm::testing::locate_layout_error;

    #[test]
    fn layout_stops_use_available_context_and_preserve_inner_locations() {
        let span = Span {
            file: FileId::from_raw(3),
            lo: 17,
            hi: 24,
        };
        let error = NotImplemented::limit(Stage::Emit, hd_base::Limit::ValueSize, "large value");
        assert_eq!(
            locate_layout_error(error.clone(), || Some(span)),
            error.clone().at(span)
        );
        assert_eq!(locate_layout_error(error.clone(), || None), error);
        let located = error.at(span);
        assert_eq!(
            locate_layout_error(located.clone(), || panic!("already located")),
            located
        );
        let bug = NotImplemented::bug(Stage::Emit, "internal check");
        assert_eq!(
            locate_layout_error(bug.clone(), || panic!("not a layout stop")),
            bug
        );
    }
}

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
