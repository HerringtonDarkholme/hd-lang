use hd_host::internals::{PANICKED, caught};
use hd_run::RunEnd;

#[test]
fn a_panic_of_a_run_is_its_error() {
    assert_eq!(caught(|| Ok(RunEnd::Exit(3))), Ok(RunEnd::Exit(3)));
    assert_eq!(
        caught(|| panic!("a table is cut")),
        Err(PANICKED.to_owned())
    );
}
