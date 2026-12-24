//! The package result (#1510, `crates/hd_cache/DESIGN.md` §5.5): one
//! `depfiles` entry per warm `hd check` whose inputs are unchanged, keyed by
//! every package's listing (each file's path and stamp) and the run's
//! settings. A run whose key it holds takes the stored result instead of
//! decoding each set's last-run record and looking up each module's entries.
//!
//! The entry holds what a check's caller reads besides the file lists: the
//! diagnostics, the analysis findings of a lint run, the entry rows
//! (`Output::entry_capabilities`), and for `hd check FILE` the `use` edges
//! of the files its roots reach (`Output::uses`). A run with an internal
//! error, which may come from a damaged entry rather than the sources, is
//! not stored; a file listed without a stamp keeps the per-module path.
//!
//! Per-run cost, n files: the listing's one `stat` per file (as before), one
//! hash of each listed path and stamp, and one entry lookup; on a hit, the
//! entry's bytes, which grow with the diagnostics and the FILE closure,
//! never with n. Writing costs one entry of that size, on a run that missed.

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, FileId, Hash128, Range32, Span, StableHasher};
use hd_cache::{CacheStore, EntryKind};
use hd_diag::buf::{CauseKind, FixEdit, FixSafety, RootKey};
use hd_diag::{Code, DiagBuf, Severity};
use hd_project::{ModuleTable, PackageIn, Scope};

use crate::analysis::Sink;
use crate::{CapabilityEntry, EntryCapability, Goal, Host, Packages};

/// What a stored package result gives back.
pub(crate) struct Stored {
    pub entry_capabilities: Vec<EntryCapability>,
    pub diags: DiagBuf,
    pub analysis_diags: DiagBuf,
    /// Per file, its `use` edges: those of the files a FILE run's roots
    /// reach, empty for every other file and for a whole-package run.
    pub uses: Vec<Vec<usize>>,
}

/// The key of a run's package result, or `None` when the run may not use
/// one: any goal but `hd check`'s (with or without `--tests`), a run that
/// wants what a stored result does not hold ([`Wants`]), a handle that
/// rules one out ([`Handles`]), or a file listed without a stamp. A
/// `caller` key (`crate::result_key`) also takes a program's goal: the
/// caller stores what it derives from the build, such as `hd build`'s
/// artifact. Every input of the run is hashed ([`Inputs`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn key(
    caller: bool,
    goal: &Goal,
    package: &str,
    packages: &Packages<'_>,
    host: &Host<'_>,
    analysis: Option<&Sink<'_>>,
    ins: &[PackageIn<'_>],
    table: &ModuleTable,
    toolchain: Hash128,
) -> Option<Hash128> {
    let goal_tag = match goal {
        Goal::Analyze => 0,
        Goal::CheckTests => 1,
        Goal::Program { .. } if caller => 2,
        _ => return None,
    };
    let (inputs, wants, handles) = packages.split();
    if package == "std"
        || !host.render_tir.is_empty()
        || !wants.stored_result_satisfies(caller)
        || !handles.allow_stored_result(ins)
    {
        return None;
    }
    let mut k = StableHasher::new("package-result-v3");
    k.hash(toolchain);
    k.u16(super::LAYOUT);
    k.str(package);
    k.u8(u8::from(caller));
    k.u8(goal_tag);
    if let Goal::Program { entry } = goal {
        k.str(entry);
    }
    // The consumer is compiled into the toolchain; what it asks for
    // decides which findings a run collects.
    k.u8(crate::analysis::result_tag(analysis));
    inputs.hash_into(&mut k)?;
    wants.hash_into(&mut k);
    k.u32(u32::try_from(ins.len()).ok()?);
    for p in ins {
        let PackageIn {
            name,
            identity,
            sources,
            scope,
            requires,
            entries,
            dev_requires,
        } = p;
        k.str(name);
        k.str(identity);
        k.u8(match scope {
            Scope::All => 0,
            Scope::Library => 1,
        });
        for list in [requires, dev_requires] {
            hash_requires(&mut k, list)?;
        }
        hash_strs(&mut k, entries)?;
        // A set without an identity has no last-run record either; the
        // supplied std's files are identified by the toolchain.
        match sources.identity() {
            Some(id) => k.hash(id),
            None if std::ptr::eq(p, ins.last()?) => k.str("std"),
            None => return None,
        }
        k.u8(u8::from(sources.partial()));
    }
    k.u32(u32::try_from(table.sources.len()).ok()?);
    for ((package, path), stamp) in table.sources.iter().zip(&table.stamps) {
        k.u16(*package);
        k.str(path);
        k.hash((*stamp)?);
    }
    Some(k.finish())
}

/// What a run's [`Packages`] holds, sorted by how a stored package result
/// depends on it (#3304), as Bazel keeps an action's key, its inputs,
/// apart from the outputs a build requests of it: the run's inputs, each
/// hashed into the key; what the run wants besides the result a check
/// stores; and handles to the caller's state, never hashed. Every field
/// is named here, so a new one does not compile until it is sorted.
impl<'a> Packages<'a> {
    pub(crate) fn split(&self) -> (Inputs<'_, 'a>, Wants, Handles<'_, 'a>) {
        let Packages {
            // In the toolchain key that every stored result's key holds.
            wasm_target: _,
            host_packages,
            host_declaration_sources,
            entry_capabilities,
            c_tables,
            instruction_origins,
            test_chunks,
            std_leaf,
            requires,
            deps,
            entries,
            dev_requires,
            profile,
            single_file,
            build_profile,
            target,
            features: _,
            level,
            pipeline,
            doc_scopes,
            resolve_trace,
            check_output,
            check_roots,
            query,
            session,
            reuse,
            discovered,
            inputs_from,
            failed_inputs,
            body_fuel,
            checked,
            report,
            verify_own,
            cache_verification,
            verify_tir,
        } = self;
        let inputs = Inputs {
            host_packages,
            std_leaf: *std_leaf,
            requires,
            deps,
            entries,
            dev_requires,
            profile: profile.as_deref(),
            single_file: *single_file,
            build_profile: *build_profile,
            target: *target,
            // What the build reads: a run that spells out the target's
            // own sets, as `hd run` does, builds what one that omits them
            // builds, as `hd build` does.
            features: self.wasm_features(),
            level: *level,
            pipeline: pipeline.map(hd_opt::passes::Pipeline::key),
            check_roots: check_roots.as_deref(),
            body_fuel: *body_fuel,
        };
        let wants = Wants {
            entry_capabilities: *entry_capabilities,
            check_output: *check_output,
            c_tables: *c_tables,
            instruction_origins: *instruction_origins,
            doc_scopes: *doc_scopes,
            resolve_trace: *resolve_trace,
            query: query.is_some(),
            test_chunks: test_chunks.is_some(),
            checked: *checked,
            report: *report,
            verify_own: *verify_own,
            verify_tir: *verify_tir,
        };
        // The policy for rechecking cache hits and the table a result key
        // left for its build change no result.
        let _ = (cache_verification, discovered);
        let handles = Handles {
            host_declaration_sources,
            session: session.is_some() || inputs_from.is_some() || !failed_inputs.is_empty(),
            reuse: *reuse,
        };
        (inputs, wants, handles)
    }
}

/// A run's inputs ([`Packages::split`]): what its result is a function of,
/// besides its goal, its packages' listings and the toolchain.
pub(crate) struct Inputs<'p, 'a> {
    host_packages: &'p [hd_check::host::HostPackage],
    std_leaf: Option<&'a str>,
    requires: &'p [(String, u16)],
    deps: &'p [crate::Dependency<'a>],
    entries: &'p [String],
    dev_requires: &'p [(String, u16)],
    profile: Option<&'p [String]>,
    single_file: bool,
    build_profile: hd_base::BuildProfile,
    target: hd_base::EngineTarget,
    /// The instruction sets by host binding, resolved.
    features: crate::HostTargets<crate::WasmFeatures>,
    level: hd_base::OptLevel,
    /// The pipeline's key, when it is not `target` and `level`'s.
    pipeline: Option<Hash128>,
    check_roots: Option<&'p [String]>,
    body_fuel: Option<u64>,
}

impl Inputs<'_, '_> {
    /// Hashes every input into `k`; `None` when a list is too long to.
    fn hash_into(&self, k: &mut StableHasher) -> Option<()> {
        let Inputs {
            host_packages,
            std_leaf,
            requires,
            deps,
            entries,
            dev_requires,
            profile,
            single_file,
            build_profile,
            target,
            features,
            level,
            pipeline,
            check_roots,
            body_fuel,
        } = self;
        // Host packages: what the run's host-contract key reads, and the
        // declarations the manifest holds.
        k.u32(u32::try_from(host_packages.len()).ok()?);
        for h in *host_packages {
            hash_host_package(k, h)?;
        }
        k.str(std_leaf.unwrap_or(""));
        k.u8(u8::from(std_leaf.is_some()));
        // The root's and each dependency's requirements are also its
        // `PackageIn`'s, which the key holds with its sources' identity.
        hash_requires(k, requires)?;
        hash_requires(k, dev_requires)?;
        hash_strs(k, entries)?;
        k.u32(u32::try_from(deps.len()).ok()?);
        for d in *deps {
            let crate::Dependency {
                name,
                identity,
                sources: _,
                requires,
                fetched,
            } = d;
            k.str(name);
            k.str(identity);
            hash_requires(k, requires)?;
            k.u8(u8::from(*fetched));
        }
        k.u8(u8::from(profile.is_some()));
        hash_strs(k, profile.unwrap_or_default())?;
        // A single-file program's declarations print under its file's stem.
        k.u8(u8::from(*single_file));
        k.str(build_profile.name());
        k.u8(match target {
            hd_base::EngineTarget::V8 => 0,
            hd_base::EngineTarget::Wasmtime => 1,
            hd_base::EngineTarget::Browser => 2,
        });
        features.hash_into(k);
        k.u8(match level {
            hd_base::OptLevel::Dev => 0,
            hd_base::OptLevel::Optimized => 1,
        });
        k.u8(u8::from(pipeline.is_some()));
        k.hash(pipeline.unwrap_or_default());
        k.u8(u8::from(check_roots.is_some()));
        hash_strs(k, check_roots.unwrap_or_default())?;
        k.u8(u8::from(body_fuel.is_some()));
        k.u64(body_fuel.unwrap_or(0));
        Some(())
    }
}

/// What a run wants of its build besides the result a check stores
/// ([`Packages::split`]).
#[derive(Clone, Copy)]
pub(crate) struct Wants {
    /// The entry rows, which a stored result holds when asked.
    entry_capabilities: bool,
    check_output: crate::CheckOutput,
    /// The C tables: only a caller key's caller keeps what it derives
    /// from them, the header `hd build` writes.
    c_tables: bool,
    instruction_origins: bool,
    /// Each module's scope (`Output::scopes`): only `hd lint`'s
    /// broken-link pass reads it, and the CLI stores that command's whole
    /// result.
    doc_scopes: bool,
    /// The resolve stage's traces (`Output::resolve_traces`), which only a
    /// build of each unit gives.
    resolve_trace: bool,
    /// An editor's query, which a stored result does not answer.
    query: bool,
    test_chunks: bool,
    /// The audits and verifications a run asks for run on its own work.
    checked: bool,
    report: bool,
    verify_own: bool,
    verify_tir: bool,
}

impl Wants {
    /// Whether a stored result gives all the run wants; `caller`, for a
    /// caller key, whose caller stores what it derives.
    pub(crate) fn stored_result_satisfies(self, caller: bool) -> bool {
        let Wants {
            entry_capabilities: _,
            check_output: _,
            c_tables,
            instruction_origins,
            doc_scopes,
            resolve_trace,
            query,
            test_chunks,
            checked,
            report,
            verify_own,
            verify_tir,
        } = self;
        (caller || !c_tables)
            && !instruction_origins
            && !doc_scopes
            && !resolve_trace
            && !query
            && !test_chunks
            && !checked
            && !report
            && !verify_own
            && !verify_tir
    }

    /// Hashes what a stored result holds only when asked.
    fn hash_into(self, k: &mut StableHasher) {
        k.u8(u8::from(self.entry_capabilities));
        k.u8(match self.check_output {
            crate::CheckOutput::Diagnostics => 0,
            crate::CheckOutput::DiagnosticsAndPositions => 1,
        });
    }
}

/// The caller's state a run is handed ([`Packages::split`]), which is
/// never hashed: a handle either leaves the result alone or rules out a
/// stored one.
pub(crate) struct Handles<'p, 'a> {
    /// The sets host declarations are read from, which must be the
    /// packages' own, whose files the key holds.
    host_declaration_sources: &'p [&'a dyn hd_project::SourceSet],
    /// A REPL session, its joined inputs or its failed ones.
    session: bool,
    reuse: Option<&'a crate::Reuse>,
}

impl Handles<'_, '_> {
    /// Whether the run may take a stored result.
    pub(crate) fn allow_stored_result(&self, ins: &[PackageIn<'_>]) -> bool {
        self.host_declaration_sources.iter().all(|d| {
            d.identity()
                .is_some_and(|id| ins.iter().any(|p| p.sources.identity() == Some(id)))
        }) && !self.session
            && self.reuse.is_none_or(crate::Reuse::allows_package_result)
    }
}

fn hash_strs(k: &mut StableHasher, list: &[String]) -> Option<()> {
    k.u32(u32::try_from(list.len()).ok()?);
    for s in list {
        k.str(s);
    }
    Some(())
}

fn hash_requires(k: &mut StableHasher, list: &[(String, u16)]) -> Option<()> {
    k.u32(u32::try_from(list.len()).ok()?);
    for (name, at) in list {
        k.str(name);
        k.u16(*at);
    }
    Some(())
}

/// Hashes host package `h`, every field of it and of its declarations.
fn hash_host_package(k: &mut StableHasher, h: &hd_check::host::HostPackage) -> Option<()> {
    let hd_check::host::HostPackage {
        package,
        identity,
        versioned_source,
        declarations,
        manifest,
    } = h;
    k.u16(*package);
    k.str(identity);
    k.u8(u8::from(versioned_source.is_some()));
    k.str(versioned_source.as_deref().unwrap_or(""));
    k.str(manifest);
    k.u8(u8::from(declarations.is_some()));
    let Some(hd_project::HostDeclarations { providers, line }) = declarations else {
        return Some(());
    };
    k.u32(*line);
    k.u8(u8::from(providers.is_some()));
    let providers = providers.as_deref().unwrap_or_default();
    k.u32(u32::try_from(providers.len()).ok()?);
    for provider in providers {
        let hd_project::HostProvider {
            trait_path,
            path,
            c,
            malformed,
            line,
        } = provider;
        k.str(trait_path);
        for field in [path, c, malformed] {
            k.u8(u8::from(field.is_some()));
            k.str(field.as_deref().unwrap_or(""));
        }
        k.u32(*line);
    }
    Some(())
}

fn entry_key(toolchain: Hash128, key: Hash128) -> Hash128 {
    hd_cache::depfiles_key(toolchain, &format!("pkg:{:032x}", key.0))
}

/// The stored result under `key`, for a run of `files` files. A lint code
/// the diagnostic table does not name resolves through the run's analysis
/// consumer, as its per-module entries do.
pub(crate) fn read(
    store: &dyn CacheStore,
    toolchain: Hash128,
    key: Hash128,
    files: usize,
    analysis: Option<&Sink<'_>>,
) -> Option<Stored> {
    let at = entry_key(toolchain, key);
    let bytes = store.get(EntryKind::Depfiles, &at)?;
    let (h, sections) = hd_cache::decode_entry(&bytes).ok()?;
    if h.key != at || h.toolchain != toolchain || h.layout != super::LAYOUT {
        return None;
    }
    let mut r = Reader::new(sections.first()?.1);
    let entry_capabilities = (0..r.count())
        .map(|_| {
            let span = read_span(&mut r);
            let selectors = (0..r.count()).map(|_| r.str().to_owned()).collect();
            let entry = match r.u8() {
                0 => CapabilityEntry::Main,
                1 => CapabilityEntry::Task,
                _ => CapabilityEntry::Test(r.str().to_owned()),
            };
            EntryCapability {
                span,
                selectors,
                entry,
                written_row: r.u8() != 0,
            }
        })
        .collect();
    let code =
        |name: &str| Code::from_name(name).or_else(|| crate::analysis::code_of(analysis, name));
    let diags = read_diags(&mut r, &code)?;
    let analysis_diags = read_diags(&mut r, &code)?;
    let mut uses = vec![Vec::new(); files];
    for _ in 0..r.count() {
        let file = r.u32() as usize;
        let edges: Vec<usize> = (0..r.count()).map(|_| r.u32() as usize).collect();
        if edges.iter().any(|&e| e >= files) {
            return None;
        }
        *uses.get_mut(file)? = edges;
    }
    (r.ok() && r.at_end()).then_some(Stored {
        entry_capabilities,
        diags,
        analysis_diags,
        uses,
    })
}

/// Whether a run's result may be stored: an internal error may come from a
/// damaged cache entry rather than the sources, so it is reported again.
pub(crate) fn storable(diags: &DiagBuf) -> bool {
    (0..diags.len()).all(|i| !diags.is_internal(i))
}

/// Stores a run's result under `key`. With check roots, `uses` is written
/// for the files the roots reach.
pub(crate) fn write(
    store: &dyn CacheStore,
    toolchain: Hash128,
    key: Hash128,
    out: &crate::Output,
    roots: Option<&[String]>,
) {
    let mut w = Writer::default();
    w.len_of(&out.entry_capabilities);
    for row in &out.entry_capabilities {
        write_span(&mut w, row.span);
        w.len_of(&row.selectors);
        for s in &row.selectors {
            w.str(s);
        }
        match &row.entry {
            CapabilityEntry::Main => w.u8(0),
            CapabilityEntry::Task => w.u8(1),
            CapabilityEntry::Test(name) => {
                w.u8(2);
                w.str(name);
            }
        }
        w.u8(u8::from(row.written_row));
    }
    write_diags(&mut w, &out.diags);
    write_diags(&mut w, &out.analysis_diags);
    // The FILE closure as `hd check FILE` walks it: from each root's file
    // through the `use` edges.
    let mut reached = vec![false; out.files.len()];
    let mut stack: Vec<usize> = roots.map_or_else(Vec::new, |roots| {
        out.files
            .iter()
            .enumerate()
            .filter(|(_, f)| roots.contains(f))
            .map(|(i, _)| i)
            .collect()
    });
    let mut closure = Vec::new();
    while let Some(f) = stack.pop() {
        if f < reached.len() && !std::mem::replace(&mut reached[f], true) {
            closure.push(f);
            stack.extend(out.uses.get(f).into_iter().flatten().copied());
        }
    }
    closure.sort_stable();
    w.len_of(&closure);
    for f in closure {
        let edges = out.uses.get(f).map_or(&[][..], Vec::as_slice);
        w.u32(crate::u32_of(f));
        w.len_of(edges);
        for &e in edges {
            w.u32(crate::u32_of(e));
        }
    }
    let at = entry_key(toolchain, key);
    let bytes = hd_cache::encode_entry(
        EntryKind::Depfiles,
        super::LAYOUT,
        at,
        toolchain,
        0,
        &[(0, 0, &w.bytes)],
    );
    store.put(EntryKind::Depfiles, &at, &bytes);
}

fn write_span(w: &mut Writer, s: Span) {
    w.u32(s.file.raw());
    w.u32(s.lo);
    w.u32(s.hi);
}

fn read_span(r: &mut Reader<'_>) -> Span {
    Span {
        file: FileId::from_raw(r.u32()),
        lo: r.u32(),
        hi: r.u32(),
    }
}

fn write_range(w: &mut Writer, r: Range32) {
    w.u32(r.start);
    w.u32(r.len);
}

fn read_range(r: &mut Reader<'_>) -> Range32 {
    Range32 {
        start: r.u32(),
        len: r.u32(),
    }
}

/// A buffer's columns as they are, so the replay renders, orders and
/// deduplicates exactly as the run that stored it.
pub fn write_diags(w: &mut Writer, d: &DiagBuf) {
    w.str(&d.text);
    w.len_of(&d.code);
    for i in 0..d.code.len() {
        w.str(d.code[i].as_str());
        w.u8(u8::from(d.severity[i] == Severity::Warning));
        write_span(w, d.primary[i]);
        write_range(w, d.message[i]);
        write_range(w, d.fixes[i]);
        w.len_of(d.labels(i));
        for (span, message) in d.labels(i) {
            write_span(w, *span);
            w.str(message);
        }
        match d.root[i] {
            None => w.u8(u8::MAX),
            Some(root) => {
                w.u8(root.cause as u8);
                w.u32(root.item.raw());
                w.u32(root.value);
            }
        }
    }
    w.len_of(&d.fix_title);
    for f in 0..d.fix_title.len() {
        write_range(w, d.fix_title[f]);
        w.u8(u8::from(d.fix_safety[f] == FixSafety::Suggestion));
        write_range(w, d.fix_edits[f]);
    }
    w.len_of(&d.edits);
    for e in &d.edits {
        write_span(w, e.span);
        write_range(w, e.text);
    }
}

pub fn read_diags(r: &mut Reader<'_>, code: &dyn Fn(&str) -> Option<Code>) -> Option<DiagBuf> {
    let mut d = DiagBuf::default();
    r.str().clone_into(&mut d.text);
    for _ in 0..r.count() {
        d.code.push(code(r.str())?);
        d.severity.push(if r.u8() == 0 {
            Severity::Error
        } else {
            Severity::Warning
        });
        d.primary.push(read_span(r));
        d.message.push(read_range(r));
        d.fixes.push(read_range(r));
        for _ in 0..r.count() {
            let span = read_span(r);
            d.add_label(span, r.str());
        }
        let cause = match r.u8() {
            u8::MAX => None,
            0 => Some(CauseKind::Type),
            1 => Some(CauseKind::Name),
            2 => Some(CauseKind::Bound),
            3 => Some(CauseKind::Row),
            4 => Some(CauseKind::Init),
            5 => Some(CauseKind::Syntax),
            _ => return None,
        };
        d.root.push(cause.map(|cause| RootKey {
            item: DefId::from_raw(r.u32()),
            cause,
            value: r.u32(),
        }));
    }
    for _ in 0..r.count() {
        d.fix_title.push(read_range(r));
        d.fix_safety.push(if r.u8() == 0 {
            FixSafety::Exact
        } else {
            FixSafety::Suggestion
        });
        d.fix_edits.push(read_range(r));
    }
    for _ in 0..r.count() {
        d.edits.push(FixEdit {
            span: read_span(r),
            text: read_range(r),
        });
    }
    // Every range indexes its pool, and every text range lies on character
    // boundaries, so a damaged entry is a miss, never a renderer's panic.
    let within = |x: Range32, n: usize| (x.start as usize).saturating_add(x.len as usize) <= n;
    let text = |x: Range32| {
        within(x, d.text.len())
            && d.text.is_char_boundary(x.start as usize)
            && d.text.is_char_boundary((x.start + x.len) as usize)
    };
    let ok = d.message.iter().all(|&m| text(m))
        && d.fix_title.iter().all(|&t| text(t))
        && d.edits.iter().all(|e| text(e.text))
        && d.fixes.iter().all(|&f| within(f, d.fix_title.len()))
        && d.fix_edits.iter().all(|&e| within(e, d.edits.len()));
    (r.ok() && ok).then_some(d)
}
