//! Programs of a chosen size, for the driver's tests that ask how a cost
//! grows with it (`crates/hd_driver/tests/all/pathological.rs`). Each shape
//! once cost more than its size (#1531). The programs of the scale check
//! are in `tools/src/metrics_scale_checks.hd` and
//! `tools/src/metrics_scale_builds.hd`.

use std::fmt::Write as _;

use hd_project::MemorySources;

/// A trait and `n` generic structs, each implementing it by calling the
/// method through its parameter's bound: review F11's shape, where each
/// body's init facts listed every impl method of the module.
#[must_use]
pub fn bound_dispatch_impls(n: usize) -> String {
    let mut s = String::from("trait Get:\n    fn get(&self) -> i32\n");
    for i in 0..n {
        let _ = write!(
            s,
            "\nstruct W{i}[A]:\n    v: A\n\nimpl[A < Get] Get for W{i}[A]:\n    fn get(&self) -> i32: self.v.get()\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// A trait, `n` structs implementing it, and `n` functions each calling
/// it through a trait value: #1936's trait-value form.
#[must_use]
pub fn trait_value_dispatch_impls(n: usize) -> String {
    let mut s = String::from("trait Get:\n    fn get(&self) -> i32\n");
    for i in 0..n {
        let _ = write!(
            s,
            "\nstruct W{i}:\n    v: i32\n\nimpl Get for W{i}:\n    fn get(&self) -> i32: self.v\n\nfn call{i}(g: &dyn Get) -> i32: g.get()\n"
        );
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"0\")\n");
    s
}

/// `n` functions of one line.
#[must_use]
pub fn small_functions(n: usize) -> String {
    let mut source = String::new();
    for i in 0..n {
        let _ = writeln!(source, "pub fn add{i:04}(x: i32) -> i32: x + 1");
    }
    source
}

/// What each module of [`module_chain`] holds beside its one function.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Nothing,
    /// A trait whose method every module names alike.
    ATrait,
    /// An implementation of one shared trait at its own argument.
    AnImplementation,
    /// An implementation of a trait of its own, and a call of its method.
    ItsOwnTrait,
}

/// `n` modules, each calling the one before.
#[must_use]
pub fn module_chain(n: usize, holds: Holds) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("src/main.hd", "pub fn main() -> void:\n    pass\n");
    let shared = matches!(holds, Holds::AnImplementation);
    let own = matches!(holds, Holds::ItsOwnTrait);
    if shared || own {
        let mut text = String::new();
        for i in 0..if shared { 1 } else { n } {
            let name = if shared { String::new() } else { i.to_string() };
            let _ = writeln!(
                text,
                "pub trait Pick{name}[T]:\n    fn pick{name}(self) -> T\n"
            );
        }
        text.push_str("pub struct Receiver:\n    pub n: i32\n");
        src.insert("src/definitions.hd", &text);
    }
    for i in 0..n {
        let name = if own { i.to_string() } else { String::new() };
        let mut text = String::new();
        if shared || own {
            let _ = writeln!(text, "use pkg.definitions.{{Pick{name}, Receiver}}");
        }
        if i == 0 {
            text.push_str("pub fn step() -> i32:\n    +1\n");
        } else {
            let _ = writeln!(
                text,
                "use pkg.m{}.step as previous\n\npub fn step() -> i32:\n    previous() + 1",
                i - 1
            );
        }
        if matches!(holds, Holds::ATrait) {
            text.push_str("\npub trait ContextLabel:\n    fn context_label(self) -> i32\n");
        }
        if shared || own {
            let _ = writeln!(
                text,
                "\npub struct Product:\n    pub id: i32\n\nimpl Pick{name}[Product] for Receiver:\n    fn pick{name}(self) -> Product:\n        Product {{ id: self.n }}"
            );
        }
        if own {
            let _ = writeln!(
                text,
                "\npub fn picked() -> Product:\n    Receiver {{ n: 1 }}.pick{name}()"
            );
        }
        src.insert(&format!("src/m{i}.hd"), &text);
    }
    src
}

/// `n` names passing on one registered value, and `n - 1` fresh values that
/// nothing registers.
#[must_use]
pub fn disposable_aliases(n: usize) -> String {
    let mut s = String::from(
        "use std.ops.Disposable\n\nstruct Guard:\n    id: i32\n\nimpl Disposable for Guard:\n    fn dispose(&mut self) -> void:\n        pass\n\nfn open() -> Result[Guard, i32]:\n    .Ok(Guard { id: +1 })\n\nfn chain() -> Result[void, i32]:\n    using managed = open()?\n    alias_0 := managed\n",
    );
    for i in 1..n {
        let _ = writeln!(
            s,
            "    alias_{i} := alias_{}\n    fresh_{i} := open()?\n    _ := fresh_{i}.id",
            i - 1
        );
    }
    let _ = writeln!(s, "    _ := alias_{}.id\n    .Ok(())", n - 1);
    s
}

/// A generic struct instantiated `n` deep through a generic function, on
/// an integer literal.
#[must_use]
pub fn generic_nest(n: usize) -> String {
    format!(
        "struct W[T]:\n    v: T\n\nfn wrap[T](x: T) -> W[T]: W {{ v: x }}\n\npub fn main() -> void $ Console:\n    let t = +0\n    w := {}t{}\n    t = w{}\n    println(\"$t\")\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".v".repeat(n)
    )
}

/// `n` functions, each with facts of every kind that a lint reads.
#[must_use]
pub fn linted_bodies(n: usize) -> String {
    let (shared, body) = include_str!("programs/linted_bodies.hd")
        .split_once("# body\n")
        .unwrap_or_default();
    let bodies = (0..n).map(|i| body.replace("f_0", &format!("f_{i}")));
    shared.to_owned() + &bodies.collect::<String>()
}
