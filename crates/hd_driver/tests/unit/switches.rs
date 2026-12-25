//! The cost of branching once on equality chains of one integer (#2912):
//! a `match` on literals, an `if` / `else if` chain and a run of
//! `if x == C: return`, each `width` cases wide and nested `depth` deep.
//! Formation visits each test once and the lowering writes each case's
//! branch once, so the counted work is linear in the cases.

use std::fmt::Write as _;

use hd_project::MemorySources;

use crate::support::warm_std_store;
use hd_driver::*;

/// A program of the three forms, each `width` cases at each of `depth`
/// levels, the next level in the default.
fn source(width: u32, depth: u32) -> String {
    let mut s = String::new();
    // A `match` on literals: the next level is the `_` arm.
    writeln!(s, "fn by_match(x: i32) -> i32:").unwrap();
    for level in 0..depth {
        let pad = "    ".repeat(2 * level as usize + 1);
        writeln!(s, "{pad}match x + {level}:").unwrap();
        for k in 0..width {
            writeln!(s, "{pad}    {k} => {}", k + level).unwrap();
        }
        if level + 1 == depth {
            writeln!(s, "{pad}    _ => -1").unwrap();
        } else {
            writeln!(s, "{pad}    _ =>").unwrap();
        }
    }
    // An `if` / `else if` chain on a local: the next level is the `else`.
    writeln!(s, "\nfn by_if(x: i64) -> i64:").unwrap();
    for level in 0..depth {
        let pad = "    ".repeat(level as usize + 1);
        writeln!(s, "{pad}y{level} := x - {level}").unwrap();
        for k in 0..width {
            let word = if k == 0 { "if" } else { "else if" };
            writeln!(s, "{pad}{word} y{level} == {k}:\n{pad}    {}", k * 3).unwrap();
        }
        writeln!(s, "{pad}else:").unwrap();
        if level + 1 == depth {
            writeln!(s, "{pad}    -1").unwrap();
        }
    }
    // A run of `if x == C: return`: the next level follows a guard.
    writeln!(s, "\nfn by_return(x: u8, n: u32) -> u32:").unwrap();
    for level in 0..depth {
        let pad = "    ".repeat(level as usize + 1);
        writeln!(s, "{pad}if n > {level}:").unwrap();
        let pad = format!("{pad}    ");
        for k in 0..width.min(256) {
            writeln!(s, "{pad}if x == {k}:\n{pad}    return {}", k + level).unwrap();
        }
    }
    writeln!(s, "    0").unwrap();
    s.push_str(concat!(
        "\npub fn main() -> void $ Console:\n",
        "    println(\"${by_match(5)} ${by_if(7)} ${by_return(u8(9), u32(3))}\")\n",
    ));
    s
}

#[test]
fn equality_chains_branch_once_in_work_linear_in_their_cases() {
    let depth = 20;
    let mut measured = Vec::new();
    for width in [100, 1000] {
        let mut sources = MemorySources::default();
        let text = source(width, depth);
        sources.insert("main.hd", &text);
        let store = warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let (out, work) = hd_wasm::work::count_emission(|| {
            build_packages(
                &host,
                "switch_chains",
                &Packages {
                    level: OptLevel::Optimized,
                    build_profile: BuildProfile::Release,
                    ..Packages::default()
                },
                &Goal::Program {
                    entry: "main".into(),
                },
            )
        });
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert!(out.wasm.is_some());
        // Every case of the match and the `if` chain, and the run's 256
        // byte values, at each level.
        let cases = u64::from(depth * (2 * width + width.min(256)));
        eprintln!("switch chains {width}x{depth}: {cases} cases, {work} work");
        assert!(work >= cases, "{work} < {cases}");
        assert!(work <= 64 * cases, "{work} > 64 * {cases}");
        measured.push(work);
    }
    assert!(measured[1] <= 11 * measured[0], "{measured:?}");
}

/// The template of [`constant_arm_matches_compute_in_work_linear_in_their_arms`].
const SWITCH_VALUES: &str = include_str!("switch_values.hd");

/// `SWITCH_VALUES` with its copied functions `copies` times, each copy
/// renamed by its number and calling the one before, `main` the last.
fn switch_values(copies: u32) -> String {
    let (head, rest) = SWITCH_VALUES
        .split_once("# each copy\n")
        .expect("the template marks its copied functions");
    let (each, tail) = rest
        .split_once("# end of each copy\n")
        .expect("the template ends its copied functions");
    let mut s = head.to_owned();
    for k in 0..copies {
        let previous = match k {
            0 => "all_base".to_owned(),
            _ => format!("all_copy{}", k - 1),
        };
        s.push_str(
            &each
                .replace("{{COPY}}", &format!("copy{k}"))
                .replace("{{PREVIOUS}}", &previous),
        );
    }
    s.push_str(&tail.replace("{{LAST}}", &format!("copy{}", copies - 1)));
    s
}

/// A match whose arms are constants is computed from the tag (#3024),
/// with more arms than a `select` takes: 40 variants, mapped to a mask, a
/// line, and values that keep their table. Planning one visits each arm,
/// each case of its switch and each of at most 64 tags once, so the
/// counted work is linear in the matches. The work of std's own matches
/// and equality chains is the same at each size, so the bound is on the
/// work the added arms cost: the difference between the two sizes.
#[test]
fn constant_arm_matches_compute_in_work_linear_in_their_arms() {
    let mut measured = Vec::new();
    let mut counted = Vec::new();
    for copies in [100, 1000] {
        let mut sources = MemorySources::default();
        let text = switch_values(copies);
        sources.insert("main.hd", &text);
        let store = warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        // The optimizer plans each match, in work its own test counts
        // (`selfhost/src/opt/tag_map.hd`). The emitter plans again one
        // whose value it writes, and writes a plan's table.
        let ((out, emitted), planned) = hd_opt::tag_map::count_plans(|| {
            hd_wasm::work::count_emission(|| {
                build_packages(
                    &host,
                    "switch_values",
                    &Packages {
                        level: OptLevel::Optimized,
                        build_profile: BuildProfile::Release,
                        ..Packages::default()
                    },
                    &Goal::Program {
                        entry: "main".into(),
                    },
                )
            })
        });
        let work = planned + emitted;
        assert!(!out.diags.has_errors(), "{}", out.render());
        // One of a copy's three matches keeps its table, of 40 arms.
        let arms = u64::from(copies * 40);
        eprintln!("switch values x{copies}: {arms} arms, {work} work");
        assert!(work >= arms, "{work} < {arms}");
        measured.push(work);
        counted.push(arms);
    }
    let (added, more) = (measured[1] - measured[0], counted[1] - counted[0]);
    assert!(added <= 8 * more, "{added} > 8 * {more}: {measured:?}");
    assert!(measured[1] <= 11 * measured[0], "{measured:?}");
}
