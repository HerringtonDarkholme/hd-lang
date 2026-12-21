//! #3334: a derived record with one field whose hand-written `Serialize`
//! keeps the default `regular() == false` writes through the checking JSON
//! writer. That writer checks each call as `JsonWriter` does and builds a
//! tree only for a tagged variant, so it costs a fixed amount over the
//! trusted writer: no re-walk through `to_json`, and no `Json` renderer.
//! Before, the two programs below differed by 78.6 KB of release Wasm.

use hd_driver::{EngineTarget, Goal, Packages, build_packages};
use hd_project::MemorySources;

/// The issue's program; `regular` adds `fn regular() -> bool: true` to
/// the hand-written impl.
fn program(regular: bool) -> String {
    let declared = if regular {
        "    fn regular() -> bool: true\n\n"
    } else {
        ""
    };
    format!(
        "use std.encoding.{{Serialize, Serializer}}\n\
         use std.encoding.json.encode\n\n\
         struct Tag:\n    text: string\n\n\
         impl Serialize for Tag:\n{declared}\
         \x20   fn serialize[W < Serializer](&self, out: &mut W) -> Result[void, W::Error]:\n\
         \x20       out.text(self.text)\n\n\
         @derive(Serialize)\nstruct Row:\n    id: i64\n    tag: Tag\n\n\
         pub fn main() -> void $ Console:\n\
         \x20   println(encode(Row {{ id: 1, tag: Tag {{ text: \"x\" }} }}).unwrap_or(\"?\"))\n"
    )
}

fn release_bytes(source: &str) -> usize {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let packages = Packages {
        target: EngineTarget::V8,
        level: hd_driver::OptLevel::Optimized,
        build_profile: hd_base::BuildProfile::Release,
        ..Packages::default()
    };
    let output = build_packages(
        &host,
        "app",
        &packages,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!output.diags.has_errors(), "{}", output.render());
    output.wasm.unwrap_or_default().len()
}

/// The checking writer's whole cost over the trusted one: its per-call
/// checks, the error paths, the wide-object key index and the forwarding
/// to a tagged variant's tree: 15.4 KB here when this test was written
/// (49,995 bytes against 34,561), 78.6 KB before.
#[test]
fn a_hand_written_irregular_field_costs_the_checking_writer_only() {
    let worker = std::thread::Builder::new()
        .stack_size(hd_sched::pool::WORKER_STACK)
        .spawn(|| {
            let checked = release_bytes(&program(false));
            let trusted = release_bytes(&program(true));
            eprintln!("json regular size: checked {checked}, trusted {trusted}");
            assert!(trusted > 0 && checked >= trusted);
            assert!(
                checked - trusted <= 17 * 1024,
                "checked {checked}, trusted {trusted}"
            );
        });
    assert!(worker.is_ok_and(|w| w.join().is_ok()));
}
