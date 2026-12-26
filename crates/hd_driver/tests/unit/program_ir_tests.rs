//! Exercise IR record transformations on bodies emitted by the checker.
use hd_driver::testing::{body_index, checked_entry};
use hd_intern::{PathTable, ShardedInterner};
use hd_project::MemorySources;
use hd_types::{InternPool, Ty};

use crate::support::warm_std_store;
use hd_base::{PathId, SliceSort};
use hd_driver::*;
use hd_tir::ir::{Body, BodyKind, Providers, Ref, Tag, TirBuilder, u32_of};

const SOURCE: &str = include_str!("../cases/functions/shared-closure-records.hd");

struct Checked {
    body: Body,
    pool: InternPool,
    paths: PathTable,
    syms: ShardedInterner,
}

fn checked(name: &str) -> Checked {
    checked_source(SOURCE, name)
}

fn checked_module(source: &str) -> std::sync::Arc<[u8]> {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(&host, "ir_program", &Packages::default(), &Goal::Analyze);
    assert!(!out.diags.has_errors(), "{}", out.render());
    let module = out
        .modules
        .iter()
        .position(|m| m == "ir_program.main")
        .expect("main module");
    checked_entry(&out, module)
        .expect("checked program entry")
        .clone()
}

#[test]
fn shared_derivations_emit_only_the_requested_traversal_and_handles() {
    // Total, Eq and FormatWalk all use walk. Count checked bodies before
    // linking can discard an unused build traversal and its directories.
    let entry = checked_module(include_str!(
        "../all/programs/structure_specialize/source.hd"
    ));
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let mut methods = Vec::new();
    for (_, range) in body_index(&entry).expect("program body index") {
        let body =
            hd_tir::wire::read_body(&entry[range], &pool, &paths, &syms).expect("checker body");
        let path = paths.display(PathId::from_raw(body.item.raw())).to_string();
        if let Some((_, method)) = path.split_once("/Pair.structure ") {
            methods.push(method.to_owned());
        }
    }
    methods.sort_stable();
    assert_eq!(methods, ["handle 0", "handle 0 0", "handle 0 1", "walk"]);
}

fn checked_source(source: &str, name: &str) -> Checked {
    let entry = checked_module(source);
    let (pool, paths, syms) = (
        InternPool::new(),
        PathTable::new(),
        ShardedInterner::default(),
    );
    for (_, range) in body_index(&entry).expect("program body index") {
        let body =
            hd_tir::wire::read_body(&entry[range], &pool, &paths, &syms).expect("checker body");
        if paths
            .display(PathId::from_raw(body.item.raw()))
            .to_string()
            .ends_with(&format!("/{name}"))
        {
            assert!(hd_tir::ir::verify_checked(&body).is_empty());
            return Checked {
                body,
                pool,
                paths,
                syms,
            };
        }
    }
    panic!("missing program body {name}");
}

fn record(body: &mut Body, words: &[u32]) -> u32 {
    let at = u32::try_from(body.extra.len()).expect("small test record");
    body.extra
        .push(u32::try_from(words.len()).expect("small test record"));
    body.extra.extend_from_slice(words);
    at
}

#[test]
fn call_records_preserve_program_arguments_across_provider_forms_and_bad_headers() {
    let Checked {
        mut body,
        pool,
        paths,
        syms,
    } = checked("projected");
    let call = body
        .tags
        .iter()
        .position(|t| *t == Tag::Call)
        .expect("program call");
    let args = body.call_args(call).to_vec();
    assert_eq!(args.len(), 1);
    let Providers::Pairs(pairs) = body.call_providers(call) else {
        panic!("checked supplier projection")
    };
    let provider = body.extra[pairs.start as usize + 1];
    let bytes = hd_tir::wire::write_body(&body, &pool, &paths, &syms).expect("projected wire");
    assert!(hd_tir::wire::read_body(&bytes, &pool, &paths, &syms).is_some());

    for providers in [
        Providers::None,
        Providers::Context(Ref(provider)),
        Providers::Pairs(pairs),
    ] {
        let mut builder = TirBuilder::new(body.item, BodyKind::Fn);
        *builder.body_mut() = body.clone();
        let words = args.iter().copied().map(Ref).collect::<Vec<_>>();
        let at = builder.call_args_record(&words, providers);
        builder.body_mut().data[call][1] = at;
        assert_eq!(builder.body_mut().call_args(call), args);
        assert_eq!(builder.body_mut().call_providers(call), providers);
        assert!(hd_tir::ir::verify_checked(builder.body_mut()).is_empty());
    }
    assert!(body.call_args(body.len()).is_empty());

    // Malformed records of the same live call have no writable footer.
    for words in [&[][..], &[0, 0][..]] {
        body.data[call][1] = record(&mut body, words);
        assert!(body.call_args(call).is_empty());
    }
}

#[test]
fn malformed_program_members_and_places_do_not_become_ownership_facts() {
    let Checked { body, .. } = checked_source(
        include_str!("../cases/counts/local-reference-alias-adaptations.hd"),
        "scalar_element",
    );
    assert!(body.tags.contains(&Tag::Call) && body.tags.contains(&Tag::Ref));
    let root = body.sub_root[0] as usize;
    let mut missing_member = body.clone();
    let mut members = body.record(body.data[root][0]).to_vec();
    members.push(u32::try_from(body.len() + 7).expect("invalid member"));
    missing_member.data[root][0] = record(&mut missing_member, &members);
    assert!(!hd_tir::ir::verify_checked(&missing_member).is_empty());

    let reference = body
        .tags
        .iter()
        .position(|&tag| tag == Tag::Ref)
        .expect("element loan");
    let mut missing_place = body.clone();
    missing_place.data[reference][0] = u32::try_from(body.extra.len() + 17).expect("invalid place");
    assert!(!hd_tir::ir::verify_checked(&missing_place).is_empty());
    let bindings = hd_tir::own::RecursiveBindings::new(&missing_place);
    assert_eq!(bindings.self_local(reference), None);
}

#[test]
fn context_provider_positions_include_constant_slots() {
    let Checked { mut body, .. } = checked("context_spread");
    let context = body
        .tags
        .iter()
        .position(|&tag| tag == Tag::ContextNew)
        .expect("explicit context construction");
    let pair = body.record(body.data[context][0])[..2].to_vec();
    let constant = u32_of(body.consts.len());
    body.consts.push((Ty(pair[0]), 0));
    body.data[context][0] = record(
        &mut body,
        &[pair[0], Ref::CONST_BIT | constant, pair[0], pair[1]],
    );
    let mut operands = Vec::new();
    hd_tir::own::operands(&body, context, &mut operands);
    assert_eq!(operands.len(), 1);
    assert_eq!(operands[0].value, pair[1]);
    assert_eq!(operands[0].role, hd_tir::own::Role::Arg(1));
}
