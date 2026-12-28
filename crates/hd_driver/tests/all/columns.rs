//! A build keeps a file's syntax as the bytes that a stage gave; bytes that
//! make none are refused (`hd_base::syntax::columns`).

use hd_base::NodeIdx;
use hd_base::syntax::columns::File;

#[test]
fn bytes_that_are_no_files_columns_are_refused_with_their_reason() {
    let refused = |columns: Vec<u8>, why: &str| {
        let error = File::of(3, columns).unwrap_err();
        assert!(error.0.contains(why), "{error} lacks {why}");
    };
    refused(Vec::new(), "not 20");
    refused(vec![0; 4 * 21], "not 20");
    refused(vec![0; 4 * 20], "diagnostics do not read");
}

#[test]
fn a_node_is_where_its_tokens_are() {
    let text = "x := 1\nfn f(): 2\n";
    let file = hd_testkit::file(text);
    assert!(file.diagnostics.is_empty());
    let at = |node| file.node(NodeIdx::from_raw(node));
    // The root is all of the text but its last line's end.
    assert_eq!(at(0), Some((0, 16)));
    assert_eq!(at(1), Some((0, 6)));
    assert_eq!(at(1000), None);
}
