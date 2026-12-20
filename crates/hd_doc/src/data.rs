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
//! A block is keyed by its text as the page shows it: FNV-1a over its
//! UTF-16 units, the `textContent` the page script reads.

use std::collections::BTreeMap;

use hd_base::{HashMap, SliceSort as _};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use serde_json::{Map, Value, json};

use crate::DocFile;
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
}

struct ShownPage {
    /// The page's path without `.html`.
    stem: String,
    id: String,
    /// The type `self` stands for on the page.
    self_ty: Option<String>,
    /// Each block's text, its module and the generics in scope.
    blocks: Vec<(String, String, Vec<String>)>,
}

impl Shown {
    /// Starts the record of the page at `stem`, whose symbol is `id`.
    pub(crate) fn page(&mut self, stem: &str, id: &str, self_ty: Option<String>) {
        self.pages.push(ShownPage {
            stem: stem.to_owned(),
            id: id.to_owned(),
            self_ty,
            blocks: Vec::new(),
        });
    }

    /// A block shown on the page last started.
    pub(crate) fn block(&mut self, text: &str, module: &str, generics: &[String]) {
        if let Some(page) = self.pages.last_mut() {
            page.blocks
                .push((text.to_owned(), module.to_owned(), generics.to_vec()));
        }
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

/// One binding of a block: a generic or a lifetime.
struct Binding {
    name: String,
    lifetime: bool,
    /// The declaring token, when the block declares it.
    decl: Option<(u32, u32)>,
    /// Its bound as written: `Ord` in `T < Ord`.
    bound: Option<String>,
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
                    let kind = if b.lifetime { "lifetime" } else { "generic" };
                    o.insert("k".to_owned(), json!(kind));
                    if let Some((lo, hi)) = b.decl {
                        o.insert("d".to_owned(), json!([lo, hi]));
                    }
                    if let Some(w) = b.bound {
                        o.insert("w".to_owned(), json!(w));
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
            lifetime: name.starts_with('\''),
            name,
            decl: Some((units.of(lo), units.of(hi))),
            bound,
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
                        lifetime: word.starts_with('\''),
                        decl: None,
                        bound: None,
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

/// The data file of each page the renderer recorded: `data/<page>.json`.
pub(crate) fn files(shown: Shown, links: &Links<'_>) -> Vec<DocFile> {
    shown
        .pages
        .into_iter()
        .map(|page| {
            let mut code = BTreeMap::new();
            for (text, module, generics) in &page.blocks {
                let key = block_key(text);
                if code.contains_key(&key) {
                    continue;
                }
                let block = signature_block(text, module, generics, links);
                if !block.tokens.is_empty() {
                    code.insert(key, block.json());
                }
            }
            let mut o = Map::new();
            o.insert("v".to_owned(), json!(1));
            o.insert("page".to_owned(), json!(page.id));
            if let Some(s) = page.self_ty {
                o.insert("self".to_owned(), json!(s));
            }
            o.insert("code".to_owned(), Value::Object(code.into_iter().collect()));
            DocFile {
                path: format!("data/{}.json", page.stem),
                text: Value::Object(o).to_string(),
            }
        })
        .collect()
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
