//! The `wat` view (#662): the Wasm instructions whose origin lies inside
//! the subject (`Packages::instruction_origins`), per function, printed
//! so the excerpt reads by eye and stays put when unrelated code changes.
//!
//! - Functions print by name: the case's own without `app/main/`, an
//!   instance's body without its `#0`, a runtime helper without the
//!   module-order `#k` that tells helpers of one name apart. A generic
//!   instance adds its type arguments (`identity[i32]`), and a std
//!   function prints by its own name (`println`), or by its path when
//!   another function in the view has that name.
//! - Locals print by name: a parameter or a local by its source name
//!   (`b.x` for a struct field of a local of several values, `f.K` for
//!   the `K`th value of another), a parameter with a role by the role
//!   (`ctx`, `frame`, `env`, ...), and any other local as `t0`, `t1`, ...
//!   in the order the excerpt first names it.
//! - The releases at a function's exit come from where each place began:
//!   a local's binding statement, a temporary's instruction. The rest of
//!   the exit (the closing `end`, the result) comes from the whole body.
//! - A global prints by its binding's path or the runtime's name for it,
//!   static data by its address with a comment saying what it holds,
//!   and a type by its WAT signature.
//! - Memories are `buf`, `heap` and `stack`. Labels go; branch depths stay.
//! - Two different things that would print alike take `'1`, `'2`, ... in
//!   the order the view first names them.
//! - A function with any instruction in the subject also prints every
//!   instruction that has no source position (exit releases, the free of
//!   a temporary, inlined glue) under `;; (no span)`, so the excerpt
//!   hides nothing the function executes.
//! - The excerpt is a WAT module with only referenced imports. Source
//!   lines and omitted code are comments; control delimiters remain so
//!   a filtered body parses without pretending it validates.

use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use hd_driver::{FunctionOrigins, PositionPool, StaticData};

use super::{Build, Program};

/// The `wat` view of `p`: every function the case defines, emitted
/// without a `main` (`Goal::Fixture`), with each one's instructions from
/// inside the subject after its name; then the build's diagnostics, for
/// the target and level `at` names.
#[must_use]
pub fn wat_for(p: &Program, at: Build) -> String {
    // Build once: selection costs O(S log S + F log S), with O(S) space.
    let selected: Selected<'_> = p
        .helpers
        .iter()
        .map(|h| (unbounded(h), h.as_str()))
        .collect();
    let (prefix, case) = if at.std {
        ("std/rt_tests.stage_case/", super::own::STD_CASE.to_owned())
    } else {
        ("app/", p.main_file())
    };
    let built = super::inspection::build(p, at);
    let mut out = String::from("(module\n");
    if let Some(wasm) = &built.wasm {
        let mut module = Module::read(wasm);
        // Release name sections omit runtime helpers. Inspection retains their
        // names: use them for static vtable labels instead of feature-dependent
        // numeric function indices. One insertion per inspected function.
        for function in &built.instruction_origins {
            module
                .names
                .entry(function.index)
                .or_insert_with(|| function.name.clone());
        }
        let mut storage = String::new();
        let (stripped, shifts) = strip_custom(wasm);
        // Printed offsets are the stripped module's; origins are the
        // built module's, which may hold a custom section before its code
        // (a package host's interface schema).
        let original = |at: u64| {
            let k = shifts.partition_point(|s| s.0 <= at);
            at + k.checked_sub(1).map_or(0, |k| shifts[k].1)
        };
        let lines: BTreeMap<u64, String> = wasmprinter::Config::new()
            .offsets_and_lines(&stripped, &mut storage)
            .expect("the module prints")
            .filter_map(|(at, line)| Some((original(at?), line.trim().to_owned())))
            .collect();
        let missed = unemitted(&selected, &built.instruction_origins);
        if !missed.is_empty() {
            // A dev build of a release one tells an item it optimized away
            // from a name no build emits; it is built once for the case.
            let dev = at.release.then(|| {
                super::inspection::build(
                    p,
                    Build {
                        release: false,
                        ..at
                    },
                )
            });
            let functions = dev
                .as_ref()
                .unwrap_or(&built)
                .instruction_origins
                .as_slice();
            let unresolved = match &dev {
                Some(_) => {
                    let missed = missed.iter().map(|&h| (unbounded(h), h)).collect();
                    unemitted(&missed, functions)
                }
                None => missed.clone(),
            };
            let unknown: Vec<String> = unresolved
                .iter()
                .map(|name| unknown(name, functions))
                .collect();
            assert!(unknown.is_empty(), "{}", unknown.join("\n"));
            for name in missed {
                let _ = writeln!(out, "  ;; @helper {name}: inlined or removed by this build");
            }
        }
        let mut pool = PositionPool::default();
        let positions = built.positions(&mut pool);
        // Each function's excerpt, as tokens, before anything is named.
        let mut excerpts: Vec<(&FunctionOrigins, Instructions)> = Vec::new();
        for f in &built.instruction_origins {
            // Explicitly selected functions print whole; their callees
            // remain imports unless separately selected.
            let whole = selected_whole(&selected, f.item.as_deref(), &f.name);
            let item = match f.item.as_deref() {
                Some(item) if item.starts_with(prefix) => item,
                _ if whole => "",
                _ => continue,
            };
            let (start, end) = module.bodies[&f.index];
            let instructions: Vec<_> = f
                .instructions
                .iter()
                .map(|ins| {
                    let source = ins
                        .origin
                        .and_then(|o| positions.span(item, o))
                        .filter(|(file, _, _)| *file == case)
                        .map(|(_, lo, hi)| (lo as usize, hi as usize));
                    let at = start + u64::from(ins.offset);
                    (
                        source,
                        tokens(
                            lines.get(&at).map_or_else(
                                // An empty function prints on its header line,
                                // with no separate line for its implicit end.
                                || if at + 1 == end { "end" } else { "?" },
                                String::as_str,
                            ),
                            f,
                            &module,
                        ),
                    )
                })
                .collect();
            let kept = focused(p, instructions, whole);
            if !kept.is_empty() {
                excerpts.push((f, kept));
            }
        }
        let by_index: BTreeMap<u32, &FunctionOrigins> = built
            .instruction_origins
            .iter()
            .map(|f| (f.index, f))
            .collect();
        let func_name = |k: u32| {
            let name = by_index
                .get(&k)
                .map_or_else(|| module.name(k), |f| f.name.clone());
            let args = by_index.get(&k).map_or(&[][..], |f| &f.type_args[..]);
            function_names(&name, args)
        };
        let mut funcs = Names::default();
        for (f, kept) in &excerpts {
            funcs.see_as(f.index, func_name(f.index));
            for t in kept.iter().flat_map(|(_, ts)| ts) {
                if let Tok::Func(k) = t {
                    funcs.see_as(*k, func_name(*k));
                }
            }
        }
        let defined: BTreeSet<_> = excerpts.iter().map(|(f, _)| f.index).collect();
        let mut globals = Names::default();
        let mut memories = BTreeSet::new();
        let mut tables = BTreeSet::new();
        for (f, kept) in &excerpts {
            for t in kept.iter().flat_map(|(_, ts)| ts) {
                match t {
                    Tok::Global(g) => {
                        let name = f
                            .globals
                            .iter()
                            .find(|(k, _)| k == g)
                            .map_or_else(|| format!("global{g}"), |(_, n)| short_name(n));
                        globals.see(*g, name);
                    }
                    Tok::Memory(m) => {
                        memories.insert(*m);
                    }
                    Tok::Table(t) => {
                        tables.insert(*t);
                    }
                    _ => {}
                }
            }
        }
        for (k, _) in &funcs.seen {
            if !defined.contains(k) {
                let name = funcs.name(*k);
                let _ = writeln!(
                    out,
                    "  (import \"fixture\" {name:?} (func {}{}))",
                    id(&name),
                    module.signature(module.function_types[*k as usize])
                );
            }
        }
        for (k, _) in &globals.seen {
            let name = globals.name(*k);
            let ty = &module.globals[*k as usize];
            let ty = if ty.mutable {
                format!("(mut {})", ty.content_type)
            } else {
                ty.content_type.to_string()
            };
            let _ = writeln!(
                out,
                "  (import \"fixture\" {name:?} (global {} {ty}))",
                id(&name)
            );
        }
        for k in memories {
            let ty = &module.memories[k as usize];
            let max = ty.maximum.map_or(String::new(), |n| format!(" {n}"));
            let width = if ty.memory64 { " i64" } else { "" };
            let shared = if ty.shared { " shared" } else { "" };
            let name = memory_name(k);
            let _ = writeln!(
                out,
                "  (import \"fixture\" {name:?} (memory ${name}{width} {}{max}{shared}))",
                ty.initial
            );
        }
        for k in tables {
            let ty = &module.tables[k as usize];
            let _ = writeln!(
                out,
                "  (import \"fixture\" \"table{k}\" (table $table{k} {} {}))",
                ty.initial, ty.element_type
            );
        }
        for (f, kept) in &excerpts {
            // A lifted generic local function (`name#k`) is its own body.
            let sub = (f.name.rsplit_once('#'))
                .map(|(_, k)| {
                    k.chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                })
                .filter(|k| !k.is_empty());
            let tir = f
                .item
                .as_deref()
                .and_then(|i| {
                    (sub.as_ref())
                        .and_then(|k| built.own_text.get(&format!("{i}#{k}")))
                        .or_else(|| built.own_text.get(i))
                })
                .map_or("", |own| own.text.as_str());
            let mut locals = Locals::new(f, tir);
            for t in kept.iter().flat_map(|(_, ts)| ts) {
                if let Tok::Local(l) = t {
                    locals.see(*l);
                }
            }
            let ty = &module.types[module.function_types[f.index as usize] as usize];
            let _ = write!(out, "  (func {}", id(&funcs.name(f.index)));
            for (i, t) in ty.params().iter().enumerate() {
                let i = u32::try_from(i).expect("local index");
                locals.see(i);
                let _ = write!(out, " (param {} {t})", id(&locals.names.name(i)));
            }
            results(&mut out, ty.results());
            let mut declared: Vec<_> = locals
                .names
                .seen
                .iter()
                .map(|(k, _)| *k)
                .filter(|k| (*k as usize) >= ty.params().len())
                .collect();
            declared.sort_stable();
            for l in declared {
                let _ = write!(
                    out,
                    " (local {} {})",
                    id(&locals.names.name(l)),
                    module.locals[&f.index][l as usize]
                );
            }
            out.push('\n');
            let mut depth = 0usize;
            let mut source = None;
            let mut unspanned = false;
            for (at, toks) in kept {
                match at {
                    At::Source(lo) => {
                        let line = p.text[..*lo].bytes().filter(|b| *b == b'\n').count();
                        if source != Some(line) {
                            let text = p.text.lines().nth(line).unwrap_or_default();
                            let _ = writeln!(out, "    ;; {} | {text}", line + 1);
                            source = Some(line);
                        }
                        unspanned = false;
                    }
                    At::NoSpan => {
                        if !unspanned {
                            let _ = writeln!(out, "    ;; (no span)");
                            unspanned = true;
                        }
                        source = None;
                    }
                    At::Structure => {}
                }
                let first = toks.first();
                let closes = matches!(first, Some(Tok::Text(w)) if w == "end" || w == "else");
                let opens = matches!(first, Some(Tok::Text(w)) if w == "block" || w == "loop" || w == "if" || w == "else");
                if closes {
                    depth = depth.saturating_sub(1);
                }
                let words: Vec<String> = toks
                    .iter()
                    .map(|t| match t {
                        Tok::Text(w) => w.clone(),
                        Tok::Func(k) => id(&funcs.name(*k)),
                        Tok::Local(l) => id(&locals.names.name(*l)),
                        Tok::Global(g) => id(&globals.name(*g)),
                        Tok::Memory(m) => format!("${}", memory_name(*m)),
                        Tok::Table(t) => format!("$table{t}"),
                    })
                    .collect();
                let _ = writeln!(out, "    {}{}", "  ".repeat(depth), words.join(" "));
                if opens {
                    depth += 1;
                }
            }
            out.push_str("  )\n");
        }
        if excerpts.is_empty() {
            out.push_str("  ;; no code from the subject\n");
            for note in &built.fixture_notes {
                let _ = writeln!(out, "  ;; {}", note.replace("app.main.", ""));
            }
        }
    }
    for line in built.render().lines() {
        let _ = writeln!(out, "  ;; {line}");
    }
    out.push_str(")\n");
    out
}

type Instructions = Vec<(At, Vec<Tok>)>;
type SourceInstructions = Vec<(Option<(usize, usize)>, Vec<Tok>)>;

/// Where a kept instruction of an excerpt comes from.
enum At {
    /// The subject, at this source byte.
    Source(usize),
    /// No source position (an exit release, a temporary's free, inlined
    /// glue): printed under `;; (no span)` so the excerpt hides nothing
    /// a subject function executes.
    NoSpan,
    /// A control delimiter kept only so the excerpt parses.
    Structure,
}

fn delimiter(ts: &[Tok]) -> bool {
    matches!(ts.first(), Some(Tok::Text(w)) if matches!(w.as_str(), "block" | "loop" | "if" | "else" | "end"))
}

/// Keep the subject's instructions, every instruction of a subject
/// function with no source position, and only the control delimiters
/// needed to parse the excerpt. Omitted runs are comments, not code.
/// A `whole` function (a named runtime helper, which has no source
/// position) keeps every instruction.
fn focused(p: &Program, code: SourceInstructions, whole: bool) -> Instructions {
    let subject: Vec<bool> = code
        .iter()
        .map(|(span, _)| span.is_some_and(|(lo, hi)| p.inside(lo, hi)))
        .collect();
    let unspanned: Vec<bool> = if whole || subject.iter().any(|k| *k) {
        code.iter()
            .map(|(span, ts)| span.is_none() && !delimiter(ts))
            .collect()
    } else {
        vec![false; code.len()]
    };
    let mut keep: Vec<bool> = subject
        .iter()
        .zip(&unspanned)
        .map(|(s, u)| *s || *u)
        .collect();
    let mut stack = Vec::new();
    let mut function_end = None;
    for (i, (_, ts)) in code.iter().enumerate() {
        let op = ts.first().and_then(|t| {
            if let Tok::Text(w) = t {
                Some(w.as_str())
            } else {
                None
            }
        });
        match op {
            Some("block" | "loop" | "if") => stack.push((i, None)),
            Some("else") => {
                stack.last_mut().expect("an if").1 = Some(i);
            }
            Some("end") => {
                if let Some((start, otherwise)) = stack.pop() {
                    if keep[start..=i].iter().any(|k| *k) {
                        keep[start] = true;
                        keep[i] = true;
                        if let Some(otherwise) = otherwise {
                            keep[otherwise] = true;
                        }
                    }
                } else {
                    // The implicit function end becomes the func's `)`.
                    keep[i] = false;
                    function_end = Some(i);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut omitted = false;
    for (i, ((span, ts), keep)) in code.into_iter().zip(keep).enumerate() {
        if function_end == Some(i) {
            continue;
        }
        if keep {
            let at = match span {
                Some((lo, _)) if subject[i] => At::Source(lo),
                _ if unspanned[i] => At::NoSpan,
                _ => At::Structure,
            };
            out.push((at, ts));
            omitted = false;
        } else if !omitted {
            out.push((At::Structure, vec![Tok::Text(";; ...".into())]));
            omitted = true;
        }
    }
    if out
        .iter()
        .all(|(_, ts)| matches!(ts.first(), Some(Tok::Text(w)) if w == ";; ..."))
    {
        out.clear();
    }
    out
}

/// WAT supports quoted identifiers for source names containing spaces,
/// brackets or Unicode; ordinary identifier characters stay unquoted.
fn id(name: &str) -> String {
    if !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-./:<=>?@\\^_`|~".contains(&b))
    {
        format!("${name}")
    } else {
        format!("${name:?}")
    }
}

fn results(out: &mut String, types: &[wasmparser::ValType]) {
    if !types.is_empty() {
        out.push_str(" (result");
        for ty in types {
            let _ = write!(out, " {ty}");
        }
        out.push(')');
    }
}

/// One word of a printed instruction: text, or a function or local that
/// is named once the whole view is known.
enum Tok {
    Text(String),
    Func(u32),
    Local(u32),
    Global(u32),
    Memory(u32),
    Table(u32),
}

/// The words of `line`, one instruction as the printer wrote it with
/// indices, in function `f`: labels dropped, and globals, static data,
/// memories and types named.
fn tokens(line: &str, f: &FunctionOrigins, module: &Module) -> Vec<Tok> {
    // The printer's own comments: `;; label = @1` and `(;@1;)`.
    let mut text = line.split(";;").next().unwrap_or_default().to_owned();
    while let (Some(a), Some(b)) = (text.find("(;"), text.find(";)")) {
        if b < a {
            break;
        }
        text.replace_range(a..b + 2, "");
    }
    if text.trim() == ")" {
        // The body's final `end`.
        "end".clone_into(&mut text);
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some((&op, rest)) = words.split_first() else {
        return Vec::new();
    };
    let num = |w: &str| w.parse::<u32>().ok();
    let mut out = vec![Tok::Text(op.to_owned())];
    let memory = op.contains(".load") || op.contains(".store");
    match (op, rest) {
        ("local.get" | "local.set" | "local.tee", [l]) if num(l).is_some() => {
            out.push(Tok::Local(num(l).unwrap_or_default()));
            return out;
        }
        ("global.get" | "global.set", [g]) if num(g).is_some() => {
            let g = num(g).unwrap_or_default();
            out.push(Tok::Global(g));
            return out;
        }
        ("call" | "return_call" | "ref.func", [k]) if num(k).is_some() => {
            out.push(Tok::Func(num(k).unwrap_or_default()));
            return out;
        }
        ("i32.const", [c]) => {
            let at = c.parse::<i32>().ok().map(i32::cast_unsigned);
            if let Some((_, data)) = f.statics.iter().find(|(a, _)| Some(*a) == at) {
                out.push(Tok::Text((*c).to_owned()));
                out.push(Tok::Text(format!(";; &{}", static_label(data, module))));
                return out;
            }
        }
        _ => {}
    }
    let mut rest = rest.iter().peekable();
    if memory {
        let m = rest.peek().and_then(|w| num(w)).map_or(0, |m| {
            rest.next();
            m
        });
        out.push(Tok::Memory(m));
    } else if op.starts_with("memory.") {
        let count = if op == "memory.copy" { 2 } else { 1 };
        for _ in 0..count {
            let m = rest.peek().and_then(|w| num(w)).map_or(0, |m| {
                rest.next();
                m
            });
            out.push(Tok::Memory(m));
        }
    } else if op == "call_indirect" || op == "return_call_indirect" {
        let t = rest.peek().and_then(|w| num(w)).map_or(0, |t| {
            rest.next();
            t
        });
        out.push(Tok::Table(t));
    }
    let rest: Vec<&str> = rest.copied().collect();
    let mut k = 0;
    while k < rest.len() {
        // `(type N)`: the signature it names.
        if rest[k] == "(type"
            && let Some(t) = rest
                .get(k + 1)
                .and_then(|w| w.strip_suffix(')'))
                .and_then(num)
        {
            out.push(Tok::Text(module.signature(t).trim().to_owned()));
            k += 2;
            continue;
        }
        out.push(Tok::Text(rest[k].to_owned()));
        k += 1;
    }
    out
}

/// The linear backend's memories by index (`crates/hd_wasm/DESIGN.md` §23.2).
fn memory_name(m: u32) -> &'static str {
    match m {
        0 => "heap",
        1 => "buf",
        2 => "stack",
        _ => "memory?",
    }
}

/// What static data holds, as the view names it.
fn static_label(data: &StaticData, module: &Module) -> String {
    match data {
        StaticData::Bytes(b) => match std::str::from_utf8(b) {
            Ok(s) if !s.contains('\0') => format!("{s:?}"),
            _ => format!("bytes[{}]", b.len()),
        },
        StaticData::Named(n) => short_name(n),
        StaticData::VTable(slots) => {
            let names: Vec<String> = slots.iter().map(|k| short_name(&module.name(*k))).collect();
            format!("vtable[{}]", names.join(", "))
        }
    }
}

/// The `@helper` selectors, keyed by their [`unbounded`] form, each with
/// the text the case wrote.
type Selected<'a> = BTreeMap<String, &'a str>;

/// `@helpers` keeps its short runtime names and accepts an exact item
/// path for an ordinary function; it never expands a call graph.
fn selected_whole(selected: &Selected<'_>, item: Option<&str>, name: &str) -> bool {
    selector(item, name).is_some_and(|s| selected.contains_key(&s))
}

/// The `@helper` name of a function: its item path without its generic
/// parameters' bounds, or a runtime helper's short name without `rt:`.
fn selector(item: Option<&str>, name: &str) -> Option<String> {
    match item {
        Some(item) => Some(unbounded(item)),
        None => short_name(name).strip_prefix("rt:").map(str::to_owned),
    }
}

/// `path` without the bounds of the generic parameters it declares:
/// `impl[K < Eq & Hash, V] Map[K, V].keys` is `impl[K, V] Map[K, V].keys`.
/// A selector names its function by the parameters and the type, so a
/// relaxed or added bound changes no case's header. A bound is the text
/// from ` < ` to the next `,` or `]` at its own bracket depth. O(n).
fn unbounded(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    // The bracket depth a bound being skipped started at, if any.
    let mut skip: Option<u32> = None;
    let mut depth = 0u32;
    let mut rest = path;
    while let Some(c) = rest.chars().next() {
        if skip.is_none() && rest.starts_with(" < ") {
            skip = Some(depth);
            rest = &rest[3..];
            continue;
        }
        match c {
            '[' => depth += 1,
            ']' | ',' if skip == Some(depth) => skip = None,
            _ => {}
        }
        if c == ']' {
            depth = depth.saturating_sub(1);
        }
        if skip.is_none() {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The selectors no function of `functions` answers to, as the case wrote
/// them, in order. One pass over the functions, O(F log S).
fn unemitted<'a>(selected: &Selected<'a>, functions: &[FunctionOrigins]) -> Vec<&'a str> {
    let mut missed = selected.clone();
    for f in functions {
        if let Some(s) = selector(f.item.as_deref(), &f.name) {
            missed.remove(&s);
        }
    }
    missed.into_values().collect()
}

/// The optimal-string-alignment distance from `a` to `b` in characters, or
/// `None` past `limit`: rustc's `edit_distance`, with its early exit on the
/// lengths and its stripping of a common prefix and suffix. O(|a|·|b|)
/// time, three rows of the shorter name's length in space.
fn edit_distance(a: &str, b: &str, limit: usize) -> Option<usize> {
    let mut a: &[char] = &a.chars().collect::<Vec<_>>();
    let mut b: &[char] = &b.chars().collect::<Vec<_>>();
    if a.len() < b.len() {
        std::mem::swap(&mut a, &mut b);
    }
    let min = a.len() - b.len();
    if min > limit {
        return None;
    }
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    (a, b) = (&a[prefix..], &b[prefix..]);
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (a, b) = (&a[..a.len() - suffix], &b[..b.len() - suffix]);
    let mut before = vec![usize::MAX; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + sub);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cur[j] = cur[j].min(before[j - 2] + 1);
            }
        }
        [before, prev, cur] = [prev, cur, before];
    }
    let d = prev[b.len()];
    (d <= limit).then_some(d)
}

/// The report of a selector that names no emitted function, even in a dev
/// build (#2478): up to five names of the same member (`.take` of another
/// impl header), or within a third of its length on the whole path or its
/// last segment, nearest first. On a failure only: O(F) distances of
/// O(k²) each.
fn unknown(missed: &str, functions: &[FunctionOrigins]) -> String {
    let last = |s: &str| s.rsplit('/').next().unwrap_or(s).to_owned();
    let member = |s: &str| s.rsplit(['/', '.']).next().unwrap_or(s).to_owned();
    let near = |a: &str, b: &str| edit_distance(a, b, a.chars().count().max(3) / 3).is_some();
    let mut ranked: Vec<(usize, String)> = functions
        .iter()
        .filter_map(|f| selector(f.item.as_deref(), &f.name))
        .filter(|n| member(n) == member(missed) || near(missed, n) || near(&last(missed), &last(n)))
        .filter_map(|n| Some((edit_distance(missed, &n, usize::MAX)?, n)))
        .collect();
    ranked.sort_stable();
    ranked.dedup();
    let ranked: Vec<String> = ranked.into_iter().take(5).map(|(_, n)| n).collect();
    let near = if ranked.is_empty() {
        "no emitted function's name is near".to_owned()
    } else {
        format!("near: {}", ranked.join(", "))
    };
    format!("`@helper {missed}` names no function this build or its dev build emits; {near}")
}

/// A function's name without what changes with unrelated code or only
/// repeats the obvious: the case's own module path, an instance body's
/// `#0`, a helper's module-order `#k`.
fn short_name(name: &str) -> String {
    let name = name
        .strip_prefix("app/main/")
        .or_else(|| name.strip_prefix("std/rt_tests.stage_case/"))
        .unwrap_or(name);
    // A suspending body's part: `f#0.poll`.
    if let Some((base, part)) = name.split_once("#0.") {
        return format!("{base}.{part}");
    }
    if let Some((base, k)) = name.rsplit_once('#')
        && (k == "0" || (name.starts_with("rt:") && k.chars().all(|c| c.is_ascii_digit())))
    {
        return base.to_owned();
    }
    name.to_owned()
}

/// A function's names for the view, shortest first: a std function by
/// its own name (`println`, `List.push`), then by its path
/// (`std/console/println`); either with an instance's type arguments
/// (`identity[i32]`).
fn function_names(name: &str, args: &[String]) -> Vec<String> {
    let args = if args.is_empty() {
        String::new()
    } else {
        let args: Vec<String> = args.iter().map(|a| type_name(a)).collect();
        format!("[{}]", args.join(", "))
    };
    let full = format!("{}{args}", short_name(name));
    match full.strip_prefix("std/") {
        Some(rest) => {
            let own = rest.rsplit_once('/').map_or(rest, |(_, own)| own);
            vec![own.to_owned(), full.clone()]
        }
        None => vec![full],
    }
}

/// A type argument's printed name without the case's own module path:
/// `List[Body]`, not `List[main.Body]`.
fn type_name(printed: &str) -> String {
    let mut out = String::new();
    let mut path = String::new();
    let flush = |path: &mut String, out: &mut String| {
        let own = ["app.main.", "main.", "app."]
            .iter()
            .find_map(|m| path.strip_prefix(m))
            .unwrap_or(path);
        out.push_str(own);
        path.clear();
    };
    for c in printed.chars() {
        if c.is_alphanumeric() || c == '_' || c == '.' {
            path.push(c);
        } else {
            flush(&mut path, &mut out);
            out.push(c);
        }
    }
    flush(&mut path, &mut out);
    out
}

/// Names for things the view shows. Each thing has its texts, shortest
/// first, and prints by the first that no other thing in the view shares
/// at the same rank; things alike in every text take `'1`, `'2`, ... in
/// the order first seen.
#[derive(Default)]
struct Names {
    /// Each thing's texts, in the order first seen.
    seen: Vec<(u32, Vec<String>)>,
}

impl Names {
    fn see(&mut self, k: u32, text: String) {
        self.see_as(k, vec![text]);
    }

    fn see_as(&mut self, k: u32, texts: Vec<String>) {
        if !self.seen.iter().any(|(j, _)| *j == k) {
            self.seen.push((k, texts));
        }
    }

    fn name(&self, k: u32) -> String {
        let Some((_, texts)) = self.seen.iter().find(|(j, _)| *j == k) else {
            return format!("#{k}");
        };
        let at_rank = |ts: &[String], r: usize| ts.get(r).or(ts.last()).cloned();
        let ranks = self.seen.iter().map(|(_, ts)| ts.len()).max().unwrap_or(1);
        for r in 0..ranks {
            let text = at_rank(texts, r);
            let alike = self
                .seen
                .iter()
                .filter(|(_, ts)| at_rank(ts, r) == text)
                .count();
            if alike == 1 {
                return text.unwrap_or_default();
            }
        }
        let text = texts.last().cloned().unwrap_or_default();
        let alike: Vec<u32> = self
            .seen
            .iter()
            .filter(|(_, ts)| ts.last() == Some(&text))
            .map(|(j, _)| *j)
            .collect();
        let at = alike.iter().position(|j| *j == k).unwrap_or_default();
        format!("{text}'{}", at + 1)
    }
}

/// One function's local names.
struct Locals<'a> {
    f: &'a FunctionOrigins,
    /// Each emitted body's local names, after instantiation renumbers them.
    tir: BTreeMap<String, String>,
    names: Names,
    temps: usize,
}

impl<'a> Locals<'a> {
    fn new(f: &'a FunctionOrigins, tir: &str) -> Self {
        let tir = tir
            .lines()
            .filter_map(|l| l.trim().strip_prefix("local $"))
            .filter_map(|l| {
                let (k, rest) = l.split_once(' ')?;
                let name = rest.split(':').next()?.trim();
                (!name.is_empty() && !name.starts_with('$') && !name.starts_with('_'))
                    .then(|| (k.to_owned(), name.to_owned()))
            })
            .collect();
        Locals {
            f,
            tir,
            names: Names::default(),
            temps: 0,
        }
    }

    fn see(&mut self, l: u32) {
        if self.names.seen.iter().any(|(j, _)| *j == l) {
            return;
        }
        let known = self.f.locals.get(l as usize).cloned().flatten();
        let text = known.and_then(|n| match n.strip_prefix('$') {
            Some(tir) => {
                let (k, part) = tir
                    .split_once('.')
                    .map_or((tir, None), |(k, p)| (k, Some(p)));
                let name = self.tir.get(k)?;
                Some(part.map_or_else(|| name.clone(), |p| format!("{name}.{p}")))
            }
            None => Some(n),
        });
        let text = text.unwrap_or_else(|| {
            self.temps += 1;
            format!("t{}", self.temps - 1)
        });
        self.names.see(l, text);
    }
}

/// What the view reads from the module itself.
struct Module {
    /// Each defined function's body bounds, by function index.
    bodies: BTreeMap<u32, (u64, u64)>,
    /// Each function's name, from `name` or release `hd.names`, by index.
    names: BTreeMap<u32, String>,
    /// Each function type's signature, by type index.
    types: Vec<wasmparser::FuncType>,
    function_types: Vec<u32>,
    locals: BTreeMap<u32, Vec<wasmparser::ValType>>,
    globals: Vec<wasmparser::GlobalType>,
    memories: Vec<wasmparser::MemoryType>,
    tables: Vec<wasmparser::TableType>,
}

impl Module {
    fn read(wasm: &[u8]) -> Module {
        let mut module = Module {
            bodies: BTreeMap::new(),
            names: BTreeMap::new(),
            types: Vec::new(),
            function_types: Vec::new(),
            locals: BTreeMap::new(),
            globals: Vec::new(),
            memories: Vec::new(),
            tables: Vec::new(),
        };
        let mut imported = 0u32;
        let mut defined = 0u32;
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            match payload.expect("the module parses") {
                wasmparser::Payload::TypeSection(types) => {
                    for ty in types.into_iter_err_on_gc_types() {
                        let ty = ty.expect("a function type");
                        module.types.push(ty);
                    }
                }
                wasmparser::Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        let import = import.expect("an import");
                        match import.ty {
                            wasmparser::TypeRef::Func(t) => {
                                module
                                    .names
                                    .insert(imported, format!("{}/{}", import.module, import.name));
                                module.function_types.push(t);
                                imported += 1;
                            }
                            wasmparser::TypeRef::Global(t) => module.globals.push(t),
                            wasmparser::TypeRef::Memory(t) => module.memories.push(t),
                            wasmparser::TypeRef::Table(t) => module.tables.push(t),
                            _ => {}
                        }
                    }
                }
                wasmparser::Payload::FunctionSection(functions) => {
                    module
                        .function_types
                        .extend(functions.into_iter().map(|t| t.expect("function type")));
                }
                wasmparser::Payload::GlobalSection(globals) => {
                    module
                        .globals
                        .extend(globals.into_iter().map(|g| g.expect("global").ty));
                }
                wasmparser::Payload::MemorySection(memories) => {
                    module
                        .memories
                        .extend(memories.into_iter().map(|m| m.expect("memory")));
                }
                wasmparser::Payload::TableSection(tables) => {
                    module
                        .tables
                        .extend(tables.into_iter().map(|t| t.expect("table").ty));
                }
                wasmparser::Payload::CodeSectionEntry(body) => {
                    let index = imported + defined;
                    let range = body.range();
                    module.bodies.insert(index, (range.start, range.end));
                    let mut locals = module.types[module.function_types[index as usize] as usize]
                        .params()
                        .to_vec();
                    for local in body.get_locals_reader().expect("locals") {
                        let (n, ty) = local.expect("local type");
                        locals.extend(std::iter::repeat_n(ty, n as usize));
                    }
                    module.locals.insert(index, locals);
                    defined += 1;
                }
                wasmparser::Payload::CustomSection(c) => {
                    // Release's compact payload has the same index/name entries
                    // as a standard function-name map. Standard names take
                    // precedence regardless of custom-section order.
                    if c.name() == "hd.names"
                        && let Ok(names) = wasmparser::NameMap::new(wasmparser::BinaryReader::new(
                            c.data(),
                            c.data_offset(),
                        ))
                    {
                        for name in names.flatten() {
                            module
                                .names
                                .entry(name.index)
                                .or_insert_with(|| name.name.to_owned());
                        }
                    }
                    if let wasmparser::KnownCustom::Name(names) = c.as_known() {
                        for name in names {
                            if let Ok(wasmparser::Name::Function(map)) = name {
                                for n in map.into_iter().flatten() {
                                    module.names.insert(n.index, n.name.to_owned());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        module
    }

    fn name(&self, k: u32) -> String {
        self.names
            .get(&k)
            .cloned()
            .unwrap_or_else(|| format!("func{k}"))
    }

    fn signature(&self, t: u32) -> String {
        let ty = &self.types[t as usize];
        let mut out = String::new();
        if !ty.params().is_empty() {
            out.push_str(" (param");
            for p in ty.params() {
                let _ = write!(out, " {p}");
            }
            out.push(')');
        }
        results(&mut out, ty.results());
        out
    }
}

/// `wasm` without its custom sections, which follow the code, so the
/// printer writes every function, local and type by its index.
/// `wasm` without its custom sections, and per kept section after a
/// removed one, its start in the result and the bytes removed before it.
fn strip_custom(wasm: &[u8]) -> (Vec<u8>, Vec<(u64, u64)>) {
    let mut out = wasm[..8].to_vec();
    let mut shifts = Vec::new();
    let mut at = 8;
    while at < wasm.len() {
        let mut end = at + 1;
        let size = hd_base::leb::get(wasm, &mut end, 32).unwrap_or(0);
        end += usize::try_from(size).unwrap_or(0);
        if wasm[at] != 0 {
            let removed = at - out.len();
            if removed > 0 {
                shifts.push((out.len() as u64, removed as u64));
            }
            out.extend_from_slice(&wasm[at..end]);
        }
        at = end;
    }
    (out, shifts)
}

#[cfg(test)]
mod tests {
    use super::{
        Names, Selected, edit_distance, function_names, selected_whole, short_name, unbounded,
    };

    #[test]
    fn distance_counts_a_transposition_as_one_edit() {
        assert_eq!(edit_distance("cuont", "count", 1), Some(1));
        assert_eq!(edit_distance("kitten", "sitting", 3), Some(3));
        assert_eq!(edit_distance("kitten", "sitting", 2), None);
        assert_eq!(edit_distance("abc", "abcdef", 2), None);
        assert_eq!(edit_distance("", "ab", 2), Some(2));
        assert_eq!(edit_distance("τιμή", "τημή", 1), Some(1));
    }

    #[test]
    fn whole_function_selection_requires_an_exact_item_path() {
        let selected: Selected<'_> = ["enc", "std/hash/hash_integer"]
            .into_iter()
            .map(|h| (unbounded(h), h))
            .collect();
        assert!(selected_whole(&selected, None, "rt:enc#7"));
        assert!(selected_whole(
            &selected,
            Some("std/hash/hash_integer"),
            "std/hash/hash_integer#0",
        ));
        assert!(!selected_whole(&selected, None, "rt:dec#7"));
        assert!(!selected_whole(
            &selected,
            Some("app/main/enc"),
            "app/main/enc#0"
        ));
        assert!(!selected_whole(
            &selected,
            Some("app/main/hash_integer"),
            "app/main/hash_integer#0",
        ));
        assert!(!selected_whole(
            &selected,
            Some("std/hash/hash_integer_extra"),
            "std/hash/hash_integer_extra#0",
        ));
    }

    #[test]
    fn a_selector_names_a_function_whatever_its_bounds() {
        let keys = "std/collections.map/impl[K, V] Map[K, V].keys";
        assert_eq!(
            unbounded("std/collections.map/impl[K < Eq & Hash, V] Map[K, V].keys"),
            keys
        );
        assert_eq!(
            unbounded("std/collections.map/impl[K < Clone & Eq & Hash, V < Clone] Map[K, V].keys"),
            keys
        );
        assert_eq!(
            unbounded("std/iter/impl[I < Iterable[T], T < Clone] Iterator[T] for Chain[I].next"),
            "std/iter/impl[I, T] Iterator[T] for Chain[I].next"
        );
        assert_eq!(unbounded("std/hash/hash_integer"), "std/hash/hash_integer");
    }

    #[test]
    fn names_drop_what_moves_with_unrelated_code() {
        assert_eq!(short_name("app/main/step#0"), "step");
        assert_eq!(short_name("app/main/adder#1"), "adder#1");
        assert_eq!(short_name("app/main/wait#0.poll"), "wait.poll");
        assert_eq!(short_name("rt:release_ref#3"), "rt:release_ref");
        assert_eq!(short_name("std/rt.alloc/retain#0"), "std/rt.alloc/retain");
    }

    #[test]
    fn std_functions_print_by_their_own_name_unless_two_share_it() {
        let mut names = Names::default();
        names.see_as(1, function_names("std/console/println#0", &[]));
        names.see_as(
            2,
            function_names("app/main/identity#0", &["main.Body".to_owned()]),
        );
        names.see_as(
            3,
            function_names("std/list/len#0", &["List[app.main.Body]".to_owned()]),
        );
        assert_eq!(names.name(1), "println");
        assert_eq!(names.name(2), "identity[Body]");
        assert_eq!(names.name(3), "len[List[Body]]");
        names.see_as(4, function_names("app/main/println#0", &[]));
        assert_eq!(names.name(1), "std/console/println");
        assert_eq!(names.name(4), "println");
    }

    #[test]
    fn alike_names_number_in_the_order_first_seen() {
        let mut names = Names::default();
        names.see(9, "f".to_owned());
        names.see(4, "g".to_owned());
        names.see(2, "f".to_owned());
        names.see(9, "f".to_owned());
        assert_eq!(names.name(9), "f'1");
        assert_eq!(names.name(2), "f'2");
        assert_eq!(names.name(4), "g");
    }
}

#[cfg(test)]
mod compact_name_tests {
    use super::Module;

    fn section(wasm: &mut Vec<u8>, id: u8, data: &[u8]) {
        wasm.push(id);
        hd_base::leb::put(wasm, data.len() as u64);
        wasm.extend_from_slice(data);
    }

    fn name_map(names: &[(u32, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        hd_base::leb::put(&mut out, names.len() as u64);
        for &(index, name) in names {
            hd_base::leb::put(&mut out, u64::from(index));
            hd_base::leb::put(&mut out, name.len() as u64);
            out.extend_from_slice(name.as_bytes());
        }
        out
    }

    fn custom(wasm: &mut Vec<u8>, name: &str, data: &[u8]) {
        let mut out = Vec::new();
        hd_base::leb::put(&mut out, name.len() as u64);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        section(wasm, 0, &out);
    }

    fn module() -> Vec<u8> {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        section(&mut wasm, 1, &[1, 0x60, 0, 0]);
        section(&mut wasm, 3, &[2, 0, 0]);
        section(&mut wasm, 10, &[2, 2, 0, 0x0b, 2, 0, 0x0b]);
        wasm
    }

    #[test]
    fn compact_names_follow_the_function_across_index_changes() {
        for (index, names) in [
            (0, [(0, "rt:bytes_index_set"), (1, "app/main/other#0")]),
            (1, [(0, "app/main/other#0"), (1, "rt:bytes_index_set")]),
        ] {
            let mut wasm = module();
            custom(&mut wasm, "hd.names", &name_map(&names));
            let read = Module::read(&wasm);
            assert_eq!(read.name(index), "rt:bytes_index_set");
            assert_eq!(read.names.len(), 2);
        }
    }

    #[test]
    fn standard_names_win_in_either_section_order() {
        for standard_first in [true, false] {
            let mut wasm = module();
            let mut standard = Vec::new();
            section(&mut standard, 1, &name_map(&[(0, "rt:standard")]));
            for is_standard in [standard_first, !standard_first] {
                if is_standard {
                    custom(&mut wasm, "name", &standard);
                } else {
                    custom(&mut wasm, "hd.names", &name_map(&[(0, "rt:compact")]));
                }
            }
            assert_eq!(Module::read(&wasm).name(0), "rt:standard");
        }
    }

    #[test]
    fn absent_unknown_or_malformed_optional_names_keep_the_fallback() {
        let mut wasm = module();
        assert_eq!(Module::read(&wasm).name(1), "func1");
        custom(&mut wasm, "foreign.names", &name_map(&[(1, "foreign")]));
        assert_eq!(Module::read(&wasm).name(1), "func1");
        for malformed in [vec![0x80], vec![1, 1, 1, 0xff]] {
            let mut wasm = module();
            custom(&mut wasm, "hd.names", &malformed);
            assert_eq!(Module::read(&wasm).name(1), "func1");
        }
    }
}
