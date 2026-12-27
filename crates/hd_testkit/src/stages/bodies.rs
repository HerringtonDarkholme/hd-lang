//! What the `wat` view (`selfhost/src/cases/wat.hd`) asks of a build: its
//! functions, and the printed instructions of those that it shows.
//!
//! cost: each answer prints the module's code once.

use std::collections::BTreeMap;

use hd_driver::{FunctionOrigins, StaticData};
use serde::{Deserialize, Serialize};

use super::{Build, Program, inspection, own, spans};

/// A build, before the view knows what it shows.
#[derive(Serialize)]
struct Built<'a> {
    /// The printed lines before the first body; none without a module.
    lines: Option<Vec<&'a str>>,
    functions: Vec<Function<'a>>,
    notes: &'a [String],
    report: String,
}

#[derive(Serialize)]
struct Function<'a> {
    index: u32,
    name: &'a str,
    item: Option<&'a str>,
    type_args: &'a [String],
    /// Its first printed line.
    line: &'a str,
}

impl<'a> Function<'a> {
    fn of(f: &'a FunctionOrigins, line: &'a str) -> Self {
        Self {
            index: f.index,
            name: &f.name,
            item: f.item.as_deref(),
            type_args: &f.type_args,
            line,
        }
    }
}

/// A function whose body the view asks for.
#[derive(Deserialize)]
pub(super) struct Asked {
    /// Its place in `Built::functions`.
    place: usize,
    /// Where `Output::own_text` may have its body, the best first.
    bodies: Vec<String>,
}

#[derive(Serialize)]
struct Code<'a> {
    own_locals: &'a str,
    /// Each instruction as it prints, and the bytes of the case's text that
    /// it comes from.
    instructions: Vec<(&'a str, Option<(usize, usize)>)>,
    locals: &'a [Option<String>],
    statics: Vec<(u32, Static<'a>)>,
    globals: &'a [(u32, String)],
    own: &'a str,
}

#[derive(Serialize)]
enum Static<'a> {
    Bytes { bytes: &'a [u8] },
    Named { name: &'a str },
    Vtable { slots: &'a [u32] },
}

/// What `p` built as `at` is, as JSON.
pub(super) fn built(p: &Program, at: Build) -> Vec<u8> {
    let built = inspection::build(p, at);
    let printed = built.wasm.as_deref().map(Printed::of);
    let line = |index| printed.as_ref().map_or("", |p| p.body(index).1);
    let functions = built.instruction_origins.iter();
    json(&Built {
        lines: printed.as_ref().map(Printed::head),
        functions: functions.map(|f| Function::of(f, line(f.index))).collect(),
        notes: &built.fixture_notes,
        report: built.render(),
    })
}

/// The bodies of the functions `asked` of `p` built as `at`, as JSON.
///
/// # Panics
/// The build has no module.
pub(super) fn code(p: &Program, at: Build, asked: &[Asked]) -> Vec<u8> {
    let built = inspection::build(p, at);
    let printed = Printed::of(built.wasm.as_deref().expect("a build with functions"));
    let file = if at.std {
        own::STD_CASE.to_owned()
    } else {
        p.main_file()
    };
    let spans = spans::Spans::of(&built, &file);
    let code = |one: &Asked| {
        let f = &built.instruction_origins[one.place];
        let (start, _) = printed.body(f.index);
        let instructions = f.instructions.iter().map(|i| {
            let line = printed.lines.get(&(start + u64::from(i.offset)));
            let item = f.item.as_deref();
            let span = item.and_then(|item| spans.span(item, i.origin?));
            (line.map_or("", String::as_str), span)
        });
        let own = one.bodies.iter().find_map(|b| built.own_text.get(b));
        Code {
            own_locals: printed.own_locals(start),
            instructions: instructions.collect(),
            locals: &f.locals,
            statics: f.statics.iter().map(|(at, d)| (*at, data(d))).collect(),
            globals: &f.globals,
            own: own.map_or("", |own| &own.text),
        }
    };
    json(&asked.iter().map(code).collect::<Vec<_>>())
}

fn data(data: &StaticData) -> Static<'_> {
    match data {
        StaticData::Bytes(bytes) => Static::Bytes { bytes },
        StaticData::Named(name) => Static::Named { name },
        StaticData::VTable(slots) => Static::Vtable { slots },
    }
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("text and numbers are JSON")
}

/// The printed lines of a module by the bytes that they print.
struct Printed {
    lines: BTreeMap<u64, String>,
    /// Where each body starts, by its function's index.
    bodies: BTreeMap<u32, u64>,
}

impl Printed {
    fn of(wasm: &[u8]) -> Self {
        let mut storage = String::new();
        let lines: BTreeMap<u64, String> = wasmprinter::Config::new()
            .offsets_and_lines(to_data(wasm), &mut storage)
            .expect("the module prints")
            .filter_map(|(at, line)| Some((at?, line.trim().to_owned())))
            .collect();
        let bodies = lines
            .iter()
            .filter_map(|(at, line)| {
                let (index, _) = line.strip_prefix("(func (;")?.split_once(";)")?;
                Some((index.parse().ok()?, *at))
            })
            .collect();
        Self { lines, bodies }
    }

    fn head(&self) -> Vec<&str> {
        let end = self.bodies.values().min().copied().unwrap_or(u64::MAX);
        self.lines.range(..end).map(|(_, l)| l.as_str()).collect()
    }

    /// Where the body of a function starts, and its first line.
    fn body(&self, index: u32) -> (u64, &str) {
        let start = self.bodies[&index];
        (start, &self.lines[&start])
    }

    /// The line of the locals of the body at `start`, past its parameters.
    fn own_locals(&self, start: u64) -> &str {
        let next = self.lines.range(start + 1..).next();
        next.map(|(_, l)| l.as_str())
            .filter(|l| l.starts_with("(local "))
            .unwrap_or("")
    }
}

/// `wasm` up to the end of its code and data sections. The names come after
/// them, and a module without names prints each function, local and type by its
/// number.
fn to_data(wasm: &[u8]) -> &[u8] {
    let (mut at, mut end) = (8, wasm.len());
    while at < wasm.len() {
        let kept = matches!(wasm[at], 10 | 11);
        at += 1;
        let size = hd_base::leb::get(wasm, &mut at, 32).expect("a section's size");
        at += usize::try_from(size).expect("a section in memory");
        if kept {
            end = at;
        }
    }
    &wasm[..end]
}
