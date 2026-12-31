//! Encoding of the coordinator start payload (`encode_start`) and linear
//! decoding of its single `FrontDone` reply directly into `Output` and
//! `FrontBack` (`decode_front_done`), plus test-plan and body-index helpers
//! (#3384).
//!
//! Cost: one linear write of package/goal metadata at start and one linear
//! decode of `FrontDone` at finish; unchanged cache sections stay as zero-copy
//! `CacheSection` handles looked up by `BlobId`.

use std::collections::BTreeMap;
#[cfg(feature = "testing")]
use std::ops::Range;
use std::sync::Arc;

use hd_base::diag::DiagBuf;
use hd_base::wire::{Reader, Writer};
use hd_base::{BuildProfile, FileId, Hash128, ModuleId, NotImplemented, Span, Stage, UnitId};
use hd_cache::EntryKind;
use hd_project::{
    Module, ModuleTable, PackageIn, Role, Scope, ShownRoot, SourceEntry, SourceSet, Unit, role_of,
};

use super::{Decided, FrontBack, FrontOut, HeldIface, NO_ROWS, Planned, op};
use crate::diagnostics::decode as decode_diags;
use crate::host::DriverHost;
use crate::host_declarations::HostPackage;
use crate::ide::Ask;
use crate::session::Session;
use crate::{
    CacheSection, CheckOut, CheckOutput, Entry, Executor, Goal, Host, InitRun, Output, Packages,
    TestCase, lock, u32_of,
};

/// One REPL input built during this front run, mapped from input number for
/// `Session::decode_leaves`.
#[derive(Clone, Copy)]
pub(crate) struct BuiltRepl {
    pub(crate) unit: Option<usize>,
    pub(crate) header_blob: u32,
    pub(crate) module: Option<usize>,
}

pub(super) fn r_opt(r: &mut Reader<'_>) -> Option<String> {
    (r.u8() != 0).then(|| r.str().to_owned())
}

pub(crate) fn r_strs(r: &mut Reader<'_>) -> Vec<String> {
    (0..r.count()).map(|_| r.str().to_owned()).collect()
}

pub(super) fn r_u32s(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

fn w_opt(w: &mut Writer, s: Option<&str>) {
    w.u8(u8::from(s.is_some()));
    if let Some(s) = s {
        w.str(s);
    }
}

fn w_strs(w: &mut Writer, xs: &[String]) {
    w.len_of(xs);
    for s in xs {
        w.str(s);
    }
}

pub(crate) fn w_u32s(w: &mut Writer, xs: &[u32]) {
    w.len_of(xs);
    for &x in xs {
        w.u32(x);
    }
}

fn bits(flags: &[(u32, bool)]) -> u32 {
    flags.iter().filter(|(_, on)| *on).map(|(f, _)| *f).sum()
}

pub(super) fn skim_key(toolchain: Hash128, sources: &dyn SourceSet) -> Option<Hash128> {
    Some(hd_cache::depfiles_key(
        toolchain,
        &format!("src:{:032x}", sources.identity()?.0),
    ))
}

pub(super) fn listing(packages: &[PackageIn<'_>]) -> Vec<Vec<SourceEntry>> {
    packages
        .iter()
        .map(|p| {
            p.sources
                .list()
                .into_iter()
                .filter(|e| p.scope == Scope::All || role_of(&e.path) == Role::Lib)
                .collect()
        })
        .collect()
}

pub(super) fn write_packages(
    w: &mut Writer,
    packages: &[PackageIn<'_>],
    files: &[Vec<SourceEntry>],
) {
    let reqs = |w: &mut Writer, list: &[(String, u16)]| {
        w.len_of(list);
        for (k, p) in list {
            w.str(k);
            w.u32(u32::from(*p));
        }
    };
    w.len_of(packages);
    for (p, fs) in packages.iter().zip(files) {
        w.str(p.name);
        w.str(p.identity);
        w.u8(u8::from(p.scope == Scope::Library));
        reqs(w, &p.requires);
        w_strs(w, &p.entries);
        reqs(w, &p.dev_requires);
        w.len_of(fs);
        for f in fs {
            w.str(&f.path);
        }
        for f in fs {
            w.hash(f.stamp);
        }
        w.u8(u8::from(p.sources.identity().is_some()));
        w.u8(u8::from(p.sources.partial()));
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn encode_start(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
    metadata_only: bool,
    ins: &[PackageIn<'_>],
    sets: &[&dyn SourceSet],
    listed: &[Vec<SourceEntry>],
    toolchain: Hash128,
    build_profile: BuildProfile,
    gates: &crate::Gates,
    max_workers: usize,
) -> Vec<u8> {
    let report = cfg!(feature = "checked-report") && gates.checked && packages.report;
    let is_repl = matches!(goal, Goal::ReplInput { .. });
    let is_prog = matches!(
        goal,
        Goal::Program { .. }
            | Goal::ReplInput { .. }
            | Goal::Tests { .. }
            | Goal::Scenario { .. }
            | Goal::Fixture { .. }
            | Goal::Engine
    );
    let w_opt_strs = |w: &mut Writer, of: Option<&[String]>| {
        w.u8(u8::from(of.is_some()));
        if let Some(of) = of {
            w_strs(w, of);
        }
    };

    let mut open_w = Writer::default();
    write_packages(&mut open_w, ins, listed);
    let hosts: BTreeMap<usize, &HostPackage> = packages
        .host_packages
        .iter()
        .map(|h| (usize::from(h.package), h))
        .collect();
    for p in 0..ins.len() {
        let hp = hosts.get(&p);
        open_w.u8(u8::from(hp.is_some()));
        if let Some(hp) = hp {
            open_w.str(&hp.identity);
            w_opt(&mut open_w, hp.versioned_source.as_deref());
            open_w.str(&hp.manifest);
            open_w.u32(hp.declarations.as_ref().map_or(1, |t| t.line));
            open_w.len_of(hp.listed());
            for e in hp.listed() {
                open_w.str(&e.trait_path);
                open_w.u32(e.line);
                w_opt(&mut open_w, e.c.as_deref());
            }
        }
    }
    for on in [packages.single_file, gates.checked, report] {
        open_w.u8(u8::from(on));
    }
    w_opt_strs(&mut open_w, packages.profile.as_deref());
    open_w.u8(u8::from(is_repl));
    if let Goal::ReplInput { input } = goal {
        open_w.u32(*input);
        open_w.u32(packages.inputs_from.unwrap_or(*input));
        open_w.u8(u8::from(
            packages
                .query
                .as_ref()
                .is_some_and(|q| q.ask == Ask::Complete),
        ));
        w_u32s(&mut open_w, packages.failed_inputs);
        let text = (packages.session.is_some()
            && packages.inputs_from == Some(*input)
            && package != "std")
            .then(|| host.sources.text(&hd_project::repl_file(*input)))
            .flatten();
        w_opt(&mut open_w, text.as_deref());
    }

    let mut about_w = Writer::default();
    let v_tir = crate::verifies_tir(
        cfg!(debug_assertions),
        packages.checked,
        packages.verify_tir,
    );
    about_w.u32(bits(&[
        (op::project::INTERFACES, metadata_only),
        (op::project::VERIFY, v_tir),
        (op::project::LINTS, packages.lints),
        (
            op::project::WASM64,
            packages.wasm_target == hd_base::WasmTarget::Wasm64,
        ),
        (op::project::RELEASE, build_profile == BuildProfile::Release),
    ]));
    let (gtag, gmods): (u8, &[String]) = match goal {
        Goal::Program { entry } | Goal::Scenario { entry, .. } => {
            (op::goal::GOAL_PROGRAM, std::slice::from_ref(entry))
        }
        Goal::Engine => (op::goal::GOAL_ENGINE, &[]),
        Goal::Fixture { modules } => (op::goal::GOAL_FIXTURE, modules),
        Goal::Tests { .. } => (op::goal::GOAL_TESTS, &[]),
        Goal::CheckTests => (op::goal::GOAL_CHECK_TESTS, &[]),
        Goal::Analyze => (op::goal::GOAL_CHECK, &[]),
        Goal::ReplInput { .. } => (op::goal::GOAL_INPUT, &[]),
    };
    about_w.u8(gtag);
    w_strs(&mut about_w, gmods);
    about_w.u8(u8::from(packages.body_fuel.is_some()));
    if let Some(steps) = packages.body_fuel {
        about_w.u64(steps);
    }
    w_opt_strs(&mut about_w, packages.check_roots.as_deref());
    let (asks, offset, qfile) = match &packages.query {
        None => (op::project::ASKS_NOTHING, 0, None),
        Some(q) => (
            match q.ask {
                Ask::Complete => op::project::ASKS_COMPLETION,
                Ask::Refers => op::project::ASKS_NAMES,
                Ask::Uses => op::project::ASKS_USES,
                Ask::Annotate => op::project::ASKS_ANNOTATE,
            },
            q.offset,
            Some(q.file.as_str()),
        ),
    };
    about_w.u8(asks);
    about_w.u32(offset);
    w_opt(&mut about_w, qfile);
    let render = if crate::tir_view::PRINTS {
        host.render_tir
    } else {
        &[]
    };
    about_w.len_of(render);
    for pat in render {
        about_w.str(pat);
    }
    about_w.hash(toolchain);
    about_w.hash(packages.wasm_features().key(gates.key));
    let chunks = packages.test_chunks.filter(|_| {
        matches!(goal, Goal::Tests { .. })
            && !packages.instruction_origins
            && packages.session.is_none()
            && host.render_tir.is_empty()
    });
    about_w.str(&format!(
        "{goal:?} {build_profile:?} {chunks:?} {} {report}",
        gates.checked
    ));
    let fetched: Vec<bool> = std::iter::once(false)
        .chain(packages.deps.iter().map(|d| d.fetched))
        .chain(std::iter::once(false))
        .collect();
    for p in 0..ins.len() {
        let id = sets[p].identity().unwrap_or_else(|| {
            let mut h = hd_base::StableHasher::new("unnamed-source-set");
            h.str(ins[p].identity);
            h.finish()
        });
        about_w.u8(u8::from(fetched[p]));
        about_w.u8(u8::from(is_repl || sets[p].partial()));
        about_w.hash(id);
    }
    about_w.u32(0);

    let run_flags = bits(&[
        (op::RUN_METADATA_ONLY, metadata_only),
        (
            op::RUN_WANTS_POSITIONS,
            packages.check_output == CheckOutput::DiagnosticsAndPositions || is_prog,
        ),
        (op::RUN_DOC_SCOPES, packages.doc_scopes),
        (op::RUN_C_TABLES, packages.c_tables),
        (op::RUN_HAS_SESSION, packages.session.is_some()),
        (op::RUN_HAS_GRANTS, packages.grants.is_some()),
        (op::RUN_HAS_QUERY, packages.query.is_some()),
        (op::RUN_PROGRAM_GOAL, is_prog),
        (op::RUN_TESTS_GOAL, matches!(goal, Goal::Tests { .. })),
        (
            op::RUN_HAS_HOSTS,
            packages.host_packages.iter().any(HostPackage::lists),
        ),
        (
            op::RUN_RENDER_TIR,
            crate::tir_view::PRINTS && !host.render_tir.is_empty(),
        ),
        (op::RUN_IS_REPL, is_repl),
    ]);
    let (order, seed) = match host.executor {
        Executor::Serial(crate::sched::SerialOrder::Fifo) => (op::ORDER_ASKED, 0u64),
        Executor::Serial(crate::sched::SerialOrder::Shuffled(s)) => (op::ORDER_SEEDED, s),
        _ => (op::ORDER_RANK, 0u64),
    };
    let mut w = Writer::default();
    w.bytes.extend_from_slice(b"graph run\n");
    w.hash(toolchain);
    w.hash(host.std.hash);
    w.len_of(sets);
    for s in sets {
        if let Some(id) = s.identity() {
            w.u8(1);
            w.hash(id);
        } else {
            w.u8(0);
        }
    }
    w.blob(&open_w.bytes);
    w.blob(&about_w.bytes);
    w.u32(run_flags);
    w.u32(u32_of(max_workers));
    w.u8(order);
    if order == op::ORDER_SEEDED {
        w.u64(seed);
    }
    if let Goal::Tests { module, filter } = goal {
        w_opt(&mut w, module.as_deref());
        w_opt(&mut w, filter.as_deref());
    }
    if let Some(grants) = &packages.grants {
        for keys in grants {
            w_strs(&mut w, keys);
        }
    }
    if let Goal::ReplInput { input } = goal {
        w.u32(packages.inputs_from.unwrap_or(*input));
        w.u32(*input);
        w_u32s(&mut w, packages.failed_inputs);
    }
    w.bytes
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn decode_front_done<'a>(
    driver: &DriverHost<'a>,
    packages: &Packages<'_>,
    ins: &[PackageIn<'a>],
    toolchain: Hash128,
    profile: BuildProfile,
    pipeline: Hash128,
    bytes: &[u8],
) -> Option<FrontOut<'a>> {
    let keep = &driver.keep;
    let mut r = Reader::new(bytes);
    let (_stopped, mut go_on, need_pos, depfiles_hit, has_tir) =
        (r.u8() != 0, r.u8() != 0, r.u8() != 0, r.u8(), r.u8() != 0);
    let full_back = go_on || has_tir;
    let decided = Decided {
        package: r.hash(),
        settings: r.hash(),
    };
    let (build_id, program_key) = (r.u64(), (r.u8() != 0).then(|| r.hash()));
    let bug = r_opt(&mut r);
    let unsup: Vec<_> = (0..r.count())
        .map(|_| (r.u32() as usize, r.u32(), r.u32(), r.str().to_owned()))
        .collect();
    let poison = r.str().to_owned();
    let mut out = Output {
        diags: DiagBuf::read(&mut r),
        analysis_diags: DiagBuf::read(&mut r),
        profile,
        target: packages.target,
        features: packages.features,
        level: packages.level,
        checked: packages.checked,
        toolchain,
        pipeline,
        ..Output::default()
    };
    if let Some(what) = bug {
        crate::diagnostics::report_stop(
            &mut out.diags,
            Stage::UnitIface,
            &NotImplemented::bug(Stage::UnitIface, what),
        );
        go_on = false;
    }
    for (m, lo, hi, what) in unsup {
        let stop = NotImplemented::new(Stage::Body, what).at(Span {
            file: FileId::from_raw(u32_of(m)),
            lo,
            hi,
        });
        crate::diagnostics::report_stop(&mut out.diags, Stage::Body, &stop);
        go_on = false;
    }
    if !poison.is_empty() {
        let stop = NotImplemented::bug(
            Stage::ModuleFinish,
            format!("TIR verifier: invariant 3: poison in `{poison}`, in a program without errors"),
        );
        crate::diagnostics::report_stop(&mut out.diags, Stage::ModuleFinish, &stop);
        go_on = false;
    }

    let mut table = ModuleTable {
        packages: ins.iter().map(|p| p.name.to_owned()).collect(),
        roots: r_strs(&mut r),
        ..ModuleTable::default()
    };
    let n_mods = r.count();
    let (mut mod_flags, mut test_uses, mut deps) =
        (Vec::with_capacity(n_mods), Vec::new(), Vec::new());
    for m in 0..n_mods {
        let id = ModuleId::from_raw(u32_of(m));
        table.files.push(r.str().to_owned());
        let (path, package, unit) = (
            r.str().to_owned(),
            u16::try_from(r.u32()).ok()?,
            UnitId::from_raw(r.u32()),
        );
        out.source_hashes.push(Some(r.hash()));
        mod_flags.push(r.u8());
        out.uses
            .push(r_u32s(&mut r).into_iter().map(|x| x as usize).collect());
        if go_on {
            test_uses.push(r_u32s(&mut r).into_iter().map(ModuleId::from_raw).collect());
            deps.push(r_u32s(&mut r).into_iter().map(ModuleId::from_raw).collect());
        }
        if need_pos {
            out.printed.push(r.str().to_owned());
            out.code_lines.push(Arc::from(r.blob()));
        }
        table.by_path.entry(path.clone()).or_insert(id);
        table.modules.push(Module {
            id,
            file: FileId::from_raw(id.raw()),
            package,
            path,
            unit,
        });
    }
    let n_units = r.count();
    for u in 0..n_units {
        table.units.push(Unit {
            id: UnitId::from_raw(u32_of(u)),
            path: r.str().to_owned(),
            package: u16::try_from(r.u32()).ok()?,
            modules: Vec::new(),
        });
    }
    for m in &table.modules {
        table.units.get_mut(m.unit.idx())?.modules.push(m.id);
    }
    for _ in 0..r.count() {
        table.shown_roots.push(ShownRoot {
            root: r.str().to_owned(),
            ident: r.str().to_owned(),
            key: r_opt(&mut r),
        });
    }

    let mut iface_blobs = Vec::new();
    let iface_n = r.count();
    if full_back {
        iface_blobs.reserve(iface_n);
    }
    let iface: Vec<Option<HeldIface>> = (0..iface_n)
        .map(|_| {
            if r.u8() == 0 {
                if full_back {
                    iface_blobs.push((0, 0));
                }
                return Some(None);
            }
            if full_back {
                let (deep, loose) = (r.hash(), r.u8() != 0);
                let mut ids = [0u32; 8];
                for slot in &mut ids {
                    *slot = r.u32();
                }
                iface_blobs.push((ids[0], ids[6]));
                let sections: Vec<CacheSection> = ids
                    .into_iter()
                    .map(|id| keep.blobs.get_section(id).ok())
                    .collect::<Option<_>>()?;
                let bid = r.u32();
                let broken = if bid == 0 {
                    NO_ROWS.to_vec()
                } else {
                    keep.blobs.get(bid).ok()?.as_bytes().to_vec()
                };
                Some(Some(HeldIface {
                    sections,
                    broken,
                    deep,
                    loose,
                }))
            } else {
                Some(Some(HeldIface {
                    sections: vec![keep.blobs.get_section(r.u32()).ok()?],
                    broken: Vec::new(),
                    deep: Hash128(0),
                    loose: false,
                }))
            }
        })
        .collect::<Option<_>>()?;
    let mut check_blobs = Vec::new();
    let check_n = r.count();
    if full_back {
        check_blobs.reserve(check_n);
    }
    let check: Vec<Option<CheckOut>> = (0..check_n)
        .map(|_| {
            if r.u8() == 0 {
                if full_back {
                    check_blobs.push([0; 3]);
                }
                return Some(None);
            }
            let (whole, found) = (r.u8() != 0, r.u8());
            let ids = r_u32s(&mut r);
            if full_back {
                check_blobs.push([
                    ids.get(2).copied().unwrap_or(0),
                    ids.get(3).copied().unwrap_or(0),
                    ids.get(5).copied().unwrap_or(0),
                ]);
            }
            let sections: Entry = ids
                .into_iter()
                .map(|id| keep.blobs.get_section(id).ok())
                .collect::<Option<Vec<_>>>()?
                .into();
            Some(Some(CheckOut {
                sections,
                whole,
                found,
            }))
        })
        .collect::<Option<_>>()?;

    let mut init_runs = vec![Vec::new(); n_units];
    for _ in 0..r.count() {
        let u = r.u32() as usize;
        init_runs[u] = decode_runs(r.blob())?;
    }

    let repl_sorted = (0..r.count())
        .map(|_| (r.u32(), r.u32() as usize, r.u8() != 0))
        .collect();
    let leaves_blob = r.blob();
    let built_map: BTreeMap<u32, BuiltRepl> = (0..r.count())
        .map(|_| {
            let (n, u, header_blob, m) = (r.u32(), r.u32(), r.u32(), r.u32());
            (
                n,
                BuiltRepl {
                    unit: (u != u32::MAX).then_some(u as usize),
                    header_blob,
                    module: (m != u32::MAX).then_some(m as usize),
                },
            )
        })
        .collect();
    let leaves = if leaves_blob.is_empty() {
        None
    } else if let Some(session) =
        Session::decode_leaves(leaves_blob, &built_map, &iface, &check, &keep.blobs)
    {
        Some(session)
    } else {
        let bug = NotImplemented::bug(
            Stage::PackageResult,
            "the front stage failed on the session: what its inputs leave does not read",
        );
        crate::diagnostics::report_stop(&mut out.diags, Stage::PackageResult, &bug);
        go_on = false;
        None
    };

    let ug = r.blob();
    if !ug.is_empty() {
        out.ungranted = decode_diags(ug).unwrap_or_default();
    }
    out.case_needs = (0..r.count())
        .map(|_| {
            let m = r.u32() as usize;
            (
                table.files.get(m).cloned().unwrap_or_default(),
                r_strs(&mut r),
            )
        })
        .collect();
    let host_owners = r.blob().to_vec();
    out.editor = (r.u8() != 0).then(|| r.blob().to_vec());
    out.doc_pages = r_strs(&mut r);
    out.scopes = (0..r.count())
        .map(|_| (r.str().to_owned(), r.blob().to_vec()))
        .collect();
    let tp = r.blob();
    let test_plan = if tp.is_empty() {
        Vec::new()
    } else {
        decode_test_plan(tp, &table)?
    };
    let tir_render: Vec<_> = (0..r.count())
        .map(|_| {
            Some((
                r.u32() as usize,
                keep.blobs.get_section(r.u32()).ok()?,
                keep.blobs.get_section(r.u32()).ok()?,
                keep.blobs.get_section(r.u32()).ok()?,
            ))
        })
        .collect::<Option<_>>()?;

    let mut counters = *std::mem::take(&mut *lock(&driver.counters));
    (
        counters.modules_checked,
        counters.ifaces_built,
        counters.parsed,
    ) = (r_strs(&mut r), r_strs(&mut r), r_strs(&mut r));
    for _ in 0..r.count() {
        counters.check_keys.insert(r.str().to_owned(), r.hash());
    }
    for _ in 0..r.count() {
        counters.deep_hashes.insert(r.str().to_owned(), r.hash());
    }
    for (stage, n) in [
        (Stage::HeaderCheck, r.u32()),
        (Stage::InitOrder, r.u32()),
        (Stage::Coherence, r.u32()),
    ] {
        if n > 0 {
            *counters.parts_computed.entry(stage.name()).or_default() += n as usize;
        }
    }
    if depfiles_hit != 0 {
        let k = EntryKind::Depfiles.as_str();
        *if depfiles_hit == 2 {
            counters.hits.entry(k)
        } else {
            counters.misses.entry(k)
        }
        .or_default() += 1;
    }
    if !(r.ok() && r.at_end()) {
        return None;
    }
    out.counters = counters;

    let texts = driver.sources.texts.get().cloned().unwrap_or_default();
    let back = if go_on || !tir_render.is_empty() {
        Some(FrontBack {
            keep: Arc::clone(keep),
            go_on,
            decided,
            build_id,
            program_key,
            table,
            mod_flags,
            test_uses,
            deps,
            iface,
            check,
            iface_blobs,
            check_blobs,
            init_runs,
            repl_sorted,
            host_owners: host_owners.clone(),
            test_plan,
            tir_render,
            leaves,
        })
    } else {
        out.counters.sort();
        out.counters.trace();
        if out.diags.has_errors() {
            out.analysis_diags = DiagBuf::default();
        }
        if packages.c_tables {
            out.c_tables.clone_from(&host_owners);
        }
        out.tests = test_plan.into_iter().map(|p| p.case).collect();
        out.ifaces = table
            .units
            .iter()
            .filter_map(|u| {
                Some((
                    u.path.clone(),
                    iface[u.id.idx()].as_ref()?.sections[0].clone(),
                ))
            })
            .collect();
        out.checks = check
            .into_iter()
            .map(|c| c.filter(|c| c.whole).map(|c| c.sections))
            .collect();
        out.files = table.files;
        out.modules = table.modules.into_iter().map(|m| m.path).collect();
        out.shown_roots = table.shown_roots;
        None
    };
    Some(FrontOut {
        out,
        texts,
        host_owners,
        back,
    })
}

fn decode_test_plan(bytes: &[u8], table: &ModuleTable) -> Option<Vec<Planned>> {
    let mut r = Reader::new(bytes);
    let out = (0..r.count())
        .map(|_| {
            let (module, line) = (r.u32() as usize, r.u32());
            let (name, kind, item) = (r.str().to_owned(), r.str().to_owned(), r.str().to_owned());
            let (ignore, expect_panic) = (r_opt(&mut r), r_opt(&mut r));
            let (run, chunk) = ((r.u8() == 1).then(|| (r.u32(), r.u32())), r.u32());
            Planned {
                module,
                item,
                case: TestCase {
                    module: table.modules.get(module).map_or_default(|m| m.path.clone()),
                    file: table.files.get(module).cloned().unwrap_or_default(),
                    line,
                    name,
                    kind,
                    ignore,
                    expect_panic,
                    run,
                    chunk,
                },
            }
        })
        .collect();
    (r.ok() && r.at_end()).then_some(out)
}

/// Renumbers running test cases across chunks after `split_tests`.
pub(crate) fn rechunk(plan: &[Planned], counts: &[u32]) -> Vec<Planned> {
    let (mut prog, mut left, mut mods, mut next) = (
        0usize,
        counts.first().copied().unwrap_or(u32::MAX),
        BTreeMap::new(),
        0u32,
    );
    plan.iter()
        .cloned()
        .map(|mut p| {
            if p.case.ignore.is_none() {
                if left == 0 {
                    prog += 1;
                    left = counts.get(prog).copied().unwrap_or(u32::MAX);
                    mods.clear();
                    next = 0;
                }
                left -= 1;
                let fresh = u32_of(mods.len());
                p.case.run = Some((next, *mods.entry(p.module).or_insert(fresh)));
                next += 1;
            }
            p.case.chunk = u32_of(prog);
            p
        })
        .collect()
}

pub(crate) fn decode_runs(b: &[u8]) -> Option<Vec<Vec<InitRun>>> {
    let mut r = Reader::new(b);
    let cycles = (0..r.count())
        .map(|_| {
            (0..r.count())
                .map(|_| {
                    let (module, start, _end) = (r.str().to_owned(), r.u32(), r.u32());
                    InitRun {
                        module,
                        start,
                        insts: r.u32()..r.u32(),
                    }
                })
                .collect()
        })
        .collect();
    r.ok().then_some(cycles)
}

#[cfg(feature = "testing")]
pub(crate) fn body_index(
    section: &CacheSection,
    profile: BuildProfile,
) -> Option<Vec<(Hash128, Range<usize>)>> {
    let (mut r, mut out) = (Reader::new(section), Vec::new());
    for _ in 0..r.count() {
        let (item, of, bytes) = (r.hash(), r.u8(), r.blob());
        let end = section.range.start + r.pos();
        if runs_in(of, profile) {
            out.push((item, end - bytes.len()..end));
        }
    }
    r.ok().then_some(out)
}

pub(crate) const fn runs_in(of: u8, profile: BuildProfile) -> bool {
    of == 0
        || of
            == match profile {
                BuildProfile::Checked => 2,
                BuildProfile::Release => 4,
            }
}

/// Test-only probe that feeds a valid `FrontDone` carrying a truncated
/// `leaves_blob` into `decode_front_done`, returning `(rendered_diags, go_on)`:
/// `None` when the header does not decode.
#[cfg(feature = "testing")]
#[must_use]
pub fn probe_corrupt_leaves(host: &Host<'_>) -> Option<(String, bool)> {
    use crate::host::HostKeep;

    let keep = Arc::new(HostKeep::new(1));
    let driver = DriverHost::new(
        host,
        Hash128(1),
        keep,
        Vec::new(),
        Vec::new(),
        "front",
        super::stage_of,
        None,
    );
    let mut w = Writer::default();
    w.u8(0); // stopped
    w.u8(1); // go_on
    w.u8(0); // need_pos
    w.u8(0); // depfiles_hit
    w.u8(0); // has_tir
    w.hash(Hash128(0)); // package
    w.hash(Hash128(0)); // settings
    w.u64(0); // build_id
    w.u8(0); // no program_key
    w.u8(0); // no bug
    w.u32(0); // 0 unsup
    w.str(""); // no poison
    w.u32(0); // 0 diags
    w.u32(0); // 0 analysis_diags
    w.u32(0); // 0 roots
    w.u32(0); // 0 modules
    w.u32(0); // 0 units
    w.u32(0); // 0 shown_roots
    w.u32(0); // 0 ifaces
    w.u32(0); // 0 checks
    w.u32(0); // 0 init_runs
    w.u32(0); // 0 repl_sorted
    w.blob(&[1, 0, 0, 0, 0xFF]); // non-empty truncated leaves blob (count=1, missing fields)
    w.u32(0); // 0 built_map
    w.blob(&[]); // ungranted
    w.u32(0); // 0 case_needs
    w.blob(&[]); // host_owners
    w.u8(0); // no editor
    w.u32(0); // 0 doc_pages
    w.u32(0); // 0 scopes
    w.blob(&[]); // test_plan
    w.u32(0); // 0 tir_render
    w.u32(0); // modules_checked
    w.u32(0); // ifaces_built
    w.u32(0); // parsed
    w.u32(0); // check_keys
    w.u32(0); // deep_hashes
    w.u32(0); // header
    w.u32(0); // order
    w.u32(0); // coherence

    let mut out = decode_front_done(
        &driver,
        &Packages::default(),
        &[],
        Hash128(1),
        BuildProfile::Checked,
        Hash128(0),
        &w.bytes,
    )?;
    let go_on = out.back.as_ref().is_some_and(|b| b.go_on);
    out.out.settle();
    Some((out.out.render(), go_on))
}
