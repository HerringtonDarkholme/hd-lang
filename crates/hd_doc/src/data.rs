//! The data file beside each HTML page (#3318, `HD_DOC.md` "Shared
//! semantic data"): the facts of the code the page shows, so the page
//! carries none of its own. The schema is v1, as `ui/src/data.ts` types
//! it. The renderer records each code block as it writes it ([`Shown`]):
//! its text, the module its names resolve in and the generics in scope.
//! Every fact is then the compiler's: a type name links to the item it
//! resolves to in that module's scope (`cli.doc.link.scope`), and each
//! generic and lifetime is bound to the parameter list that declares it.
//! What does not resolve is left out, and the page stays as it is.
//!
//! An example's facts come from checking it as the doc test it is
//! ([`Examples`]): each identifier's item, or the local it is, with the
//! local's type and the place it borrows from where the checker
//! establishes them. An example is one block, its whole code: Show all
//! code reveals its hidden lines in place (`cli.doc.example.hidden`).
//!
//! A block is keyed by its text as the page shows it: FNV-1a over its
//! UTF-16 units, the `textContent` the page script reads.

use std::collections::BTreeMap;

use hd_base::{HashMap, SliceSort as _};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use serde_json::{Map, Value, json};

use crate::DocFile;
use crate::facts::{Examples, Fact, Spot};
use crate::items::{Item, Lifecycle};
use crate::links::Links;

/// A code block's key: FNV-1a over its text's UTF-16 units, as 8 hex
/// digits (`blockKey` in `ui/src/data.ts`).
pub(crate) fn block_key(text: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in text.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// The code blocks the renderer showed, page by page.
#[derive(Default)]
pub(crate) struct Shown {
    pages: Vec<ShownPage>,
    /// The search index's symbols, as the pages show them.
    symbols: Vec<Symbol>,
}

/// One symbol of the search index: a module, an item or a member.
struct Symbol {
    /// The module whose shard holds it: the module page that shows it.
    shard: String,
    id: String,
    kind: &'static str,
    qualified: String,
    /// The declaration as the page writes it, with the generics in scope.
    decl: Option<(String, Vec<String>)>,
    /// The first paragraph of its documentation, as Markdown.
    summary: String,
    /// The module its names resolve in.
    source: String,
    /// Its page and anchor, relative to the documentation root.
    url: String,
    /// The type `self` stands for, for a member.
    owner: Option<String>,
    /// The implementation head a member is declared under.
    block: Option<String>,
    /// Its lifecycle marks.
    marks: Vec<Lifecycle>,
}

struct ShownPage {
    /// The page's path without `.html`.
    stem: String,
    id: String,
    /// The type `self` stands for on the page.
    self_ty: Option<String>,
    /// Each block's text, its module and the generics in scope.
    blocks: Vec<(String, String, Vec<String>)>,
    /// The generics in scope of each member's declaration, by its text:
    /// its impl block's or its item's, which its own list does not hold.
    outer: HashMap<String, Vec<String>>,
    /// The marked symbols the page shows: id, module and marks.
    marks: Vec<(String, String, Vec<Lifecycle>)>,
    /// Each `hd` example's code as written between its fences.
    examples: Vec<String>,
}

impl Shown {
    /// Starts the record of the page at `stem`, whose symbol is `id`.
    pub(crate) fn page(&mut self, stem: &str, id: &str, self_ty: Option<String>) {
        self.pages.push(ShownPage {
            stem: stem.to_owned(),
            id: id.to_owned(),
            self_ty,
            blocks: Vec::new(),
            outer: HashMap::default(),
            marks: Vec::new(),
            examples: Vec::new(),
        });
    }

    /// A symbol of the search index, shown on the page last started.
    fn symbol(&mut self, symbol: Symbol) {
        if !symbol.marks.is_empty()
            && let Some(page) = self.pages.last_mut()
        {
            page.marks.push((
                symbol.id.clone(),
                symbol.source.clone(),
                symbol.marks.clone(),
            ));
        }
        self.symbols.push(symbol);
    }

    /// An `hd` example shown on the page last started.
    pub(crate) fn example(&mut self, code: &str) {
        if let Some(page) = self.pages.last_mut() {
            page.examples.push(code.to_owned());
        }
    }

    /// A block shown on the page last started.
    pub(crate) fn block(&mut self, text: &str, module: &str, generics: &[String]) {
        if let Some(page) = self.pages.last_mut() {
            page.blocks
                .push((text.to_owned(), module.to_owned(), generics.to_vec()));
        }
    }

    /// A module's symbol: its page, its documentation's summary and its
    /// lifecycle marks.
    pub(crate) fn module(&mut self, full: &str, stem: &str, summary: String, marks: &[Lifecycle]) {
        self.symbol(Symbol {
            shard: full.to_owned(),
            id: full.to_owned(),
            kind: "module",
            qualified: full.to_owned(),
            decl: None,
            summary,
            source: full.to_owned(),
            url: format!("{stem}.html"),
            owner: None,
            block: None,
            marks: marks.to_vec(),
        });
    }

    /// An item's symbol and its members', on the module page of `full`
    /// and the item's own page at `item_stem`, declared in `source`.
    pub(crate) fn item(
        &mut self,
        full: &str,
        source: &str,
        item_stem: &str,
        kind: &str,
        it: &Item,
    ) {
        let s = &it.section;
        let id = format!("{full}.{}", s.anchor);
        let url = format!("{item_stem}.html");
        self.symbol(Symbol {
            shard: full.to_owned(),
            id: id.clone(),
            kind: kind_word(kind),
            qualified: id.clone(),
            decl: Some((s.signature.text.clone(), s.signature.generic_names.clone())),
            summary: crate::summary(&s.doc),
            source: source.to_owned(),
            url: url.clone(),
            owner: None,
            block: None,
            marks: s.marks.clone(),
        });
        let owner = self_type(kind, &s.anchor, &s.signature.text);
        let own: Vec<String> = declared_generics(&s.signature.text)
            .into_iter()
            .map(|g| g.0)
            .collect();
        for m in &it.members {
            // A method sees its impl block's parameters; a field, variant
            // or trait member the item's own.
            let mut generics: Vec<String> = m.block.and_then(|b| it.blocks.get(b)).map_or_else(
                || own.clone(),
                |h| {
                    declared_generics(&h.text)
                        .into_iter()
                        .map(|g| g.0)
                        .collect()
                },
            );
            generics.extend(m.signature.generic_names.iter().cloned());
            if let Some(page) = self.pages.last_mut() {
                page.outer
                    .insert(m.signature.text.clone(), generics.clone());
            }
            let name = m
                .anchor
                .rsplit_once('.')
                .map_or(m.anchor.as_str(), |(_, n)| n);
            self.symbol(Symbol {
                shard: full.to_owned(),
                id: format!("{full}.{}", m.anchor),
                kind: member_kind(m.method, &m.signature.text, kind),
                qualified: format!("{}.{name}", s.anchor),
                decl: Some((m.signature.text.clone(), generics)),
                summary: crate::summary(&m.doc),
                source: source.to_owned(),
                url: format!("{url}#{}", m.anchor),
                owner: owner.clone(),
                block: m
                    .block
                    .and_then(|b| it.blocks.get(b))
                    .map(|h| h.text.clone()),
                marks: m.marks.clone(),
            });
        }
        // Undocumented fields, variants and associated types have no row:
        // the page anchors them inside the item's declaration, as
        // `<item>.<name>`, and their text is that span, dedented.
        for (range, name) in &s.signature.inline {
            let Some(span) = s.signature.text.get(range.clone()) else {
                continue;
            };
            let decl: Vec<&str> = span
                .trim_start_matches('\n')
                .split('\n')
                .map(|l| l.strip_prefix("    ").unwrap_or(l))
                .collect();
            let decl = decl.join("\n");
            self.symbol(Symbol {
                shard: full.to_owned(),
                id: format!("{full}.{}.{name}", s.anchor),
                kind: member_kind(false, &decl, kind),
                qualified: format!("{}.{name}", s.anchor),
                decl: Some((decl, own.clone())),
                summary: String::new(),
                source: source.to_owned(),
                url: format!("{url}#{}.{name}", s.anchor),
                owner: owner.clone(),
                block: None,
                marks: Vec::new(),
            });
        }
    }
}

/// What previews call a member of an item of `kind`.
fn member_kind(method: bool, text: &str, kind: &str) -> &'static str {
    if method {
        "method"
    } else if text.trim_start().starts_with("type ") {
        "associated type"
    } else if kind == "enum" {
        "variant"
    } else {
        "field"
    }
}

/// The kind of an item as previews name it.
fn kind_word(kind: &str) -> &'static str {
    match kind {
        "struct" => "struct",
        "enum" => "enum",
        "trait" => "trait",
        "type" => "type alias",
        "fn" => "function",
        "let" => "constant",
        "builtin" => "built-in type",
        _ => "item",
    }
}

/// UTF-16 offsets of a text, by byte offset.
struct Units(Vec<u32>);

impl Units {
    fn new(text: &str) -> Self {
        let mut at = vec![0; text.len() + 1];
        let mut n = 0u32;
        for (i, c) in text.char_indices() {
            at[i] = n;
            n += u32::try_from(c.len_utf16()).unwrap_or(2);
        }
        at[text.len()] = n;
        Self(at)
    }
    fn of(&self, byte: usize) -> u32 {
        self.0.get(byte).copied().unwrap_or(0)
    }
}

/// What a block's binding is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind {
    Generic,
    Lifetime,
    Local,
}

impl Bind {
    /// A generic or a lifetime, by how its name is written.
    fn parameter(name: &str) -> Self {
        if name.starts_with('\'') {
            Self::Lifetime
        } else {
            Self::Generic
        }
    }
}

/// One binding of a block: a generic, a lifetime or an example's local.
struct Binding {
    name: String,
    kind: Bind,
    /// The declaring token, when the block shows it.
    decl: Option<(u32, u32)>,
    /// Its bound as written: `Ord` in `T < Ord`.
    bound: Option<String>,
    /// A local's type as the checker prints it.
    ty: Option<String>,
    /// The place a local borrows from, when the checker establishes one
    /// and the block shows it.
    borrows: Option<(u32, u32)>,
}

/// The facts of one code block: token spans, each a symbol or a binding.
#[derive(Default)]
struct Block {
    tokens: Vec<(u32, u32, Value)>,
    bindings: Vec<Binding>,
}

impl Block {
    fn json(mut self) -> Value {
        self.tokens.sort_stable_by_key(|t| (t.0, t.1));
        let tokens: Vec<Value> = self
            .tokens
            .into_iter()
            .map(|(lo, hi, what)| json!([lo, hi, what]))
            .collect();
        let mut out = Map::new();
        out.insert("t".to_owned(), Value::Array(tokens));
        if !self.bindings.is_empty() {
            let bindings = self
                .bindings
                .into_iter()
                .map(|b| {
                    let mut o = Map::new();
                    o.insert("n".to_owned(), json!(b.name));
                    let kind = match b.kind {
                        Bind::Generic => "generic",
                        Bind::Lifetime => "lifetime",
                        Bind::Local => "local",
                    };
                    o.insert("k".to_owned(), json!(kind));
                    if let Some((lo, hi)) = b.decl {
                        o.insert("d".to_owned(), json!([lo, hi]));
                    }
                    if let Some(w) = b.bound {
                        o.insert("w".to_owned(), json!(w));
                    }
                    if let Some(t) = b.ty {
                        o.insert("t".to_owned(), json!(t));
                    }
                    if let Some((lo, hi)) = b.borrows {
                        o.insert("f".to_owned(), json!([lo, hi]));
                    }
                    Value::Object(o)
                })
                .collect();
            out.insert("b".to_owned(), Value::Array(bindings));
        }
        Value::Object(out)
    }
}

fn node_text<'s>(text: &'s str, toks: &hd_syntax::TokenBuf, node: NodeRef<'_>) -> &'s str {
    let lo = toks.start[node.first_token().idx()] as usize;
    let hi = toks.end[node.last_token().idx()] as usize;
    &text[lo..hi.max(lo)]
}

/// The generic parameters and lifetimes a declaration's own brackets
/// declare: name, bound as written, and the name's byte span in `text`.
fn declared_generics(text: &str) -> Vec<(String, Option<String>, (usize, usize))> {
    let parse = hd_syntax::parse(text.as_bytes());
    let toks = &parse.tokens;
    let Some(decl) = parse.tree.root().children().next() else {
        return Vec::new();
    };
    let Some(list) = decl
        .children()
        .find(|c| c.kind() == SyntaxKind::GenericParameterList)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for param in list.children() {
        let Some(t) = param
            .direct_tokens()
            .find(|&t| matches!(toks.kind(t), TokenKind::Ident | TokenKind::Lifetime))
        else {
            continue;
        };
        let span = (toks.start[t.idx()] as usize, toks.end[t.idx()] as usize);
        let bound = param
            .children()
            .find(|c| c.kind() == SyntaxKind::BoundList)
            .map(|b| {
                let bound = node_text(text, toks, b).trim();
                bound.strip_prefix('<').unwrap_or(bound).trim().to_owned()
            });
        out.push((text[span.0..span.1].to_owned(), bound, span));
    }
    out
}

/// The facts of a declaration's text: each type path that resolves from
/// `module`, by its symbol, and each generic or lifetime in scope, its
/// own and the owner's `outer`, by its binding.
fn signature_block(text: &str, module: &str, outer: &[String], links: &Links<'_>) -> Block {
    let units = Units::new(text);
    let mut block = Block::default();
    let mut index = HashMap::<String, usize>::default();
    for (name, bound, (lo, hi)) in declared_generics(text) {
        index.insert(name.clone(), block.bindings.len());
        block.bindings.push(Binding {
            kind: Bind::parameter(&name),
            name,
            decl: Some((units.of(lo), units.of(hi))),
            bound,
            ty: None,
            borrows: None,
        });
    }
    let lexed = hd_syntax::lex(text.as_bytes());
    let toks = &lexed.tokens;
    let mut i = 0;
    while i < toks.kind.len() {
        let kind = toks.kind[i];
        let (lo, hi) = (toks.start[i] as usize, toks.end[i] as usize);
        let after_dot = i > 0 && toks.kind[i - 1] == TokenKind::Dot;
        let word = &text[lo..hi];
        if matches!(kind, TokenKind::Ident | TokenKind::Lifetime) && !after_dot {
            let known = index.get(word).copied().or_else(|| {
                outer.iter().any(|g| g == word).then(|| {
                    block.bindings.push(Binding {
                        name: word.to_owned(),
                        kind: Bind::parameter(word),
                        decl: None,
                        bound: None,
                        ty: None,
                        borrows: None,
                    });
                    index.insert(word.to_owned(), block.bindings.len() - 1);
                    block.bindings.len() - 1
                })
            });
            if let Some(b) = known {
                block.tokens.push((units.of(lo), units.of(hi), json!(b)));
                i += 1;
                continue;
            }
        }
        // A type path, `List` or `std.io.Write`: its last segment names it.
        if kind == TokenKind::Ident && !after_dot {
            let mut end = i;
            while end + 2 < toks.kind.len()
                && toks.kind[end + 1] == TokenKind::Dot
                && toks.kind[end + 2] == TokenKind::Ident
            {
                end += 2;
            }
            let path = &text[lo..toks.end[end] as usize];
            let last = path.rsplit('.').next().unwrap_or(path);
            if last.starts_with(|c: char| c.is_ascii_uppercase())
                && let Some(id) = links.symbol(module, path)
            {
                let (plo, phi) = (toks.start[end] as usize, toks.end[end] as usize);
                block.tokens.push((units.of(plo), units.of(phi), json!(id)));
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    block
}

/// The type `self` stands for on an item's page: the type with its
/// parameters, `List[T]`, or `Self` in a trait.
pub(crate) fn self_type(kind: &str, name: &str, signature: &str) -> Option<String> {
    match kind {
        "trait" => Some("Self".to_owned()),
        "struct" | "enum" | "builtin" => {
            let names: Vec<String> = declared_generics(signature)
                .into_iter()
                .map(|g| g.0)
                .collect();
            Some(if names.is_empty() {
                name.to_owned()
            } else {
                format!("{name}[{}]", names.join(", "))
            })
        }
        _ => None,
    }
}

/// The data file of each page the renderer recorded, `data/<page>.json`,
/// and the search index: `data/search/<module>.json`, one shard of
/// symbols per module, and `data/search/index.json`, which lists the
/// shards and the public implementations.
pub(crate) fn files(shown: Shown, links: &Links<'_>, examples: Option<&Examples>) -> Vec<DocFile> {
    let mut out = page_files(shown.pages, links, examples);
    let mut shards = BTreeMap::<String, Map<String, Value>>::new();
    // Built-ins have no import to resolve. Index their documented homes once.
    let builtins: HashMap<_, _> = shown
        .symbols
        .iter()
        .filter(|s| s.kind == "built-in type")
        .filter_map(|s| {
            s.id.rsplit_once('.')
                .map(|(_, name)| (name.to_owned(), s.id.clone()))
        })
        .collect();
    // A single capital can name a real type even in a different shard.
    let mut letters = std::collections::BTreeSet::new();
    for s in shown.symbols {
        if matches!(
            s.kind,
            "struct" | "enum" | "trait" | "type alias" | "built-in type"
        ) && let Some((_, name)) = s.id.rsplit_once('.')
            && name.len() == 1
            && name.as_bytes()[0].is_ascii_uppercase()
        {
            letters.insert(name.to_owned());
        }
        let sym = symbol(&s, links, &builtins);
        shards.entry(s.shard).or_default().insert(s.id, sym);
    }
    let index = json!({
        "v": 1,
        "shards": shards.keys().collect::<Vec<_>>(),
        "impls": implementors(links, &builtins),
        "letters": letters,
    });
    out.push(DocFile {
        path: "data/search/index.json".to_owned(),
        text: index.to_string(),
    });
    for (module, symbols) in shards {
        out.push(DocFile {
            path: format!("data/search/{module}.json"),
            text: Value::Object(symbols).to_string(),
        });
    }
    out
}

/// A symbol as the search shard holds it (`Sym` in `ui/src/data.ts`):
/// kind, qualified name, declaration text and its highlight runs, summary
/// HTML, URL, and for a callable whether it suspends, its input types and
/// its result type, `Self` written as the owner.
fn symbol(s: &Symbol, links: &Links<'_>, builtins: &HashMap<String, String>) -> Value {
    let mut o = Map::new();
    o.insert("k".to_owned(), json!(s.kind));
    o.insert("q".to_owned(), json!(s.qualified));
    if let Some((decl, generics)) = &s.decl {
        let block = signature_block(decl, &s.source, generics, links);
        o.insert("d".to_owned(), json!(decl));
        o.insert("h".to_owned(), Value::Array(highlight(decl, &block)));
        if let Some((suspends, mut inputs, result)) = callable(decl, "Self") {
            let vars: hd_base::HashSet<_> =
                block.bindings.iter().map(|b| b.name.as_str()).collect();
            let owner = s.owner.as_deref().map(|ty| {
                let args = ty.find('[').map_or("", |at| &ty[at..]);
                format!(
                    "{}.{}{args}",
                    s.shard,
                    s.qualified.split('.').next().unwrap_or(ty)
                )
            });
            let resolve = |ty: &str| {
                search_type(ty, |path| {
                    if path == "Self" {
                        owner.clone()
                    } else if vars.contains(path) {
                        None
                    } else {
                        builtins
                            .get(path)
                            .cloned()
                            .or_else(|| links.symbol(&s.source, path))
                    }
                })
            };
            for input in &mut inputs {
                *input = resolve(input);
            }
            let result = resolve(&result);
            let mut params = Map::new();
            for binding in &block.bindings {
                if binding.decl.is_some() && !binding.name.starts_with('\'') {
                    params.insert(
                        binding.name.clone(),
                        json!(binding.bound.as_deref().map(resolve)),
                    );
                }
            }
            if !params.is_empty() {
                o.insert("g".to_owned(), Value::Object(params));
            }
            if suspends {
                o.insert("x".to_owned(), json!(1));
            }
            o.insert("i".to_owned(), json!(inputs));
            o.insert("r".to_owned(), json!(result));
        }
    }
    if !s.summary.is_empty() {
        let resolved = crate::from_root(links, &s.summary, &s.source, "html");
        o.insert(
            "s".to_owned(),
            json!(crate::markup::summary_html(&resolved)),
        );
    }
    o.insert("u".to_owned(), json!(s.url));
    if let Some(owner) = &s.owner {
        o.insert("o".to_owned(), json!(owner));
    }
    if let Some(b) = &s.block {
        o.insert("b".to_owned(), json!(b));
    }
    o.extend(marks(&s.marks, &s.source, links));
    Value::Object(o)
}

/// A symbol's lifecycle marks (`cli.doc.lifecycle`): `dep` when it is
/// deprecated and `exp` when it is experimental, each its message as
/// inline HTML, empty for a bare mark.
fn marks(marks: &[Lifecycle], module: &str, links: &Links<'_>) -> Map<String, Value> {
    marks
        .iter()
        .map(|m| {
            let key = match m.kind {
                hd_resolve::MarkKind::Deprecated => "dep",
                hd_resolve::MarkKind::Experimental => "exp",
            };
            let message = m.message.as_deref().map_or_else(String::new, |text| {
                crate::markup::summary_html(&crate::from_root(links, text, module, "html"))
            });
            (key.to_owned(), json!(message))
        })
        .collect()
}

/// The public implementor index, as the trait pages list it: `[trait id,
/// head as written, type id or null, 1 when derived]`, by trait, then
/// type. Generic traits append their resolved arguments after the flag.
fn implementors(links: &Links<'_>, builtins: &HashMap<String, String>) -> Vec<Value> {
    let index = &links.implementations;
    let mut traits: Vec<_> = index.implementors.iter().collect();
    traits.sort_stable_by_key(|(t, _)| *t);
    let mut out = Vec::new();
    for ((trait_module, trait_name), entries) in traits {
        let trait_id = links
            .symbol(trait_module, trait_name)
            .unwrap_or_else(|| format!("{trait_module}.{trait_name}"));
        for ((module, ty), h) in entries {
            let head = index.written(h).map_or_else(
                || format!("impl {}{} for {}", h.trait_name, h.args, h.self_ty),
                |w| w.head.text.clone(),
            );
            let mut row = vec![
                json!(trait_id),
                json!(head),
                json!(links.symbol(module, ty)),
            ];
            if h.derived {
                row.push(json!(1));
            }
            if !h.args.is_empty() {
                if !h.derived {
                    row.push(Value::Null);
                }
                let vars: hd_base::HashSet<_> =
                    declared_generics(&head).into_iter().map(|g| g.0).collect();
                row.push(json!(search_type(&h.args, |name| {
                    if vars.contains(name) {
                        None
                    } else {
                        builtins
                            .get(name)
                            .cloned()
                            .or_else(|| links.symbol(&h.module, name))
                    }
                })));
            }
            out.push(Value::Array(row));
        }
    }
    out
}

/// Replace nominal paths in one type with public symbol ids.
/// cost: scan tokens once with one lookup per path, copying untouched syntax (including lifetimes) verbatim.
fn search_type(text: &str, resolve: impl Fn(&str) -> Option<String>) -> String {
    let lexed = hd_syntax::lex(text.as_bytes());
    let toks = &lexed.tokens;
    let mut out = String::new();
    let mut start = 0;
    let mut i = 0;
    while i < toks.kind.len() {
        if matches!(toks.kind[i], TokenKind::Ident | TokenKind::KwSelfType) {
            let lo = toks.start[i] as usize;
            while i + 2 < toks.kind.len()
                && toks.kind[i + 1] == TokenKind::Dot
                && toks.kind[i + 2] == TokenKind::Ident
            {
                i += 2;
            }
            let hi = toks.end[i] as usize;
            let path = &text[lo..hi];
            if let Some(id) = resolve(path) {
                out.push_str(&text[start..lo]);
                out.push_str(&id);
                start = hi;
            }
        }
        i += 1;
    }
    out.push_str(&text[start..]);
    out
}

/// A callable's search facts from its signature's syntax: whether it
/// suspends, by the `!` after its name (`fn sleep!(…)`), its input types,
/// receiver first with `self` typed as `self_ty`, and its result type.
fn callable(signature: &str, self_ty: &str) -> Option<(bool, Vec<String>, String)> {
    let parse = hd_syntax::parse(signature.as_bytes());
    let toks = &parse.tokens;
    let decl = parse
        .tree
        .root()
        .children()
        .find(|n| n.kind() == SyntaxKind::FnDecl)?;
    let suspends = decl
        .direct_tokens()
        .any(|t| toks.kind(t) == TokenKind::Bang);
    let params = decl
        .children()
        .find(|c| c.kind() == SyntaxKind::ParameterList)?;
    let inputs = params
        .children()
        .filter(|c| c.kind() == SyntaxKind::Parameter)
        .map(|p| {
            if let Some(ty) = p.children().find(|c| c.kind().is_type()) {
                node_text(signature, toks, ty).to_owned()
            } else {
                // A receiver: `self`, `&self`, `&'a mut self`.
                let written = node_text(signature, toks, p);
                format!("{}{self_ty}", written.trim_end_matches("self"))
            }
        })
        .collect();
    let result = decl
        .children()
        .filter(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow)
        .last()
        .map_or_else(
            || "void".to_owned(),
            |t| node_text(signature, toks, t).to_owned(),
        );
    Some((suspends, inputs, result))
}

/// A declaration's highlight runs, `[lo, hi, class]` in UTF-16 units, in
/// the pages' `tok` classes: the lexer's classes, each generic and
/// lifetime the block binds, and the `!` of a suspending function.
fn highlight(text: &str, block: &Block) -> Vec<Value> {
    use hd_syntax::highlight::{Class, spans};
    let units = Units::new(text);
    let mut runs = BTreeMap::<u32, (u32, &str)>::new();
    let mut at = 0;
    for line in text.split('\n') {
        for (lo, hi, class) in spans(line) {
            let name = match class {
                Class::Literal if &line[lo..hi] == "self" => "self",
                Class::Keyword | Class::Literal => "kw",
                Class::Type => "ty",
                Class::Function => "call",
                Class::Number => "num",
                Class::Str | Class::Interpolation => "str",
                Class::Comment => "comment",
            };
            runs.insert(units.of(at + lo), (units.of(at + hi), name));
        }
        at += line.len() + 1;
    }
    for (lo, hi, what) in &block.tokens {
        let binding = what
            .as_u64()
            .and_then(|i| block.bindings.get(usize::try_from(i).ok()?));
        if let Some(b) = binding {
            let class = match b.kind {
                Bind::Lifetime => "life",
                Bind::Generic | Bind::Local => "generic",
            };
            runs.insert(*lo, (*hi, class));
        }
    }
    // `fn sleep!(…)`: the marker after the name.
    let lexed = hd_syntax::lex(text.as_bytes());
    let (kind, start) = (&lexed.tokens.kind, &lexed.tokens.start);
    for i in 2..kind.len() {
        if kind[i] == TokenKind::Bang
            && kind[i - 1] == TokenKind::Ident
            && kind[i - 2] == TokenKind::KwFn
        {
            let lo = units.of(start[i] as usize);
            runs.insert(lo, (lo + 1, "async"));
        }
    }
    runs.into_iter()
        .map(|(lo, (hi, c))| json!([lo, hi, c]))
        .collect()
}

/// The data file of each page the renderer recorded.
fn page_files(
    pages: Vec<ShownPage>,
    links: &Links<'_>,
    examples: Option<&Examples>,
) -> Vec<DocFile> {
    pages
        .into_iter()
        .map(|page| {
            let mut code = BTreeMap::new();
            for (text, module, generics) in &page.blocks {
                let key = block_key(text);
                if code.contains_key(&key) {
                    continue;
                }
                let generics = page.outer.get(text).unwrap_or(generics);
                let block = signature_block(text, module, generics, links);
                if !block.tokens.is_empty() {
                    code.insert(key, block.json());
                }
            }
            let mut inputs = Vec::with_capacity(page.examples.len());
            for example in &page.examples {
                let facts = examples.and_then(|e| e.blocks.get(example));
                let (source, block) =
                    example_block(example, facts.map_or(&[], |f| f.tokens.as_slice()), links);
                if !block.tokens.is_empty() {
                    code.entry(block_key(&source))
                        .or_insert_with(|| block.json());
                }
                let mut entry = json!({"source":source});
                if let Some((input, capabilities)) = facts.and_then(|f| f.repl.as_ref()) {
                    let text = input.strip_suffix('\n').unwrap_or(input);
                    entry["repl"] = json!({
                        "capabilities": capabilities,
                        "input": example_input(text, &source),
                    });
                }
                inputs.push(entry);
            }
            let mut o = Map::new();
            o.insert("v".to_owned(), json!(1));
            o.insert("page".to_owned(), json!(page.id));
            if let Some(s) = page.self_ty {
                o.insert("self".to_owned(), json!(s));
            }
            if !page.marks.is_empty() {
                let all: Map<String, Value> = page
                    .marks
                    .iter()
                    .map(|(id, module, m)| (id.clone(), Value::Object(marks(m, module, links))))
                    .collect();
                o.insert("marks".to_owned(), Value::Object(all));
            }
            o.insert("code".to_owned(), Value::Object(code.into_iter().collect()));
            if !inputs.is_empty() {
                o.insert("examples".to_owned(), Value::Array(inputs));
            }
            DocFile {
                path: format!("data/{}.json", page.stem),
                text: Value::Object(o).to_string(),
            }
        })
        .collect()
}

/// An example's REPL input as segments over the lines the page shows,
/// so the page carries its code once: a string is literal lines, and
/// `[from, to, pad]` is shown lines `from..to`, each nonempty one after
/// `pad` spaces. The page joins the segments' lines with newlines
/// (`ui/src/examples.ts`). Every run is checked against the input, so the
/// join gives the input back whatever the doc test moved or wrapped.
/// cost: one pass over the input's lines, plus a scan of the shown lines
/// where a run breaks.
fn example_input(input: &str, source: &str) -> Value {
    let shown: Vec<&str> = source.split('\n').collect();
    // The pad that makes shown line `s` the input line.
    let fits = |line: &str, s: &str| {
        let pad = line.len().checked_sub(s.len())?;
        let padded = line.ends_with(s) && line.bytes().take(pad).all(|b| b == b' ');
        (padded && (pad == 0 || !s.is_empty())).then_some(pad)
    };
    let mut out = Vec::new();
    let mut literal: Vec<&str> = Vec::new();
    let mut run: Option<(usize, usize, usize)> = None;
    let flush = |out: &mut Vec<Value>, literal: &mut Vec<&str>| {
        if !literal.is_empty() {
            out.push(json!(literal.join("\n")));
            literal.clear();
        }
    };
    for line in input.split('\n') {
        if let Some((from, to, pad)) = run {
            let next = shown.get(to).copied();
            if next.is_some_and(|s| {
                if s.is_empty() {
                    line.is_empty()
                } else {
                    fits(line, s) == Some(pad)
                }
            }) {
                run = Some((from, to + 1, pad));
                continue;
            }
            out.push(json!([from, to, pad]));
            run = None;
        }
        let start = (!line.trim().is_empty())
            .then(|| {
                shown
                    .iter()
                    .enumerate()
                    .find_map(|(i, s)| Some((i, fits(line, s)?)))
            })
            .flatten();
        if let Some((i, pad)) = start {
            flush(&mut out, &mut literal);
            run = Some((i, i + 1, pad));
        } else {
            literal.push(line);
        }
    }
    if let Some((from, to, pad)) = run {
        out.push(json!([from, to, pad]));
    }
    flush(&mut out, &mut literal);
    Value::Array(out)
}

/// A line of an example with its index in the example.
fn numbered<'s>((i, l): (usize, &(bool, &'s str))) -> (u32, &'s str) {
    (u32::try_from(i).unwrap_or(0), l.1)
}

/// An example's one block and its facts: its whole code, without the
/// hidden-line markers. The page shows that text in one code block, its
/// hidden lines revealed in place by Show all code (`HD_DOC.md`, owner
/// 2026-12-20), so the key and the offsets hold collapsed and expanded.
fn example_block(code: &str, facts: &[(Spot, Fact)], links: &Links<'_>) -> (String, Block) {
    let raw: Vec<&str> = code.split('\n').collect();
    let parsed = hd_project::example_lines(code);
    // Each line's hidden-line marker, which the shown text drops.
    let marker: Vec<u32> = raw
        .iter()
        .zip(&parsed)
        .map(|(r, l)| u32::try_from(r.len() - l.1.len()).unwrap_or(0))
        .collect();
    let full: Vec<(u32, &str)> = parsed.iter().enumerate().map(numbered).collect();
    view(
        &full,
        |line, col| col.checked_sub(marker[line as usize]),
        facts,
        links,
    )
}

/// One shown text of an example and its facts. `rows` are the shown
/// lines with their example line; `col` moves an example column into a
/// shown line, `None` when it falls outside.
/// cost: one pass over the text and one over the facts.
fn view(
    rows: &[(u32, &str)],
    col: impl Fn(u32, u32) -> Option<u32>,
    facts: &[(Spot, Fact)],
    links: &Links<'_>,
) -> (String, Block) {
    let text = rows.iter().map(|l| l.1).collect::<Vec<_>>().join("\n");
    let units = Units::new(&text);
    let mut starts = HashMap::<u32, (usize, usize)>::default();
    let mut at = 0;
    for (line, l) in rows {
        starts.insert(*line, (at, l.len()));
        at += l.len() + 1;
    }
    // A spot's bytes and UTF-16 span in the shown text: only where the
    // whole spot is shown.
    let place = |s: Spot| -> Option<(usize, usize)> {
        let (start, len) = *starts.get(&s.line)?;
        let lo = col(s.line, s.lo)? as usize;
        let hi = col(s.line, s.hi)? as usize;
        (hi <= len && lo < hi).then_some((start + lo, start + hi))
    };
    let span = |(lo, hi): (usize, usize)| (units.of(lo), units.of(hi));
    let mut block = Block::default();
    let mut locals = BTreeMap::<Spot, usize>::new();
    for (spot, fact) in facts {
        let Some(bytes) = place(*spot) else {
            continue;
        };
        let (lo, hi) = span(bytes);
        match fact {
            Fact::Item { module, path } => {
                if let Some(id) = links.symbol(module, path) {
                    block.tokens.push((lo, hi, json!(id)));
                }
            }
            Fact::Local {
                binding,
                ty,
                borrows,
            } => {
                let index = *locals.entry(*binding).or_insert_with(|| {
                    block.bindings.push(Binding {
                        name: text[bytes.0..bytes.1].to_owned(),
                        kind: Bind::Local,
                        decl: None,
                        bound: None,
                        ty: None,
                        borrows: None,
                    });
                    block.bindings.len() - 1
                });
                let b = &mut block.bindings[index];
                if spot == binding {
                    b.decl = Some((lo, hi));
                    b.borrows = borrows.and_then(place).map(span);
                }
                if b.ty.is_none() {
                    b.ty.clone_from(ty);
                }
                block.tokens.push((lo, hi, json!(index)));
            }
        }
    }
    (text, block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_key_is_fnv_1a_over_utf16_units() {
        // `blockKey("")` and `blockKey("a")` in ui/src/data.ts.
        assert_eq!(block_key(""), "811c9dc5");
        assert_eq!(block_key("a"), "e40c292c");
    }

    /// A REPL input names the shown lines it reuses, padded where the
    /// doc test wraps them; a moved declaration is a run of its own, and
    /// a blank line inside a padded run stays empty.
    #[test]
    fn a_repl_input_reuses_the_shown_lines_it_moves_and_pads() {
        let source = "x := box(0)\n\nread(x)\nfn read(n: *mut i32) -> i32: *n";
        let input = "use std.cmp.min\nfn read(n: *mut i32) -> i32: *n\nfn example!():\n    x := box(0)\n\n    read(x)\nexample!()";
        assert_eq!(
            example_input(input, source),
            json!([
                "use std.cmp.min",
                [3, 4, 0],
                "fn example!():",
                [0, 3, 4],
                "example!()"
            ])
        );
    }

    #[test]
    fn a_callable_reads_its_inputs_and_result_from_its_syntax() {
        let (suspends, inputs, result) =
            callable(include_str!("data_callable.hd").trim_end(), "List[T]").expect("a callable");
        assert!(suspends);
        assert_eq!(inputs, ["&'a List[T]", "i32"]);
        assert_eq!(result, "(&'a T)?");
    }

    #[test]
    fn declared_generics_keep_their_bounds() {
        let gens = declared_generics(include_str!("data_generics.hd"));
        let names: Vec<_> = gens
            .iter()
            .map(|g| (g.0.as_str(), g.1.as_deref()))
            .collect();
        assert_eq!(names, [("T", Some("Ord")), ("'a", None)]);
    }
}
