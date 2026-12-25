//! Read-only source and declaration queries used by diagnostics and tooling.

use hd_base::{FileId, NodeIdx, Symbol, TokenIdx, UnitId};
use hd_iface::facts::{DeclView, callee_of, fact_lines, name_path, path_def};
use hd_iface::iface::{IfaceIndex, unit_iface};
use hd_iface::{
    Binding, BindingKind, ImplKind, Item, ItemData, KnownItems, Lookup, ModuleScope, Names, Origin,
    Src, TypeAttrs,
};
use hd_intern::{PathTable, ShardedInterner};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_testkit::parse;
use hd_types::AdtId;
use hd_types::{InternPool, TyData};
use std::sync::Arc;

fn node<'a>(src: &Src<'a>, kind: SyntaxKind) -> Result<NodeRef<'a>, &'static str> {
    src.root()
        .descendants()
        .find(|n| n.kind() == kind)
        .ok_or("expected syntax node")
}

#[test]
fn empty_source_queries_keep_the_file_and_have_empty_ranges() {
    let parsed = parse(b"");
    let src = Src {
        parse: &parsed,
        text: "",
        file: FileId::from_raw(7),
    };
    let root = src.root();
    assert_eq!(src.head_span(root), src.span(root));
    assert_eq!(src.span(root).file, src.file);
    assert_eq!((src.span(root).lo, src.span(root).hi), (0, 0));
    assert_eq!(src.node_text(root), "");
    assert_eq!(src.tokens(root).count(), 0);
    assert_eq!(src.first_ident(root), None);
    assert_eq!(src.name_after(root, TokenKind::KwFn), None);
    for token in [TokenIdx::NONE, TokenIdx::from_raw(0)] {
        assert_eq!(src.tkind(token), None);
        assert_eq!(src.text(token), "");
        assert_eq!(src.token_span(token), src.span(root));
    }
}

#[test]
fn headers_end_before_the_body_and_bodyless_items_use_the_whole_span() -> Result<(), &'static str> {
    let text = "pub fn sample() -> i32:\n    +1\n\ntype Number = i32\n";
    let parsed = parse(text.as_bytes());
    assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
    let src = Src {
        parse: &parsed,
        text,
        file: FileId::from_raw(2),
    };
    let function = node(&src, SyntaxKind::FnDecl)?;
    let alias = node(&src, SyntaxKind::TypeDecl)?;
    assert!(src.is_pub(function));
    assert!(!src.is_pub(alias));
    let header = src.head_span(function);
    assert_eq!(
        &text[header.lo as usize..header.hi as usize],
        "pub fn sample() -> i32:"
    );
    assert!(header.hi < src.span(function).hi);
    assert_eq!(src.head_span(alias), src.span(alias));
    assert_eq!(
        src.text(src.name_after(function, TokenKind::KwFn).ok_or("name")?),
        "sample"
    );
    assert_eq!(src.name_after(alias, TokenKind::KwFn), None);
    assert_eq!(src.line_column(header.lo), (1, 1));
    Ok(())
}

#[test]
fn a_call_result_member_has_no_name_path_but_a_named_member_keeps_its_root()
-> Result<(), &'static str> {
    for (text, expected) in [
        (
            "fn f() -> void: pkg.Type.value\n",
            vec!["pkg", "Type", "value"],
        ),
        ("fn f() -> void: make().value\n", Vec::new()),
    ] {
        let parsed = parse(text.as_bytes());
        assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
        let src = Src {
            parse: &parsed,
            text,
            file: FileId::from_raw(0),
        };
        let field = src
            .root()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::FieldExpr && src.text(src.last(*n)) == "value")
            .ok_or("outer field")?;
        assert_eq!(name_path(&src, field), expected);
    }
    Ok(())
}

#[test]
fn marker_and_value_decorators_are_separated_in_source_order() -> Result<(), &'static str> {
    let text = "@first\n@cfg(false)\n@pkg.second::[i32](+1)\n@last\nfn f() -> void: pass\n";
    let parsed = parse(text.as_bytes());
    assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
    let src = Src {
        parse: &parsed,
        text,
        file: FileId::from_raw(0),
    };
    let function = node(&src, SyntaxKind::FnDecl)?;
    let values = fact_lines(&src, function, |d| src.node_text(d) == "@last");
    assert_eq!(
        values.iter().map(|n| src.node_text(*n)).collect::<Vec<_>>(),
        ["first", "pkg.second::[i32](+1)"]
    );
    let callee = callee_of(values[1]).ok_or("callee")?;
    assert_eq!(name_path(&src, callee), ["pkg", "second"]);
    Ok(())
}

struct Run {
    pool: InternPool,
    paths: PathTable,
    syms: ShardedInterner,
    known: KnownItems,
}
impl Run {
    fn new() -> Self {
        let paths = PathTable::new();
        let known = KnownItems::new(&paths);
        Self {
            pool: InternPool::new(),
            paths,
            syms: ShardedInterner::default(),
            known,
        }
    }
    fn names(&self) -> Names<'_> {
        Names {
            pool: &self.pool,
            paths: &self.paths,
            syms: &self.syms,
            known: &self.known,
        }
    }
    fn item(&self, label: &str, data: ItemData) -> Item {
        Item::new(
            self.names().item("app.data", label),
            self.syms.intern(label),
            true,
            data,
        )
    }
}

/// A module's scope of `rows`, over the paths `modules`.
fn scope_of(modules: &[&str], rows: &[(Symbol, BindingKind, u32, Origin)]) -> ModuleScope {
    let mut scope = ModuleScope {
        modules: modules.iter().map(|m| (*m).to_owned()).collect(),
        ..ModuleScope::default()
    };
    for (row, &(name, kind, value, origin)) in (0..).zip(rows) {
        scope.name.push(name);
        scope.binding.push(Binding { kind, value });
        scope.origin.push(origin);
        scope.index.insert(name, row);
    }
    scope
}

#[test]
fn a_scope_names_its_items_and_modules_and_leaves_out_what_binds_nothing() {
    let run = Run::new();
    let names = run.names();
    let symbol = |label| run.syms.intern(label);
    let value = names.item("app.data", "New").raw();
    let scope = scope_of(
        &["app.inner"],
        &[
            (symbol("inner"), BindingKind::Module, 0, Origin::Use),
            (symbol("value"), BindingKind::Item, value, Origin::Own),
            (symbol("choice"), BindingKind::Ambiguous, 2, Origin::Use),
            (symbol("broken"), BindingKind::Poison, 0, Origin::Use),
        ],
    );
    assert!(scope.bound_from_outside(symbol("inner")));
    assert!(!scope.bound_from_outside(symbol("value")));
    assert!(!scope.bound_from_outside(symbol("missing")));
    let item = hd_iface::Named::Item {
        module: "app.data".into(),
        name: "New".into(),
    };
    assert_eq!(
        scope.named(&names),
        [
            (
                "inner".to_owned(),
                hd_iface::Named::Module("app.inner".into())
            ),
            ("value".to_owned(), item),
        ]
    );
}

#[test]
fn path_resolution_distinguishes_root_modules_from_imported_nested_modules() {
    let run = Run::new();
    let names = run.names();
    let target = names.item("app.data", "Target");
    let symbol = |label| run.syms.intern(label);
    let scope = scope_of(
        &["app", "app.data"],
        &[
            (
                symbol("Target"),
                BindingKind::Item,
                target.raw(),
                Origin::Own,
            ),
            (symbol("root"), BindingKind::Module, 0, Origin::Use),
            (symbol("nested"), BindingKind::Module, 1, Origin::Use),
        ],
    );
    let exports = |module: &str, symbol| {
        (module == "app.data" && symbol == run.syms.intern("Target")).then_some(target)
    };
    for path in [
        vec!["Target"],
        vec!["root", "data", "Target"],
        vec!["nested", "Target"],
    ] {
        assert_eq!(path_def(&names, &scope, &exports, &path), Some(target));
    }
    for path in [
        vec![],
        vec!["missing"],
        vec!["Target", "member"],
        vec!["nested"],
        vec!["nested", "child", "Target"],
        vec!["root", "data", "missing"],
    ] {
        assert_eq!(path_def(&names, &scope, &exports, &path), None);
    }
}

#[test]
fn declaration_views_report_names_blocks_and_only_derived_nominal_impls() -> Result<(), &'static str>
{
    let run = Run::new();
    let names = run.names();
    let record = run.item("Record", ItemData::Struct(Vec::new(), TypeAttrs::default()));
    let target = run.pool.intern_ty(&TyData::Adt(
        AdtId::Declared(record.def),
        run.pool.list(&[]),
    ));
    let trait_ = names.known.eq;
    let implementation = |label, kind| {
        run.item(
            label,
            ItemData::Impl {
                trait_,
                trait_args: run.pool.list(&[]),
                trait_lifetimes: Vec::new(),
                self_lifetimes: Vec::new(),
                trait_slots: Vec::new(),
                self_ty: target,
                methods: Vec::new(),
                assoc: Vec::new(),
                assoc_lifetimes: Vec::new(),
                by: None,
                kind,
                fills_defaults: false,
                literal_default: false,
                self_head_params: false,
                skips: Vec::new(),
            },
        )
    };
    let derived = implementation("derived", ImplKind::Derived);
    let written = implementation("written", ImplKind::Written);
    let own = [record.clone(), derived.clone(), written];
    let unit = unit_iface(
        "app.data",
        super::resolved::held(&names, &[record.clone(), derived]),
        Vec::new(),
        Arc::from([]),
        None,
        &[],
        Vec::new(),
    );
    let unit_id = UnitId::from_raw(0);
    let index = IfaceIndex::default();
    index.insert(unit_id, &unit);
    let interfaces = [(unit_id, &unit)];
    let lookup = Lookup::new(
        &own,
        &interfaces,
        &index,
        hd_iface::iface::ImportHints::Index(&hd_iface::iface::EMPTY_IMPORT_INDEX),
    );
    let scope = scope_of(
        &["app.data"],
        &[
            (
                record.name,
                BindingKind::Item,
                record.def.raw(),
                Origin::Own,
            ),
            (
                run.syms.intern("module"),
                BindingKind::Module,
                0,
                Origin::Use,
            ),
        ],
    );
    let blocks = [NodeIdx::from_raw(4), NodeIdx::from_raw(9)];
    let view = DeclView::new(names, unit_id, &scope, &lookup, &blocks);
    assert_eq!(view.derivation_blocks(), blocks);
    let (def, item) = view.item_named("Record").ok_or("bound item")?;
    assert_eq!(def, record.def);
    assert_eq!(item, &record);
    assert!(view.item_named("module").is_none());
    assert!(view.item_named("missing").is_none());
    assert_eq!(view.display_name(def), "Record");
    assert_eq!(view.package_of(def), names.package_node(def));
    assert_eq!(
        view.derived_of(&[record.def]).collect::<Vec<_>>(),
        [(record.def, trait_), (record.def, trait_)]
    );
    Ok(())
}
