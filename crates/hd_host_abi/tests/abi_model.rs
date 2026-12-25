//! The ABI model both hosts' codecs come from (#251): every host method of
//! `hd_host_abi`'s tables with the std types its values cross as, and each
//! std data type, enum and newtype those types reach, read from `lib/std`
//! itself. The model is checked in as `host/gen/abi.json`, and both
//! hosts' codecs and method descriptors generated from it: the JS host's
//! as `host/gen/abi.ts`, the Rust codecs as
//! `crates/hd_host_abi/src/wire/types.rs` and the wasmtime host's methods
//! as `crates/hd_run_wasmtime/src/abi.rs`. These tests fail when the tables
//! or std change and the files do not. `HD_BLESS=1` rewrites them.
//!
//! A type is its source text. `Result[T, E]` (variant 0 `Ok`, 1 `Err`),
//! `T?`, `List[T]`, tuples and the primitives are the language's, and a
//! host handle (`HANDLES`) crosses as its handle number.

use hd_base::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hd_host_abi::{
    Codec, HANDLES, HostMethod, HostTrait, RUNNERS, ResourceArg, Scalar, TABLE, Wait,
};
use hd_syntax::{NodeRef, Parse, SyntaxKind};

/// The names a type text may use that std does not declare.
const LANGUAGE: &[&str] = &[
    "void", "bool", "char", "string", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32",
    "i64", "isize", "f32", "f64", "List", "Map", "Result",
];

/// A std declaration a boundary type reaches.
enum Decl {
    Struct {
        generics: Vec<String>,
        fields: Vec<(String, String)>,
    },
    Enum {
        generics: Vec<String>,
        variants: Vec<(String, Vec<(String, String)>)>,
    },
    Newtype(String),
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The source text of `n`, its whitespace collapsed.
fn text(p: &Parse, src: &str, n: NodeRef<'_>) -> String {
    let (a, _) = p.tokens.span(n.first_token());
    let (_, b) = p.tokens.span(n.last_token());
    src[a as usize..b as usize]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn name(p: &Parse, src: &str, n: NodeRef<'_>) -> Option<String> {
    n.name(&p.tokens).map(|t| p.tokens.text(t, src).to_owned())
}

fn ty(p: &Parse, src: &str, n: NodeRef<'_>) -> Option<String> {
    n.children()
        .find(|c| c.kind().is_type())
        .map(|c| text(p, src, c))
        // A `mut` mode is not part of the type that crosses the boundary.
        .map(|t| t.strip_prefix("mut ").map_or(t.clone(), str::to_owned))
}

fn generics(p: &Parse, src: &str, n: NodeRef<'_>) -> Vec<String> {
    n.child(SyntaxKind::GenericParameterList)
        .into_iter()
        .flat_map(NodeRef::children)
        .filter_map(|g| name(p, src, g))
        .collect()
}

/// Every top-level data type, enum and newtype of `lib/std`, by name, with
/// the module files that declare one of that name.
fn std_decls() -> BTreeMap<String, Vec<(String, Decl)>> {
    let mut out: BTreeMap<String, Vec<(String, Decl)>> = BTreeMap::new();
    let mut files = Vec::new();
    let mut dirs = vec![root().join("lib/std")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).expect("lib/std") {
            let path = e.expect("entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|x| x == "hd") {
                files.push(path);
            }
        }
    }
    files.sort_stable();
    for f in files {
        let src = std::fs::read_to_string(&f).expect("std file");
        let p = hd_stages::testing::parse(src.as_bytes());
        let module = f
            .strip_prefix(root())
            .unwrap_or(&f)
            .to_string_lossy()
            .into_owned();
        for n in p.tree.root().children() {
            let Some(id) = name(&p, &src, n) else {
                continue;
            };
            let block = || {
                n.child(SyntaxKind::Block)
                    .into_iter()
                    .flat_map(NodeRef::children)
            };
            let decl = match n.kind() {
                SyntaxKind::StructDecl => Decl::Struct {
                    generics: generics(&p, &src, n),
                    fields: block()
                        .filter(|c| c.kind() == SyntaxKind::DataField)
                        .filter_map(|c| Some((name(&p, &src, c)?, ty(&p, &src, c)?)))
                        .collect(),
                },
                SyntaxKind::EnumDecl => Decl::Enum {
                    generics: generics(&p, &src, n),
                    variants: block()
                        .filter(|c| c.kind() == SyntaxKind::EnumVariant)
                        .filter_map(|v| {
                            let fields = v
                                .child(SyntaxKind::ParameterList)
                                .into_iter()
                                .flat_map(NodeRef::children)
                                .filter_map(|q| Some((name(&p, &src, q)?, ty(&p, &src, q)?)))
                                .collect();
                            Some((name(&p, &src, v)?, fields))
                        })
                        .collect(),
                },
                SyntaxKind::TypeDecl => match ty(&p, &src, n) {
                    Some(of) => Decl::Newtype(of),
                    None => continue,
                },
                _ => continue,
            };
            out.entry(id).or_default().push((module.clone(), decl));
        }
    }
    out
}

/// The capitalized identifiers of a type text, in order.
fn names_in(t: &str) -> Vec<&str> {
    t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()))
        .collect()
}

fn codec(c: &Codec) -> String {
    match c {
        Codec::Void => "void".into(),
        Codec::Scalar(Scalar::I32) => "i32".into(),
        Codec::Scalar(Scalar::I64) => "i64".into(),
        Codec::Scalar(Scalar::F64) => "f64".into(),
        Codec::Buffer(t) => (*t).to_owned(),
    }
}

/// A JSON string.
fn js(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fields_json(fields: &[(String, String)]) -> String {
    let items: Vec<String> = fields
        .iter()
        .map(|(n, t)| format!("{{ \"name\": {}, \"type\": {} }}", js(n), js(t)))
        .collect();
    format!("[{}]", items.join(", "))
}

/// The three tables, by their names in the model.
fn groups() -> [(&'static str, &'static [HostTrait]); 3] {
    [
        ("traits", TABLE),
        ("runners", RUNNERS),
        ("handles", HANDLES),
    ]
}

/// What a name that a boundary type reaches is: a host handle, or a std
/// declaration and the module file that declares it.
enum Reached<'a> {
    Handle,
    Std(&'a str, &'a Decl),
}

/// Every std type the methods' types reach, by name.
fn reached(decls: &BTreeMap<String, Vec<(String, Decl)>>) -> BTreeMap<String, Reached<'_>> {
    let handles: Vec<&str> = HANDLES
        .iter()
        .filter_map(|h| h.std_path.rsplit('.').next())
        .collect();
    // Each type to visit, its generic parameters, and the module file
    // whose text names it: a trait's for its methods' types, a
    // declaration's for its fields'.
    let mut todo: Vec<(String, Vec<String>, String)> = Vec::new();
    for (_, table) in groups() {
        for t in table {
            let (module, _) = t.std_path.rsplit_once('.').expect("path");
            let file = format!(
                "lib/std/{}.hd",
                module.trim_start_matches("std.").replace('.', "/")
            );
            for m in t.methods {
                todo.extend(
                    m.params
                        .iter()
                        .map(|p| (codec(p), Vec::new(), file.clone())),
                );
                todo.push((codec(&m.result), Vec::new(), file.clone()));
            }
        }
    }
    let mut types = BTreeMap::new();
    while let Some((t, scope, from)) = todo.pop() {
        for n in names_in(&t) {
            if LANGUAGE.contains(&n) || scope.iter().any(|g| g == n) || types.contains_key(n) {
                continue;
            }
            if handles.contains(&n) {
                types.insert(n.to_owned(), Reached::Handle);
                continue;
            }
            let found = decls.get(n).map_or(&[][..], Vec::as_slice);
            // A name two modules declare, as `std.http.Method` and
            // `std.archive.zip.Method`, is the one of the module naming it.
            let local: Vec<_> = found.iter().filter(|(m, _)| *m == from).collect();
            let (module, decl) = match (found, local.as_slice()) {
                ([one], _) | (_, &[one]) => (&one.0, &one.1),
                _ => panic!("`{n}` (in `{t}`) names {} std declarations", found.len()),
            };
            match decl {
                Decl::Struct { generics, fields } => {
                    todo.extend(
                        fields
                            .iter()
                            .map(|f| (f.1.clone(), generics.clone(), module.clone())),
                    );
                }
                Decl::Enum { generics, variants } => {
                    for (_, fs) in variants {
                        todo.extend(
                            fs.iter()
                                .map(|f| (f.1.clone(), generics.clone(), module.clone())),
                        );
                    }
                }
                Decl::Newtype(of) => todo.push((of.clone(), Vec::new(), module.clone())),
            }
            types.insert(n.to_owned(), Reached::Std(module, decl));
        }
    }
    types
}

fn generics_json(generics: &[String]) -> String {
    generics
        .iter()
        .map(|g| js(g))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The model's JSON text.
fn model() -> String {
    let decls = std_decls();
    let mut out = String::from("{\n");
    for (group, table) in groups() {
        let _ = writeln!(out, "  {}: [", js(group));
        for (ti, t) in table.iter().enumerate() {
            let _ = writeln!(
                out,
                "    {{ \"key\": {}, \"std\": {}, \"methods\": [",
                js(t.key),
                js(t.std_path)
            );
            for (mi, m) in t.methods.iter().enumerate() {
                let resource = m.resource.map_or("null".to_owned(), |r| js(resource(r)));
                let params: Vec<String> = m.params.iter().map(|p| js(&codec(p))).collect();
                let _ = write!(
                    out,
                    "      {{ \"name\": {}, \"wait\": {}, \"resource\": {resource}, \"params\": [{}], \"result\": {} }}",
                    js(m.name),
                    js(wait(m.wait)),
                    params.join(", "),
                    js(&codec(&m.result))
                );
                out.push_str(if mi + 1 < t.methods.len() {
                    ",\n"
                } else {
                    "\n"
                });
            }
            out.push_str(if ti + 1 < table.len() {
                "    ]},\n"
            } else {
                "    ]}\n"
            });
        }
        out.push_str("  ],\n");
    }
    out.push_str("  \"types\": {\n");
    let rows: Vec<String> = reached(&decls)
        .iter()
        .map(|(n, r)| {
            let json = match r {
                Reached::Handle => "{ \"kind\": \"handle\" }".to_owned(),
                Reached::Std(module, Decl::Struct { generics, fields }) => format!(
                    "{{ \"kind\": \"data\", \"module\": {}, \"generics\": [{}], \"fields\": {} }}",
                    js(module),
                    generics_json(generics),
                    fields_json(fields)
                ),
                Reached::Std(module, Decl::Enum { generics, variants }) => {
                    let vs: Vec<String> = variants
                        .iter()
                        .map(|(v, fs)| {
                            format!("{{ \"name\": {}, \"fields\": {} }}", js(v), fields_json(fs))
                        })
                        .collect();
                    format!(
                        "{{ \"kind\": \"enum\", \"module\": {}, \"generics\": [{}], \"variants\": [\n      {}\n    ] }}",
                        js(module),
                        generics_json(generics),
                        vs.join(",\n      ")
                    )
                }
                Reached::Std(module, Decl::Newtype(of)) => format!(
                    "{{ \"kind\": \"newtype\", \"module\": {}, \"of\": {} }}",
                    js(module),
                    js(of)
                ),
            };
            format!("    {}: {json}", js(n))
        })
        .collect();
    out.push_str(&rows.join(",\n"));
    out.push_str("\n  }\n}\n");
    out
}

fn resource(r: ResourceArg) -> &'static str {
    match r {
        ResourceArg::Path => "path",
        ResourceArg::Host => "host",
        ResourceArg::Addr => "addr",
        ResourceArg::EnvName => "env-name",
        ResourceArg::Program => "program",
        ResourceArg::SysName => "sys-name",
    }
}

fn wait(w: Wait) -> &'static str {
    match w {
        Wait::Never => "never",
        Wait::May => "may",
    }
}

/// A parsed type text: a name and its type arguments, a tuple, or `T?`.
enum Ty {
    Named(String, Vec<Ty>),
    Tuple(Vec<Ty>),
    Option(Box<Ty>),
}

/// Parses the type text `t`.
fn parse_ty(t: &str) -> Ty {
    fn list(s: &mut &str, close: char) -> Vec<Ty> {
        let mut out = vec![one(s)];
        loop {
            *s = s.trim_start();
            if let Some(rest) = s.strip_prefix(',') {
                *s = rest;
                out.push(one(s));
            } else if let Some(rest) = s.strip_prefix(close) {
                *s = rest;
                return out;
            } else {
                panic!("a type text has `{s}` where `,` or `{close}` belongs");
            }
        }
    }
    fn one(s: &mut &str) -> Ty {
        *s = s.trim_start();
        let mut ty = if let Some(rest) = s.strip_prefix('(') {
            *s = rest;
            Ty::Tuple(list(s, ')'))
        } else {
            let end = s
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(s.len());
            assert!(end > 0, "a type text has `{s}` where a name belongs");
            let name = s[..end].to_owned();
            *s = &s[end..];
            let args = match s.strip_prefix('[') {
                Some(rest) => {
                    *s = rest;
                    list(s, ']')
                }
                None => Vec::new(),
            };
            Ty::Named(name, args)
        };
        while let Some(rest) = s.strip_prefix('?') {
            *s = rest;
            ty = Ty::Option(Box::new(ty));
        }
        ty
    }
    let mut s = t;
    let ty = one(&mut s);
    assert!(s.trim().is_empty(), "`{t}` has `{s}` after its type");
    ty
}

/// The JS codec (host/wire.ts, or a generated std type's) of `ty`;
/// `scope` holds the generic parameters in scope. `used` collects the
/// wire codecs it names.
fn js_codec(
    ty: &Ty,
    scope: &[String],
    types: &BTreeMap<String, Reached<'_>>,
    used: &mut BTreeSet<&'static str>,
) -> String {
    match ty {
        Ty::Option(inner) => {
            assert!(
                !matches!(**inner, Ty::Option(_)),
                "`T??` has no JS codec: `null` is both `.None`s"
            );
            let inner = js_codec(inner, scope, types, used);
            format!("{}({inner})", wire(used, "option"))
        }
        Ty::Tuple(ts) => {
            let ts: Vec<String> = ts.iter().map(|t| js_codec(t, scope, types, used)).collect();
            format!("{}({})", wire(used, "tuple"), ts.join(", "))
        }
        Ty::Named(name, args) => match (name.as_str(), args.as_slice()) {
            ("void", []) => wire(used, "unit"),
            ("bool", []) => wire(used, "boolean"),
            ("string", []) => wire(used, "str"),
            ("u8" | "u16" | "u32" | "usize", []) => wire(used, "unsigned"),
            ("u64", []) => wire(used, "unsigned64"),
            ("i8" | "i16" | "i32" | "isize", []) => wire(used, "signed"),
            ("i64", []) => wire(used, "signed64"),
            ("List", [Ty::Named(u8, a)]) if u8 == "u8" && a.is_empty() => wire(used, "bytes"),
            ("List", [t]) => {
                let t = js_codec(t, scope, types, used);
                format!("{}({t})", wire(used, "list"))
            }
            ("Result", [ok, err]) => {
                let ok = js_codec(ok, scope, types, used);
                let err = js_codec(err, scope, types, used);
                format!("{}({ok}, {err})", wire(used, "result"))
            }
            (g, []) if scope.iter().any(|s| s == g) => g.to_owned(),
            (n, []) if types.contains_key(n) => n.to_owned(),
            (n, args) if types.contains_key(n) => {
                let args: Vec<String> = args
                    .iter()
                    .map(|t| js_codec(t, scope, types, used))
                    .collect();
                format!("{n}({})", args.join(", "))
            }
            (n, _) => panic!("no JS codec for `{n}`: add one to host/wire.ts"),
        },
    }
}

/// The wire codec `name`, noted in `used` for the import.
fn wire(used: &mut BTreeSet<&'static str>, name: &'static str) -> String {
    used.insert(name);
    name.to_owned()
}

/// The JS value of one host method's parameter or result: a scalar is its
/// Wasm type's name, a buffer value its codec.
fn js_value(
    c: &Codec,
    types: &BTreeMap<String, Reached<'_>>,
    used: &mut BTreeSet<&'static str>,
) -> String {
    match c {
        Codec::Void => js("void"),
        Codec::Scalar(Scalar::I32) => js("i32"),
        Codec::Scalar(Scalar::I64) => js("i64"),
        Codec::Scalar(Scalar::F64) => panic!("no JS glue for an `f64` scalar yet"),
        Codec::Buffer(t) => js_codec(&parse_ty(t), &[], types, used),
    }
}

/// The std types of `types` in an order where each comes after the types
/// its fields name, so each `const` is defined before its first use.
fn ordered<'a>(types: &'a BTreeMap<String, Reached<'a>>) -> Vec<(&'a str, &'a Reached<'a>)> {
    fn visit<'a>(
        n: &'a str,
        types: &'a BTreeMap<String, Reached<'a>>,
        seen: &mut BTreeSet<&'a str>,
        out: &mut Vec<(&'a str, &'a Reached<'a>)>,
    ) {
        if !seen.insert(n) {
            return;
        }
        let r = &types[n];
        let fields: Vec<&str> = match r {
            Reached::Handle => Vec::new(),
            Reached::Std(_, Decl::Struct { fields, .. }) => {
                fields.iter().map(|f| f.1.as_str()).collect()
            }
            Reached::Std(_, Decl::Enum { variants, .. }) => variants
                .iter()
                .flat_map(|v| v.1.iter().map(|f| f.1.as_str()))
                .collect(),
            Reached::Std(_, Decl::Newtype(of)) => vec![of.as_str()],
        };
        for t in fields {
            for d in names_in(t) {
                if let Some((k, _)) = types.get_key_value(d) {
                    visit(k, types, seen, out);
                }
            }
        }
        out.push((n, r));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for n in types.keys() {
        visit(n, types, &mut seen, &mut out);
    }
    out
}

/// The fields of a data type or variant as an object of codecs, inline.
fn js_fields(
    fields: &[(String, String)],
    scope: &[String],
    types: &BTreeMap<String, Reached<'_>>,
    used: &mut BTreeSet<&'static str>,
) -> String {
    if fields.is_empty() {
        return "{}".to_owned();
    }
    let fs: Vec<String> = fields
        .iter()
        .map(|(n, t)| format!("{n}: {}", js_codec(&parse_ty(t), scope, types, used)))
        .collect();
    format!("{{ {} }}", fs.join(", "))
}

/// The text of host/gen/abi.ts: every std type the model reaches as a
/// codec, and every host method's descriptor by import module and name.
fn glue() -> String {
    let decls = std_decls();
    let types = reached(&decls);
    let mut used = BTreeSet::new();
    let mut body =
        String::from("// Each std type a host method crosses, from its declaration in lib/std.\n");
    for (n, r) in ordered(&types) {
        let def = match r {
            Reached::Handle => {
                used.insert("handle");
                "handle;".to_owned()
            }
            Reached::Std(_, Decl::Newtype(of)) => {
                let of = js_codec(&parse_ty(of), &[], &types, &mut used);
                used.insert("newtype");
                format!("newtype({of});")
            }
            Reached::Std(_, Decl::Struct { generics, fields }) => {
                used.insert("data");
                let mut s = String::from("data({\n");
                for (f, t) in fields {
                    let c = js_codec(&parse_ty(t), generics, &types, &mut used);
                    let _ = writeln!(s, "{}  {f}: {c},", indent(generics));
                }
                let _ = write!(s, "{}}});", indent(generics));
                generic(generics, &s)
            }
            Reached::Std(_, Decl::Enum { generics, variants }) => {
                used.insert("variants");
                let mut s = String::from("variants({\n");
                for (v, fs) in variants {
                    let c = js_fields(fs, generics, &types, &mut used);
                    let _ = writeln!(s, "{}  {v}: {c},", indent(generics));
                }
                let _ = write!(s, "{}}});", indent(generics));
                generic(generics, &s)
            }
        };
        let _ = writeln!(body, "export const {n} = {def}");
    }
    body.push_str(
        "\n// Each host method by import module and name (crates/hd_run_wasmtime/DESIGN.md\n\
         // §17.2): `wait` is \"never\" for one import or \"may\" for `.start` and\n\
         // `.finish`; `resource` names the argument a grant checks; a scalar\n\
         // parameter or result is its Wasm type, any other a codec over the\n\
         // exchange buffer.\n\
         export const METHODS = {\n",
    );
    let mut modules: Vec<(&str, Vec<&HostMethod>)> = Vec::new();
    for (_, table) in groups() {
        for t in table {
            match modules.iter_mut().find(|(k, _)| *k == t.key) {
                Some((_, ms)) => ms.extend(t.methods),
                None => modules.push((t.key, t.methods.iter().collect())),
            }
        }
    }
    for (key, methods) in modules {
        let _ = writeln!(body, "  {}: {{", js(&format!("hd:{key}")));
        for m in methods {
            assert!(
                m.wait == Wait::Never || !matches!(m.result, Codec::Scalar(_)),
                "`{key}` `{}` waits, so its result crosses in the buffer",
                m.name
            );
            let params: Vec<String> = m
                .params
                .iter()
                .map(|p| js_value(p, &types, &mut used))
                .collect();
            let name = if m.name.contains('.') {
                js(m.name)
            } else {
                m.name.to_owned()
            };
            used.insert("method");
            let args = [
                js(wait(m.wait)),
                m.resource.map_or("null".to_owned(), |r| js(resource(r))),
                format!("[{}]", params.join(", ")),
                js_value(&m.result, &types, &mut used),
            ];
            // oxfmt's layout: one line within 100 columns, else one
            // argument per line.
            let line = format!("    {name}: method({}),", args.join(", "));
            if line.len() <= 100 {
                let _ = writeln!(body, "{line}");
            } else {
                let _ = writeln!(body, "    {name}: method(");
                for a in args {
                    let _ = writeln!(body, "      {a},");
                }
                body.push_str("    ),\n");
            }
        }
        body.push_str("  },\n");
    }
    body.push_str("};\n");
    let names: Vec<&str> = used.into_iter().collect();
    let one_line = format!("import {{ {} }} from \"../wire.ts\";", names.join(", "));
    let import = if one_line.len() <= 100 {
        one_line
    } else {
        format!(
            "import {{\n{}}} from \"../wire.ts\";",
            names.iter().fold(String::new(), |mut s, n| {
                let _ = writeln!(s, "  {n},");
                s
            })
        )
    };
    format!(
        "// The host ABI's JS codecs and method descriptors, generated from the\n\
         // ABI model (host/gen/abi.json) by crates/hd_host_abi/tests/abi_model.rs.\n\
         // Do not edit: `HD_BLESS=1 cargo test -p hd_host_abi --test\n\
         // abi_model` rewrites it. host/wire.ts says how each value crosses.\n\
         {import}\n\n{body}"
    )
}

/// The indent of a declaration's body: one more step in a generic one's
/// arrow function.
fn indent(generics: &[String]) -> &'static str {
    if generics.is_empty() { "" } else { "  " }
}

/// A generic declaration as a function of its type parameters' codecs.
fn generic(generics: &[String], def: &str) -> String {
    if generics.is_empty() {
        def.to_owned()
    } else {
        format!("({}) =>\n  {def}", generics.join(", "))
    }
}

/// Checks `path` against `want`, or rewrites it under `HD_BLESS`.
fn check(rel: &str, want: &str) {
    let path = root().join(rel);
    if std::env::var_os("HD_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("host/gen");
        std::fs::write(&path, want).expect("write a generated file");
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "{rel} is stale: rerun with HD_BLESS=1 and check in the result"
    );
}

#[test]
fn the_checked_in_abi_model_matches_the_tables_and_std() {
    check("host/gen/abi.json", &model());
}

#[test]
fn the_checked_in_js_glue_matches_the_model() {
    check("host/gen/abi.ts", &glue());
}

/// The Rust type (`crates/hd_host_abi/src/wire.rs`, or a generated std
/// type) of `ty`; `scope` holds the generic parameters in scope.
fn rs_type(ty: &Ty, scope: &[String], types: &BTreeMap<String, Reached<'_>>) -> String {
    match ty {
        Ty::Option(inner) => format!("Option<{}>", rs_type(inner, scope, types)),
        Ty::Tuple(ts) => {
            assert!(ts.len() > 1, "a one-element tuple has no Rust codec");
            let ts: Vec<String> = ts.iter().map(|t| rs_type(t, scope, types)).collect();
            format!("({})", ts.join(", "))
        }
        Ty::Named(name, args) => match (name.as_str(), args.as_slice()) {
            ("void", []) => "()".to_owned(),
            ("string", []) => "String".to_owned(),
            (n @ ("bool" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64"), []) => {
                n.to_owned()
            }
            // Its own codec: the length, then the bytes.
            ("List", [Ty::Named(u8, a)]) if u8 == "u8" && a.is_empty() => "Vec<u8>".to_owned(),
            ("List", [t]) => format!("Vec<{}>", rs_type(t, scope, types)),
            ("Result", [ok, err]) => format!(
                "Result<{}, {}>",
                rs_type(ok, scope, types),
                rs_type(err, scope, types)
            ),
            (g, []) if scope.iter().any(|s| s == g) => g.to_owned(),
            (n, []) if types.contains_key(n) => n.to_owned(),
            (n, args) if types.contains_key(n) => {
                let args: Vec<String> = args.iter().map(|t| rs_type(t, scope, types)).collect();
                format!("{n}<{}>", args.join(", "))
            }
            (n, _) => panic!("no Rust codec for `{n}`: add one to hd_host_abi's wire.rs"),
        },
    }
}

/// A method's variant in the generated `Id`: its trait key and its name,
/// in camel case (`Net` `TcpStream.read` is `NetTcpStreamRead`).
fn rs_id(key: &str, name: &str) -> String {
    let mut out = key.to_owned();
    for word in name.split(['.', '_']) {
        let mut cs = word.chars();
        if let Some(c) = cs.next() {
            out.push(c.to_ascii_uppercase());
            out.extend(cs);
        }
    }
    out
}

/// A host method's parameter or result as an `hd_host_abi::Codec`.
fn rs_codec(c: &Codec) -> String {
    match c {
        Codec::Void => "Codec::Void".to_owned(),
        Codec::Scalar(Scalar::I32) => "Codec::Scalar(Scalar::I32)".to_owned(),
        Codec::Scalar(Scalar::I64) => "Codec::Scalar(Scalar::I64)".to_owned(),
        Codec::Scalar(Scalar::F64) => "Codec::Scalar(Scalar::F64)".to_owned(),
        Codec::Buffer(t) => format!("Codec::Buffer({})", js(t)),
    }
}

/// The generic parameters of a declaration, as Rust writes them after its
/// name.
fn rs_generics(generics: &[String]) -> String {
    if generics.is_empty() {
        String::new()
    } else {
        format!("<{}>", generics.join(", "))
    }
}

/// The Rust declaration of the std type `n`: a `wire_struct!` or
/// `wire_enum!` (`codec.rs`) that also derives its `Wire` codec.
fn rs_decl(n: &str, r: &Reached<'_>, types: &BTreeMap<String, Reached<'_>>) -> String {
    let mut s = String::new();
    let (module, decl) = match r {
        Reached::Handle => {
            let _ = writeln!(s, "/// `{n}`, a host handle: its handle number.");
            let _ = writeln!(s, "pub type {n} = Handle;");
            return s;
        }
        Reached::Std(module, decl) => (module, decl),
    };
    let doc = format!("    /// `{n}` of `{module}`.");
    match decl {
        Decl::Newtype(of) => {
            let of = rs_type(&parse_ty(of), &[], types);
            let _ = writeln!(
                s,
                "wire_struct! {{\n{doc}\n    pub struct {n}(pub {of});\n}}"
            );
        }
        Decl::Struct { generics, fields } => {
            assert!(!fields.is_empty(), "`{n}` has no fields to cross");
            let _ = writeln!(s, "wire_struct! {{\n{doc}");
            let _ = writeln!(s, "    pub struct {n}{} {{", rs_generics(generics));
            for (f, t) in fields {
                let _ = writeln!(
                    s,
                    "        pub {f}: {},",
                    rs_type(&parse_ty(t), generics, types)
                );
            }
            let _ = writeln!(s, "    }}\n}}");
        }
        Decl::Enum { generics, variants } => {
            let _ = writeln!(s, "wire_enum! {{\n{doc}");
            let _ = writeln!(s, "    pub enum {n}{} {{", rs_generics(generics));
            for (i, (v, fs)) in variants.iter().enumerate() {
                if fs.is_empty() {
                    let _ = writeln!(s, "        {i} => {v},");
                } else {
                    let fs: Vec<String> = fs
                        .iter()
                        .map(|(f, t)| format!("{f}: {}", rs_type(&parse_ty(t), generics, types)))
                        .collect();
                    let _ = writeln!(s, "        {i} => {v} {{ {} }},", fs.join(", "));
                }
            }
            let _ = writeln!(s, "    }}\n}}");
        }
    }
    s
}

/// The text of `crates/hd_host_abi/src/wire/types.rs`: every std type the
/// model reaches as a Rust type with its `Wire` codec.
fn wire_types() -> String {
    let decls = std_decls();
    let types = reached(&decls);
    for own in [
        "Codec",
        "Handle",
        "HostMethod",
        "Id",
        "METHODS",
        "ResourceArg",
        "Scalar",
        "Wait",
        "wire_enum",
        "wire_struct",
    ] {
        assert!(
            !types.contains_key(own),
            "the std type `{own}` has the name of an item of the generated Rust"
        );
    }
    let mut out = String::from(
        "//! The host ABI's Rust codecs, generated from the ABI model\n\
         //! (`host/gen/abi.json`) by `crates/hd_host_abi/tests/abi_model.rs`.\n\
         //! Do not edit: `HD_BLESS=1 cargo test -p hd_host_abi --test abi_model`\n\
         //! rewrites it. `wire.rs` says how each value crosses.\n\
         //!\n\
         //! Each std type a host method crosses is a Rust type of the same name\n\
         //! and shape: a data type a struct, an enum an enum, a newtype a tuple\n\
         //! struct, a host handle a `Handle`; `T?` is `Option`, `List[T]` a\n\
         //! `Vec` and `string` a `String`.\n\n",
    );
    // The `codec.rs` items the declarations name, in rustfmt's order.
    let mut codec = BTreeSet::new();
    for r in types.values() {
        codec.insert(match r {
            Reached::Handle => "Handle",
            Reached::Std(_, Decl::Enum { .. }) => "wire_enum",
            Reached::Std(..) => "wire_struct",
        });
    }
    let codec: Vec<&str> = codec.into_iter().collect();
    let _ = writeln!(out, "use crate::wire::{{{}}};", codec.join(", "));
    for (n, r) in &types {
        out.push('\n');
        out.push_str(&rs_decl(n, r, &types));
    }
    let held: Vec<String> = holding(&types)
        .into_iter()
        .map(|n| format!("    {},\n", js(&n)))
        .collect();
    let _ = write!(
        out,
        "\n/// The std types whose value holds a host handle, itself or in a field:\n\
         /// a call that returns one returns a live resource.\n\
         pub const HOLDS_HANDLE: &[&str] = &[\n{}];\n",
        held.concat()
    );
    out
}

/// The reached types whose value holds a host handle: each handle, and,
/// to a fixed point, each declaration whose field types name one. O(T·F)
/// per round over T types of F fields, and at most T rounds.
fn holding(types: &BTreeMap<String, Reached<'_>>) -> BTreeSet<String> {
    let mut held: BTreeSet<String> = types
        .iter()
        .filter(|(_, r)| matches!(r, Reached::Handle))
        .map(|(n, _)| n.clone())
        .collect();
    loop {
        let before = held.len();
        for (n, r) in types {
            let Reached::Std(_, decl) = r else { continue };
            let fields: Vec<&str> = match decl {
                Decl::Struct { fields, .. } => fields.iter().map(|f| f.1.as_str()).collect(),
                Decl::Enum { variants, .. } => variants
                    .iter()
                    .flat_map(|v| v.1.iter().map(|f| f.1.as_str()))
                    .collect(),
                Decl::Newtype(t) => vec![t.as_str()],
            };
            let names = |t: &str| {
                t.split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| held.contains(word))
            };
            if fields.iter().any(|t| names(t)) {
                held.insert(n.clone());
            }
        }
        if held.len() == before {
            return held;
        }
    }
}

/// The text of `crates/hd_run_wasmtime/src/abi.rs`: every host method's
/// descriptor, beside the std types of `hd_host_abi::wire::types`.
fn wasmtime_glue() -> String {
    let mut out = String::from(
        "//! The host ABI's wasmtime method descriptors, generated from the ABI\n\
         //! model (`host/gen/abi.json`) by `crates/hd_host_abi/tests/abi_model.rs`.\n\
         //! Do not edit: `HD_BLESS=1 cargo test -p hd_host_abi --test abi_model`\n\
         //! rewrites it. The std types the methods cross, with their codecs,\n\
         //! are `hd_host_abi::wire::types`.\n\n\
         pub use hd_host_abi::wire::types::*;\n\
         use hd_host_abi::{Codec, ResourceArg, Scalar, Wait};\n",
    );
    out.push_str(
        "\n/// A host method of the ABI model, by its trait key and name.\n\
         #[derive(Clone, Copy, Debug, PartialEq, Eq)]\n\
         pub enum Id {\n",
    );
    let mut rows = Vec::new();
    let mut keys: Vec<&str> = Vec::new();
    for (_, table) in groups() {
        for t in table {
            if !keys.contains(&t.key) {
                keys.push(t.key);
            }
            for m in t.methods {
                let id = rs_id(t.key, m.name);
                let _ = writeln!(out, "    {id},");
                rows.push((id, t.key, m));
            }
        }
    }
    out.push_str(
        "}\n\n\
         /// A host trait of the ABI model, by its key: the import module\n\
         /// `hd:<key>` its own methods and its handles' methods share.\n\
         #[derive(Clone, Copy, Debug, PartialEq, Eq)]\n\
         pub enum Trait {\n",
    );
    for key in &keys {
        let _ = writeln!(out, "    {key},");
    }
    out.push_str(
        "}\n\n\
         impl Trait {\n    \
             /// The import module of the trait's methods.\n    \
             #[must_use]\n    \
             pub const fn module(self) -> &'static str {\n        \
                 match self {\n",
    );
    for key in &keys {
        let _ = writeln!(
            out,
            "            Self::{key} => {},",
            js(&format!("hd:{key}"))
        );
    }
    out.push_str(
        "        }\n    \
             }\n\
         }\n\n\
         /// A host method (`crates/hd_run_wasmtime/DESIGN.md` §17.2): `wait` is\n\
         /// `Never` for one import or `May` for `.start` and `.finish`;\n\
         /// `resource` names the argument a grant checks; each parameter and the\n\
         /// result is a scalar or a value of the std type it names in the\n\
         /// exchange buffer.\n\
         #[derive(Debug)]\n\
         pub struct HostMethod {\n    \
             pub id: Id,\n    \
             pub trait_: Trait,\n    \
             pub name: &'static str,\n    \
             pub wait: Wait,\n    \
             pub resource: Option<ResourceArg>,\n    \
             pub params: &'static [Codec],\n    \
             pub result: Codec,\n\
         }\n\n\
         impl HostMethod {\n    \
             const fn new(\n        \
                 id: Id,\n        \
                 trait_: Trait,\n        \
                 name: &'static str,\n        \
                 wait: Wait,\n        \
                 resource: Option<ResourceArg>,\n        \
                 params: &'static [Codec],\n        \
                 result: Codec,\n    \
             ) -> Self {\n        \
                 Self {\n            \
                     id,\n            \
                     trait_,\n            \
                     name,\n            \
                     wait,\n            \
                     resource,\n            \
                     params,\n            \
                     result,\n        \
                 }\n    \
             }\n\
         }\n\n\
         /// Each host method by import module and name: its id, trait, name,\n\
         /// wait, resource, parameters and result.\n\
         #[rustfmt::skip]\n\
         pub static METHODS: &[HostMethod] = &[\n",
    );
    for (id, key, m) in rows {
        let resource = m
            .resource
            .map_or("None".to_owned(), |r| format!("Some(ResourceArg::{r:?})"));
        let params: Vec<String> = m.params.iter().map(rs_codec).collect();
        let head = format!(
            "    HostMethod::new(Id::{id}, Trait::{key}, {}, Wait::{:?}, {resource},",
            js(m.name),
            m.wait
        );
        let tail = format!("&[{}], {}),", params.join(", "), rs_codec(&m.result));
        // One line, or the codecs on a second when it would pass 100 columns.
        if head.len() + 1 + tail.len() <= 100 {
            let _ = writeln!(out, "{head} {tail}");
        } else {
            let _ = writeln!(out, "{head}\n        {tail}");
        }
    }
    out.push_str("];\n");
    out
}

#[test]
fn the_checked_in_wasmtime_codecs_match_the_model() {
    check("crates/hd_host_abi/src/wire/types.rs", &wire_types());
    check("crates/hd_run_wasmtime/src/abi.rs", &wasmtime_glue());
}

// The same category and message feed both hosts. Text with {value} or {millis}
// generates a formatter in each binding, never a runtime template parser.
// Empty categories denote notices and status lines.
const HOST_TEXTS: &[(&str, &str, &str)] = &[
    (
        "DEADLOCK",
        "suspension-deadlock",
        "the program waits, but no host operation is pending",
    ),
    (
        "STACK",
        "stack-exhausted",
        "the call stack ran out; check for recursion that never ends",
    ),
    (
        "HEAP",
        "heap-exhausted",
        "the program heap cannot allocate more memory",
    ),
    (
        "EXCHANGE",
        "heap-exhausted",
        "the exchange buffer cannot grow",
    ),
    (
        "TIME_LIMIT",
        "time-limit",
        "the program exceeded its time limit",
    ),
    (
        "test_timeout",
        "time-limit",
        "the test case ran longer than its timeout of {millis}ms",
    ),
    (
        "fact_head",
        "fact-evaluation-failed",
        "{category}: the facts of `{value}` panicked with ",
    ),
    ("CONTRACT", "host-contract", ""),
    ("UNSUPPORTED", "durable-unsupported", ""),
    (
        "env_notice",
        "",
        "hd: env {value} is set but not granted; run with --cap Env={value}",
    ),
    ("CANCELLED", "", "cancelled\n"),
    ("ABANDONED", "", "cancelled, cleanup abandoned\n"),
    ("STOPPED", "", "stopped\n"),
];

#[test]
fn host_panic_categories_are_specified() -> std::io::Result<()> {
    let flow = std::fs::read_to_string(root().join("spec/lang/06-control-flow.md"))?;
    let categories: BTreeSet<_> = flow
        .lines()
        .filter(|line| line.contains("r[flow.panic.known-categories]"))
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .collect();
    for &(name, category, _) in HOST_TEXTS {
        assert!(
            category.is_empty() || categories.contains(category),
            "{name}: {category}"
        );
    }
    Ok(())
}

#[test]
fn host_text_bindings_match_the_catalogue() -> std::fmt::Result {
    let header = "// Generated by HD_BLESS=1 cargo test -p hd_host_abi --test abi_model.\n";
    let mut rust = header.to_owned();
    let mut ts = header.to_owned();
    // cost: one emission per entry, linear in catalogue and output bytes.
    for &(name, category, text) in HOST_TEXTS {
        if !category.is_empty() {
            let key = format!("{}_CATEGORY", name.to_ascii_uppercase());
            writeln!(rust, "pub const {key}: &str = {category:?};")?;
            writeln!(ts, "export const {key} = {category:?};")?;
        }
        if text.is_empty() {
            continue;
        }
        if text.contains('{') {
            let (rs_type, ts_type) = if text.contains("{millis}") {
                ("i64", "number")
            } else {
                ("&str", "string")
            };
            let text = text
                .replace("{millis}", "{value}")
                .replace("{category}", category);
            writeln!(
                rust,
                "#[must_use]\npub fn {name}(value: {rs_type}) -> String {{\n    format!({text:?})\n}}"
            )?;
            let template = text.replace('`', "\\`").replace("{value}", "${value}");
            writeln!(
                ts,
                "export function {name}(value: {ts_type}): string {{\n  return `{template}`;\n}}"
            )?;
        } else {
            let rs = format!("pub const {name}: &str =");
            let js = format!("export const {name} =");
            let literal = format!("{text:?};");
            let wrap = |prefix: &str, indent| {
                if prefix.len() + 1 + literal.len() > 100 {
                    indent
                } else {
                    " "
                }
            };
            writeln!(rust, "{rs}{}{literal}", wrap(&rs, "\n    "))?;
            writeln!(ts, "{js}{}{literal}", wrap(&js, "\n  "))?;
        }
    }
    check("crates/hd_host_abi/src/messages.rs", &rust);
    check("host/gen/messages.ts", &ts);
    Ok(())
}
