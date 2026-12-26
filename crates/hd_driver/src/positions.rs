//! Anchors to source lines (`docs/compiler/back-half.md` §13.8 "Positions", `crates/hd_wasm/DESIGN.md`
//! §15.9). A linked module's `hd.lines` names a call by its anchor: an
//! item's stable path and a TIR instruction index in that item's body. The
//! anchor is resolved against the current sources only when a panic's
//! frames are printed (`cli.test.report.frame`): the module's `check`
//! entry gives the instruction's syntax node and the node's frame site,
//! its code line and the newlines past that line's start
//! (`selfhost/src/check/frames.hd`), and the file's skim gives the code
//! line's line. So a comment edit above a panic moves the line it reports,
//! and nothing compiled or cached; and a warm run's positions decode no body's
//! tables and parse no file (#2423). An entry without sites falls back to
//! a parse of the file the run read.
//!
//! A frame names its function as hd names it, not by its stable path: a
//! module's path as its declarations print (trait.typeid.name.*), then the
//! function, a method after its type's name with no generic arguments
//! (`std.collections.List.remove`), and a test case's body as
//! `test "NAME"`. The module carries its printed path, so the line table
//! keeps stable paths and a release build's `hd.names` names the same.

use hd_base::HashMap;
use std::sync::{Arc, OnceLock};

use hd_base::wire::Reader;
use hd_base::{BuildProfile, FileId, Hash128, NodeIdx};
use hd_iface::Src;
use hd_syntax::{Parse, parse};
use hd_tir::BodyKind;
use hd_tir::body::Stored;

/// What resolves anchors for one built program: each of its modules, by
/// module path, with the path its frames print; and its test cases'
/// registered names, by their bodies' stable paths.
pub struct Positions {
    pub(crate) modules: Vec<(String, String, Arc<ModuleSource>)>,
    pub(crate) tests: HashMap<String, String>,
    /// Each module's place in `modules`, by module path, the first of
    /// equal paths: one probe per item's module, not a scan of them all.
    index: HashMap<String, usize>,
}

/// One body's anchors ([`Positions::body`]): its module's source and
/// read form, found once for all of the body's instructions.
pub struct BodyAt<'p> {
    source: &'p ModuleSource,
    module: &'p Module,
    body: &'p Body,
}

/// The modules of the programs one command builds, each kept once: the
/// unit-test program, every integration test and every doc test read the
/// same std modules, which are kept and decoded once for all of them.
#[derive(Default)]
pub struct PositionPool {
    by_path: HashMap<String, Vec<Arc<ModuleSource>>>,
}

/// One module as a run saw it: its file, text and `check` entry. Nothing
/// is read, decoded or parsed until an anchor of the module is asked for,
/// and then once: a warm run reads no text for its positions
/// (`crates/hd_cache/DESIGN.md` §5.5).
pub struct ModuleSource {
    pub file: String,
    /// The hash of its text, which tells two runs' versions apart.
    pub hash: Hash128,
    /// Its text: module `index` of `texts`.
    pub texts: crate::Texts<'static>,
    pub index: usize,
    pub check: Option<Arc<[u8]>>,
    pub input: Arc<ModuleInput>,
    pub read: OnceLock<Option<Module>>,
}

/// Source data the build already read. Missing parses and bodies remain lazy:
/// a warm link need not decode TIR or parse modules solely to retain them.
#[derive(Default)]
pub struct ModuleInput {
    /// Check entries contain both configured bodies. The linked program
    /// uses just one of them, selected by this profile.
    pub profile: BuildProfile,
    pub parse: Option<Arc<Parse>>,
    /// The LF line each of the file's code lines starts (its skim's),
    /// which the frame sites a `check` entry stores are relative to.
    pub code_lines: Option<Arc<[u32]>>,
}

/// One module, read: its bodies, by item path, and the parse of its text,
/// made only when a body without stored sites or a span asks for it.
pub struct Module {
    pub bodies: HashMap<String, Body>,
    pub parse: OnceLock<Arc<Parse>>,
    /// LF line starts, shared by every anchor lookup in this module that
    /// reads the parse. The lexer also records bare CR lines; positions
    /// have always counted LF.
    pub line_starts: OnceLock<Vec<u32>>,
}

/// A body of a module: its syntax node per instruction, and its name in
/// the module (`List.remove`), from the module's frame-name record.
#[derive(Clone)]
pub struct Body {
    pub syn: Arc<[NodeIdx]>,
    pub name: String,
    /// The body of a `@track_caller` function, whose frames a panic's
    /// frame list leaves out (`fn.caller.frames`).
    pub hidden: bool,
    /// Its operations whose `usize` type is a literal's default, by
    /// instruction, each with the name of the local it reads.
    pub fallback: Arc<[(u32, Option<String>)]>,
    /// Each syntax node its instructions name, sorted, with the 1-based
    /// LF line where its frame stands ([`site`]) in the current text,
    /// from the module's `check` entry and the skim's code lines; `None`
    /// when either is missing, and then the module's parse answers.
    pub sites: Option<Arc<[(u32, u32)]>>,
}

impl Body {
    /// The locations that the stored body `at` holds. The nodes of a derived
    /// instance belong to its template's source (#311); `derived` says that it
    /// is one, else its kind does.
    fn of(at: &Stored<'_>, derived: Option<bool>) -> Option<Self> {
        let derived = derived.unwrap_or(at.kind == BodyKind::DeriveInstance);
        Some(Self {
            syn: if derived {
                Arc::from([])
            } else {
                Arc::from(at.nodes()?)
            },
            name: String::new(),
            hidden: false,
            fallback: Arc::from(at.fallback()?),
            sites: None,
        })
    }
}

impl ModuleSource {
    fn text(&self) -> &Arc<str> {
        self.texts
            .get(self.index)
            .unwrap_or_else(|| crate::texts::empty())
    }
}

impl PositionPool {
    /// The pool's module of `path` with this file, text (by its hash) and
    /// entry, added when the pool has none.
    fn module(
        &mut self,
        path: &str,
        file: &str,
        (hash, texts, index): (Hash128, &crate::Texts<'static>, usize),
        check: Option<&Arc<[u8]>>,
        input: &Arc<ModuleInput>,
    ) -> Arc<ModuleSource> {
        let same = self.by_path.entry(path.to_owned()).or_default();
        if let Some(m) = same.iter().find(|m| {
            m.file == file
                && m.hash == hash
                && m.input.profile == input.profile
                && m.check.as_deref() == check.map(|c| &**c)
        }) {
            return Arc::clone(m);
        }
        let m = Arc::new(ModuleSource {
            file: file.to_owned(),
            hash,
            texts: texts.clone(),
            index,
            check: check.cloned(),
            input: Arc::clone(input),
            read: OnceLock::new(),
        });
        same.push(Arc::clone(&m));
        m
    }
}

impl Positions {
    pub(crate) fn new(pool: &mut PositionPool, output: &crate::Output) -> Self {
        let modules = output
            .modules
            .iter()
            .enumerate()
            .filter_map(|(m, path)| {
                // A skimmed module's hash comes from its skim, so its text
                // is read only when one of its anchors is asked for.
                let hash = output
                    .source_hashes
                    .get(m)
                    .copied()
                    .flatten()
                    .or_else(|| Some(hd_base::hash128(output.texts.get(m)?.as_bytes())))?;
                let source = pool.module(
                    path,
                    output.files.get(m)?,
                    (hash, &output.texts, m),
                    output.checks.get(m).and_then(Option::as_ref),
                    output.position_inputs.get(m)?,
                );
                Some((path.clone(), output.printed.get(m)?.clone(), source))
            })
            .collect();
        Self::of(modules, output.test_bodies.iter().cloned().collect())
    }

    /// Positions over `modules` (module path, printed path, source) and
    /// the test cases' names `tests`.
    pub(crate) fn of(
        modules: Vec<(String, String, Arc<ModuleSource>)>,
        tests: HashMap<String, String>,
    ) -> Self {
        let mut index = HashMap::default();
        for (k, (path, ..)) in modules.iter().enumerate() {
            index.entry(path.clone()).or_insert(k);
        }
        Self {
            modules,
            tests,
            index,
        }
    }

    /// The body of the item with stable path `item`, with its module, or
    /// `None` when the run has no such body.
    #[must_use]
    pub fn body(&self, item: &str) -> Option<BodyAt<'_>> {
        let (_, source) = self.module_of(item)?;
        let module = source.module()?;
        let body = module.bodies.get(item)?;
        Some(BodyAt {
            source,
            module,
            body,
        })
    }

    /// The package-relative file and 1-based line of instruction `inst` in
    /// the body of the item with stable path `item` (`pkg/mod/f`, the path
    /// a function's name holds), or `None` when the run has no such body.
    /// A call uses the end of its argument list; other instructions use
    /// the start of their source expression.
    #[must_use]
    pub fn line(&self, item: &str, inst: u32) -> Option<(&str, u32)> {
        self.body(item)?.line(inst)
    }

    /// Entry-generated count code has no source expression. Locate it at
    /// the first source instruction of its body, like a function prologue.
    #[cfg(feature = "checked-report")]
    pub(crate) fn entry_line(&self, item: &str) -> Option<(&str, u32)> {
        let (_, source) = self.module_of(item)?;
        let body = source.module()?.bodies.get(item)?;
        (0..body.syn.len())
            .filter_map(|i| self.line(item, u32::try_from(i).ok()?))
            .min_by_key(|(_, line)| *line)
    }

    /// The byte span of instruction `inst` of the body of the item with
    /// stable path `item` in its file's text, with the package-relative
    /// file, or `None` when the run has no such body or the instruction no
    /// source position: what the stage fixtures (`hd_testkit::stages`)
    /// filter a TIR view by.
    #[must_use]
    pub fn span(&self, item: &str, inst: u32) -> Option<(&str, u32, u32)> {
        let (_, source) = self.module_of(item)?;
        let node = *source.module()?.bodies.get(item)?.syn.get(inst as usize)?;
        self.node_span(item, node)
    }

    /// The file and byte span of syntax node `node` of the module that
    /// holds the item with stable path `item`: where an instruction of a
    /// body rewritten after checking stands, by its own `syn` column.
    #[must_use]
    pub fn node_span(&self, item: &str, node: NodeIdx) -> Option<(&str, u32, u32)> {
        let (_, source) = self.module_of(item)?;
        let parse = source.parse(source.module()?);
        if node == NodeIdx::NONE || node.idx() >= parse.tree.len() {
            return None;
        }
        let src = Src {
            parse,
            text: source.text(),
            file: FileId::from_raw(0),
        };
        let s = src.span(parse.tree.node(node));
        Some((source.file.as_str(), s.lo, s.hi))
    }

    /// Whether instruction `inst` of the body of `item` is an operation
    /// whose `usize` type is a literal's default
    /// (`flow.panic.report.fallback`): `Some` with the name of the local
    /// it reads, when it reads one.
    #[must_use]
    pub fn fallback(&self, item: &str, inst: u32) -> Option<Option<&str>> {
        self.body(item)?.fallback(inst)
    }

    /// The function a frame in the body of the item with stable path
    /// `item` names (`cli.test.report.frame`): a test case's body by its
    /// registered name, as `test "sums prices"`, any other body by its
    /// module's printed path and its name in the module, as
    /// `shop.cart.total` or `std.collections.List.remove`. A body the
    /// run did not check keeps its stable path.
    #[must_use]
    pub fn name(&self, item: &str) -> String {
        if let Some(case) = self.tests.get(item) {
            return format!("test {}", quoted(case));
        }
        let Some((printed, source)) = self.module_of(item) else {
            return item.to_owned();
        };
        match source.module().and_then(|m| m.bodies.get(item)) {
            None => item.to_owned(),
            Some(b) if printed.is_empty() => b.name.clone(),
            Some(b) => format!("{printed}.{}", b.name),
        }
    }

    /// Whether frames in the body of the item with stable path `item` are
    /// left out of a panic's frame list: a `@track_caller` function's body,
    /// so the list names its caller (`fn.caller.frames`).
    #[must_use]
    pub fn hidden(&self, item: &str) -> bool {
        self.module_of(item)
            .and_then(|(_, source)| source.module())
            .and_then(|m| m.bodies.get(item))
            .is_some_and(|b| b.hidden)
    }

    /// The module that declares an item, from its stable path: the package,
    /// then the module's segments, then the item (`PathTable::print`). A
    /// package's root module has no segment of its own. The module comes
    /// with the path its frames print.
    fn module_of(&self, item: &str) -> Option<(&str, &ModuleSource)> {
        let (package, rest) = item.split_once('/')?;
        let find = |path: &str| {
            crate::work::position_module_probe();
            let (_, printed, m) = &self.modules[*self.index.get(path)?];
            Some((printed.as_str(), &**m))
        };
        rest.split_once('/')
            .and_then(|(module, _)| find(&[package, module].join(".")))
            .or_else(|| find(package))
    }
}

impl<'p> BodyAt<'p> {
    /// The package-relative file and 1-based line of the body's
    /// instruction `inst`, as [`Positions::line`].
    #[must_use]
    pub fn line(&self, inst: u32) -> Option<(&'p str, u32)> {
        let (source, module) = (self.source, self.module);
        let node = *self.body.syn.get(inst as usize)?;
        if let Some(sites) = &self.body.sites {
            let i = sites.binary_search_by_key(&node.raw(), |s| s.0).ok()?;
            return Some((source.file.as_str(), sites[i].1));
        }
        let text = source.text();
        let at = site(source.parse(module), text, node)? as usize;
        let line = u32::try_from(
            module
                .line_starts
                .get_or_init(|| text_line_starts(text))
                .partition_point(|&start| start as usize <= at.min(text.len())),
        )
        .ok()?;
        Some((source.file.as_str(), line))
    }

    /// Whether the body's frames are left out, as [`Positions::hidden`].
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.body.hidden
    }

    /// The literal's default of instruction `inst`, as
    /// [`Positions::fallback`].
    #[must_use]
    pub fn fallback(&self, inst: u32) -> Option<Option<&'p str>> {
        let fallback: &'p [(u32, Option<String>)] = &self.body.fallback;
        let at = fallback.binary_search_by_key(&inst, |r| r.0).ok()?;
        Some(fallback[at].1.as_deref())
    }
}

impl ModuleSource {
    /// The module, read on its first use.
    fn module(&self) -> Option<&Module> {
        self.read.get_or_init(|| self.read()).as_ref()
    }

    /// The parse of the module's text: the build's, else parsed on first
    /// use.
    fn parse<'m>(&self, module: &'m Module) -> &'m Arc<Parse> {
        module.parse.get_or_init(|| {
            self.input
                .parse
                .clone()
                .unwrap_or_else(|| Arc::new(parse(self.text().as_bytes())))
        })
    }

    /// Reads the module's bodies' locations from its `check` entry, from each
    /// body's stored form's locations alone ([`Stored`]). The entry's frame
    /// names (section 7) list the bodies' paths in its bodies' order
    /// (section 3).
    fn read(&self) -> Option<Module> {
        let sections = crate::split_sections(self.check.as_ref()?)?;
        let (rows, sites) = read_frames(sections.get(7)?)?;
        let mut bodies = HashMap::default();
        let mut r = Reader::new(sections.get(3)?);
        // Cost: consume the parallel columns in body order, once. A path
        // identifies a frame in the linked program, not a unique row of
        // the check entry: both @cfg profiles can have the same path.
        let count = r.count();
        for (i, row) in rows.into_iter().take(count).enumerate() {
            r.hash();
            let bytes = r.blob();
            if !r.ok() {
                break;
            }
            let Some((path, name, flags)) = row else {
                continue;
            };
            let profile = flags & !HIDDEN;
            if profile != 0 && profile != profile_flag(self.input.profile) {
                continue;
            }
            // A bad length-delimited body cannot invalidate later rows.
            let marked = sites.as_ref().and_then(|s| s.get(i)).map(|s| s.0);
            let Some(mut body) = Stored::of(bytes).and_then(|at| Body::of(&at, marked)) else {
                continue;
            };
            if let (Some(lines), Some(sites)) = (
                &self.input.code_lines,
                sites.as_ref().and_then(|s| s.get(i)),
            ) {
                body.sites = sites
                    .1
                    .iter()
                    .map(|&(node, k, newlines)| {
                        let start = if k == RAW { 0 } else { *lines.get(k as usize)? };
                        Some((node, start.checked_add(newlines)?.checked_add(1)?))
                    })
                    .collect();
            }
            body.name = name;
            body.hidden = flags & HIDDEN != 0;
            // An unexpected duplicate cannot overwrite a valid earlier row.
            bodies.entry(path).or_insert(body);
        }
        Some(Module {
            bodies,
            parse: OnceLock::new(),
            line_starts: OnceLock::new(),
        })
    }
}

/// Where a frame in syntax node `node` of a module stands, as a byte
/// offset in its text: a call at the end of its argument list, where it
/// panics after evaluating them, a trailing callback's call at the end of
/// its header, any other node at its start. `None` for no node.
pub fn site(parse: &Parse, text: &str, node: NodeIdx) -> Option<u32> {
    if node == NodeIdx::NONE || node.idx() >= parse.tree.len() {
        return None;
    }
    let src = Src {
        parse,
        text,
        file: FileId::from_raw(0),
    };
    let node = parse.tree.node(node);
    // A trailing callback has its own body positions; the invocation
    // is located at the end of its header, before that callback.
    let at = if node.kind() == hd_syntax::SyntaxKind::TrailingCallExpr {
        node.children().next().unwrap_or(node)
    } else {
        node
    };
    let span = src.span(at);
    Some(
        if matches!(
            node.kind(),
            hd_syntax::SyntaxKind::CallExpr | hd_syntax::SyntaxKind::TrailingCallExpr
        ) {
            span.hi.saturating_sub(1).max(span.lo)
        } else {
            span.lo
        },
    )
}

/// In a stored frame site, which is a code line by its index in the file's
/// and the newlines from that line's start to the site (`CodeLines.site` of
/// `selfhost/src/check/code_lines.hd`): the site lies before the first code
/// line, and its newlines count from the text's start.
const RAW: u32 = u32::MAX;

/// The LF line starts of `text`: its start, and each byte after a `\n`,
/// as the lexer's line starts give them, without a parse.
#[must_use]
pub fn text_line_starts(text: &str) -> Vec<u32> {
    std::iter::once(0)
        .chain(
            text.bytes()
                .enumerate()
                .filter(|&(_, b)| b == b'\n')
                .filter_map(|(i, _)| u32::try_from(i + 1).ok()),
        )
        .collect()
}

// The existing byte holds the hidden bit and, for configured bodies,
// the profile that uses this row. Ordinary rows keep their encoding.
pub(crate) const HIDDEN: u8 = 1;

fn profile_flag(profile: BuildProfile) -> u8 {
    match profile {
        BuildProfile::Checked => 2,
        BuildProfile::Release => 4,
    }
}

/// Each body's frame name row: its path, its name, and whether its frames
/// are left out, with the optional profile in the same flags byte.
pub type FrameRows = Vec<Option<(String, String, u8)>>;

/// Each body's frame sites, in the bodies' order: whether it is a derived
/// instance, whose nodes belong to its template's source and name no
/// site, and its syntax nodes, sorted, each with where its frame stands
/// ([`site`]) by its code line.
pub type FrameSites = Vec<(bool, Vec<(u32, u32, u32)>)>;

/// The section 7 of a `check` entry (`write_frames` of
/// `selfhost/src/check/frames.hd`), in the order of its bodies: each body's path, its name, and whether its frames are
/// left out; and the frame sites that follow them when the entry has them.
pub(crate) fn read_frames(bytes: &[u8]) -> Option<(FrameRows, Option<FrameSites>)> {
    let mut r = Reader::new(bytes);
    let mut rows = Vec::new();
    let count = r.count();
    if !r.ok() {
        return None;
    }
    for _ in 0..count {
        // A bad string still has a length. Consume all segments so the
        // next row remains aligned with its body and sites.
        let path = std::str::from_utf8(r.blob()).ok();
        let mut name = String::new();
        let mut valid = true;
        for i in 0..r.count() {
            if i != 0 {
                name.push('.');
            }
            match std::str::from_utf8(r.blob()) {
                Ok(segment) => name.push_str(segment),
                Err(_) => valid = false,
            }
        }
        let flags = r.u8();
        if !r.ok() {
            // A truncated row has no reliable successor. Earlier names
            // still work with the parse fallback for missing sites.
            return Some((rows, None));
        }
        rows.push(path.filter(|_| valid).map(|p| (p.to_owned(), name, flags)));
    }
    let sites = (!r.at_end()).then(|| {
        (0..r.count())
            .map(|_| {
                let derived = r.u8() != 0;
                let at = (0..r.count())
                    .map(|_| (r.u32(), r.u32(), r.u32()))
                    .collect();
                (derived, at)
            })
            .collect()
    });
    Some((rows, sites.filter(|_| r.ok())))
}

/// A test case's name as an hd string literal writes it.
#[must_use]
pub fn quoted(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    out.push('"');
    for c in name.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}
