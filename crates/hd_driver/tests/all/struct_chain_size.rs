//! #2031: a struct nested by value, built by `mk{i}` and read by
//! `get{i}` down a chain of K structs, costs each function code that does
//! not grow with the value's size: a parameter over 16 values passes as
//! one address, a result over 16 values is written into its caller's
//! block, and a literal headed there writes each field in place. So the
//! module grows linearly in K. Before, it grew 11x when K grew 4x.
//!
//! The scale check builds such chains (`chain-of-structs` in
//! `tools/src/metrics_scale_builds.hd`). The chain here has `Drop` hooks,
//! which only a std module may write.

use std::fmt::Write as _;

use hd_driver::{EngineTarget, Goal, Packages, build_packages};

/// The `Drop` variant (#2031): `T{i}` also holds a string and has a
/// `Drop` hook, so it is a std module (only std may implement the
/// runtime trait). Each `get{i}` takes its parameter by address and
/// moves `inner` on; its drop copies the rest into a heap frame and runs
/// `T{i}`'s own hook under `inner`'s move flag. A drop that keeps
/// `inner` calls `T{i}`'s hook witness, which calls `T{i-1}`'s: per type
/// O(its own fields).
fn drop_program(k: usize) -> String {
    let mut text = String::from(
        "use std.rt.Drop\n\nlet seen: i32 = 0\n\n\
         struct T0:\n    v: i32\n    s: string\n\n\
         impl !Copy for T0\n\n\
         impl Drop for T0:\n    fn drop(&mut self) -> void:\n        seen += self.v\n\n\
         fn mk0() -> T0: T0 { v: +1, s: \"s\" }\nfn get0(t: T0) -> i32: t.v\n",
    );
    for i in 1..k {
        let p = i - 1;
        let _ = write!(
            text,
            "\nstruct T{i}:\n    inner: T{p}\n    v: i32\n    s: string\n\n\
             impl !Copy for T{i}\n\n\
             impl Drop for T{i}:\n    fn drop(&mut self) -> void:\n        seen += self.v\n\n\
             fn mk{i}() -> T{i}: T{i} {{ inner: mk{p}(), v: +{i}, s: \"s\" }}\n\
             fn get{i}(t: T{i}) -> i32: get{p}(t.inner) % 1000 + t.v\n\
             fn all{i}(t: T{i}) -> i32: t.v\n"
        );
    }
    let last = k - 1;
    let _ = write!(
        text,
        "\npub fn main() -> void:\n    seen += get{last}(mk{last}()) + all{last}(mk{last}())\n"
    );
    text
}

/// `source` without its `Drop` and `!Copy` implementations: the same
/// chain with nothing to run at a drop.
fn without_drop(source: &str) -> String {
    let mut out = String::new();
    let mut skip = 0;
    for line in source.lines() {
        if line.starts_with("impl Drop") {
            skip = 2;
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if !line.starts_with("impl !Copy") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// [`build_bytes`] of `source` as std's module `rt_tests.chain`, a
/// program from its `main`, so the linker drops unused wrappers; built
/// optimized for release when `release`.
fn std_build_bytes_at(source: &str, release: bool) -> usize {
    let mut sources = hd_testkit::std_sources();
    sources.insert("rt_tests/chain.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let packages = Packages {
        target: EngineTarget::V8,
        std_leaf: Some("rt_tests/chain.hd"),
        level: if release {
            hd_driver::OptLevel::Optimized
        } else {
            hd_driver::OptLevel::Dev
        },
        build_profile: if release {
            hd_base::BuildProfile::Release
        } else {
            hd_base::BuildProfile::default()
        },
        ..Packages::default()
    };
    let output = build_packages(
        &host,
        "std",
        &packages,
        &Goal::Program {
            entry: "rt_tests.chain".into(),
        },
    );
    assert!(!output.diags.has_errors(), "{}", output.render());
    output.wasm.as_deref().map_or(0, <[u8]>::len)
}

#[test]
fn drop_struct_chain_module_grows_linearly() {
    drop_chain_linear(false);
}

/// The same, built for release (#2399).
#[test]
fn release_drop_struct_chain_module_grows_linearly() {
    drop_chain_linear(true);
}

fn drop_chain_linear(release: bool) {
    // #2069: constrain the complete std modules too, not only the
    // hooks' contribution after subtracting a quadratic no-Drop module.
    let worker = std::thread::Builder::new()
        .stack_size(hd_driver::sched::pool::WORKER_STACK)
        .spawn(move || {
            let sizes = |k: usize| {
                let with = std_build_bytes_at(&drop_program(k), release);
                let without = std_build_bytes_at(&without_drop(&drop_program(k)), release);
                eprintln!("drop struct chain K={k} (release {release}): {with} B, {without} B without hooks");
                (with, without)
            };
            let (small, large) = (sizes(50), sizes(200));
            for (label, small, large) in [
                ("with Drop", small.0, large.0),
                ("without Drop", small.1, large.1),
                (
                    "drop hooks",
                    small.0.saturating_sub(small.1),
                    large.0.saturating_sub(large.1),
                ),
            ] {
                eprintln!("{label} module bytes: K=50 {small}, K=200 {large}");
                assert!(small > 0);
                assert!(
                    large * 2 <= small * 9,
                    "{label}: K=50 {small}, K=200 {large}"
                );
            }
        });
    assert!(worker.is_ok_and(|w| w.join().is_ok()));
}
