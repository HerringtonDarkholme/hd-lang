//! The documented items of one module, read from its source: each
//! declaration's documentation through `hd_syntax::doc_text`, and its
//! signature sliced from the source as written (`cli.doc.signature.format`), with
//! no body (`cli.doc.concise`) and the members the items table lists.

use hd_base::{FileId, HashMap, TokenIdx};
use hd_resolve::MarkKind;
use hd_syntax::{Decl, NodeRef, Parse, SyntaxKind, TokenBuf, TokenKind, doc_text};
use std::fmt::Write as _;
use std::ops::Range;

/// One heading of a module page: an item (level 2) or a member (level 3).
#[derive(Clone)]
pub(crate) struct Section {
    /// The anchor, as `cli.test.doc.name` forms `<item>`: `slugify`,
    /// `Slug.new`.
    pub anchor: String,
    pub signature: Signature,
    pub doc: String,
    /// The implementation heads of a type (`cli.doc.impls.blocks`).
    pub impls: Vec<crate::impls::ImplHead>,
    pub method: bool,
    /// For a method, the index of its `impl` block in `Item::blocks`.
    pub block: Option<usize>,
    /// Its `@deprecated` and `@experimental` lines, in source order.
    pub marks: Vec<Lifecycle>,
    /// Its other interface annotations as written, one per line
    /// (`Src::annotations`).
    pub annotations: Vec<Signature>,
    /// A fact type's `@annotate` line, which the page shows as its own
    /// section rather than above the declaration (`cli.doc.annotations.fact`).
    pub fact: Option<Signature>,
}

/// A lifecycle mark as written (`annot.lifecycle.targets`): its kind
/// and its message, if it has one.
#[derive(Clone)]
pub(crate) struct Lifecycle {
    pub kind: MarkKind,
    pub message: Option<String>,
}

impl Lifecycle {
    /// The label a page shows beside the marked name.
    pub(crate) fn label(&self) -> &'static str {
        match self.kind {
            MarkKind::Deprecated => "deprecated",
            MarkKind::Experimental => "experimental",
        }
    }
    /// The word that leads its message.
    pub(crate) fn title(&self) -> &'static str {
        match self.kind {
            MarkKind::Deprecated => "Deprecated",
            MarkKind::Experimental => "Experimental",
        }
    }
}

/// The lifecycle lines among a node's decorators: an item's or a
/// member's, or for the root, the module's (`annot.lifecycle.module`).
/// Lowering reads the same lines through the same reader.
pub(crate) fn lifecycle_marks(text: &str, parse: &Parse, node: NodeRef<'_>) -> Vec<Lifecycle> {
    let src = hd_resolve::Src {
        parse,
        text,
        file: FileId::from_raw(0),
    };
    node.children()
        .filter(|c| c.kind() == SyntaxKind::Decorator)
        .filter_map(|d| hd_resolve::facts::lifecycle_line(&src, d))
        .map(|(kind, message)| Lifecycle { kind, message })
        .collect()
}

/// Decorators a page leaves out of the annotation lines (owner,
/// 2026-12-21). Build directives change no caller's code. A derive shows as
/// its implementations, each marked derived, and the lifecycle marks as
/// labels and notices. A fact type's `@annotate` line has a section of its
/// own (`Section::fact`). Every other line is part of the interface and
/// shows as written: an attached fact that `facts_of` reads, linked to its
/// declaration, and `@error`, `@from`, `@must_use`, `@host`.
const OMITTED: &[&str] = &[
    "derive",
    "inline",
    "cold",
    "intrinsic",
    "track_caller",
    "cfg",
    "deprecated",
    "experimental",
];

/// An item with its member sections.
#[derive(Clone)]
pub(crate) struct Item {
    pub section: Section,
    /// The type name inherent `impl` blocks attach methods to.
    pub type_name: Option<String>,
    pub members: Vec<Section>,
    /// The heads of the type's inherent `impl` blocks, in source order:
    /// `impl List[T]`, `impl[T < Ord] List[T]`.
    pub blocks: Vec<Signature>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TraitMember {
    Type,
    Required,
    Provided,
}

#[derive(Clone, Default)]
pub(crate) struct Signature {
    pub text: String,
    pub doc: String,
    /// Direct AST delimiters and separators. Nested calls and tuples do not split.
    pub lists: Vec<(bool, Vec<usize>)>,
    pub generic_names: Vec<String>,
    pub provided: bool,
    /// Fields, variants and associated types with no separate row. Keep
    /// their targets on the declaration without repeating their signatures.
    pub inline: Vec<(Range<usize>, String)>,

    /// Named types in the displayed text, excluding locally bound parameters.
    pub types: Vec<Range<usize>>,
    /// Start of each trait member, before its leading newline.
    pub members: Vec<(usize, TraitMember)>,
}

impl Signature {
    fn member(&mut self, member: &Self) {
        let mut types = member.types.iter().peekable();
        let mut start = 0;
        for line in member.text.split('\n') {
            self.text.push('\n');
            if !line.is_empty() {
                self.text.push_str("    ");
            }
            let shift = self.text.len() - start;
            start += line.len() + 1;
            while let Some(range) = types.next_if(|r| r.start < start) {
                self.types.push(range.start + shift..range.end + shift);
            }
            self.text.push_str(line);
        }
    }
}

/// Index paths on the original tree, before removing bodies and private
/// fields. Cost: one preorder walk, then one binary search per source
/// slice and one visit per displayed name. In preorder each binder expires at the end of its declaration.
fn type_ranges(text: &str, parse: &Parse) -> Vec<Range<usize>> {
    let toks = &parse.tokens;
    let mut ranges = Vec::new();
    let mut bound = HashMap::<&str, usize>::default();
    let mut scope = Vec::<(usize, &str)>::new();
    for node in parse.tree.root().descendants() {
        let first = node.first_token();
        while let Some((_, name)) = scope.pop_if(|(end, _)| *end < first.idx()) {
            if let Some(n) = bound.get_mut(name) {
                *n -= 1;
            }
        }
        for list in node
            .children()
            .filter(|c| c.kind() == SyntaxKind::GenericParameterList)
        {
            for t in list.children().filter_map(|param| param.name(toks)) {
                let name = toks.text(t, text);
                *bound.entry(name).or_default() += 1;
                scope.push((node.last_token().idx(), name));
            }
        }
        if node.kind() == SyntaxKind::NamedType
            && bound.get(toks.text(first, text)).copied().unwrap_or(0) == 0
        {
            let path = node.direct_tokens().take_while(|&t| {
                matches!(
                    toks.kind(t),
                    TokenKind::Ident | TokenKind::RawIdent | TokenKind::Dot
                )
            });
            if let Some(last) = path.last() {
                ranges.push(toks.start[first.idx()] as usize..toks.end[last.idx()] as usize);
            }
        }
    }
    ranges
}

struct Src<'a> {
    text: &'a str,
    parse: &'a Parse,
    toks: &'a TokenBuf,
    types: Vec<Range<usize>>,
}

impl Src<'_> {
    fn marks(&self, node: NodeRef<'_>) -> Vec<Lifecycle> {
        lifecycle_marks(self.text, self.parse, node)
    }
    /// The node's decorators, each with the last segment of its path, as
    /// `@std.meta.inline` is `inline`.
    fn decorators<'n>(
        &'n self,
        node: NodeRef<'n>,
    ) -> impl Iterator<Item = (Option<&'n str>, NodeRef<'n>)> + 'n {
        let src = hd_resolve::Src {
            parse: self.parse,
            text: self.text,
            file: FileId::from_raw(0),
        };
        node.children()
            .filter(|d| d.kind() == SyntaxKind::Decorator)
            .map(move |d| {
                let name = hd_resolve::facts::callee_of(d.children().next().unwrap_or(d))
                    .map(|c| hd_resolve::facts::name_path(&src, c))
                    .and_then(|path| path.last().copied());
                (name, d)
            })
    }
    /// The node's decorator lines that a reader relies on, as written,
    /// each with its named types.
    fn annotations(&self, node: NodeRef<'_>) -> Vec<Signature> {
        self.decorators(node)
            .filter(|(name, _)| !name.is_some_and(|n| OMITTED.contains(&n) || n == "annotate"))
            .map(|(_, d)| self.decorator_line(d))
            .collect()
    }
    /// A fact type's `@annotate` line.
    fn fact(&self, node: NodeRef<'_>) -> Option<Signature> {
        self.decorators(node)
            .find(|(name, _)| *name == Some("annotate"))
            .map(|(_, d)| self.decorator_line(d))
    }
    fn decorator_line(&self, d: NodeRef<'_>) -> Signature {
        let lo = self.start(d.first_token());
        let mut line = self.slice(lo, self.end(d.last_token()));
        // The fact's own name links to its declaration, as a type
        // in a signature does; a compiler-known name has no page.
        let callee = d.children().next().and_then(hd_resolve::facts::callee_of);
        if let Some(c) = callee
            && !line.text.contains('\n')
        {
            let name = self.start(c.first_token()) - lo..self.end(c.last_token()) - lo;
            if line.types.first().is_none_or(|t| t.start >= name.end) {
                line.types.insert(0, name);
            }
        }
        line
    }
    fn start(&self, t: TokenIdx) -> usize {
        self.toks.start[t.idx()] as usize
    }
    fn end(&self, t: TokenIdx) -> usize {
        self.toks.end[t.idx()] as usize
    }
    fn token(&self, t: TokenIdx) -> &str {
        self.toks.text(t, self.text)
    }
    /// The node's own first token, past its decorators: `pub` or the
    /// declaration keyword.
    fn head(node: NodeRef<'_>) -> TokenIdx {
        node.direct_tokens().next().unwrap_or(node.first_token())
    }
    /// The source from the head to the `:` that opens the body, or to the
    /// node's end when it has none, as written.
    fn signature(&self, node: NodeRef<'_>, with_colon: bool) -> Signature {
        let head = Self::head(node);
        let end = match node.direct_token(self.toks, TokenKind::Colon) {
            Some(colon) if with_colon => self.end(colon),
            Some(colon) => self.start(colon),
            None => self.end(node.last_token()),
        };
        let lo = self.start(head);
        let mut sig = self.slice(lo, end);
        sig.provided = node.kind() == SyntaxKind::FnDecl
            && node.direct_token(self.toks, TokenKind::Colon).is_some();
        for list in node.children().filter(|c| {
            matches!(
                c.kind(),
                SyntaxKind::ParameterList | SyntaxKind::GenericParameterList
            )
        }) {
            let generic = list.kind() == SyntaxKind::GenericParameterList;
            if generic {
                sig.generic_names
                    .extend(list.children().filter_map(|c| self.name(c)));
            }
            if sig.text.contains('\n') {
                continue;
            }
            let offsets: Vec<_> = list.direct_tokens().map(|t| self.start(t) - lo).collect();
            if offsets.len() >= 2 && offsets.last().is_some_and(|i| *i < sig.text.len()) {
                sig.lists.push((generic, offsets));
            }
        }
        sig
    }
    fn whole(&self, node: NodeRef<'_>) -> Signature {
        self.slice(self.start(Self::head(node)), self.end(node.last_token()))
    }
    /// A slice whose later lines lose the indentation of its first line.
    fn slice(&self, lo: usize, hi: usize) -> Signature {
        let line_start = self.text[..lo].rfind('\n').map_or(0, |i| i + 1);
        let indent = lo - line_start;
        let mut out = Signature::default();
        let mut start = lo;
        let mut types = self.types[self.types.partition_point(|r| r.start < lo)..]
            .iter()
            .peekable();
        for line in self.text[lo..hi.max(lo)].trim_end().split('\n') {
            let end = start + line.len();
            if start != lo {
                out.text.push('\n');
                start += indent.min(line.len() - line.trim_start_matches(' ').len());
            }
            let shift = start - out.text.len();
            while let Some(range) = types.next_if(|r| r.start < end) {
                out.types.push(range.start - shift..range.end - shift);
            }
            out.text.push_str(&self.text[start..end]);
            start = end + 1;
        }
        out
    }
    /// The documentation above the node, and above its head when
    /// decorators stand between (`lex.doc.attach`).
    fn doc(&self, node: NodeRef<'_>) -> String {
        let first = node.first_token();
        let head = Self::head(node);
        let mut parts = vec![doc_text(self.text, self.toks, first)];
        if head != first {
            parts.push(doc_text(self.text, self.toks, head));
        }
        parts.retain(|p| !p.is_empty());
        parts.join("\n")
    }
    fn name(&self, node: NodeRef<'_>) -> Option<String> {
        node.name(self.toks).map(|t| self.token(t).to_owned())
    }
    /// The name of a top-level item: a declaration, or a `pub let`
    /// binding, whose one-name pattern holds its name
    /// (`module.vis.pub.binding.one-name`). `None` for anything else.
    fn item_name(&self, node: NodeRef<'_>) -> Option<String> {
        if Decl::cast(node).is_some() {
            return self.name(node);
        }
        if node.kind() != SyntaxKind::LetStmt || !self.is_pub(node) {
            return None;
        }
        self.name(node.undecorated().next()?)
    }
    fn is_pub(&self, node: NodeRef<'_>) -> bool {
        node.direct_token(self.toks, TokenKind::KwPub).is_some()
    }
}

fn members(node: NodeRef<'_>) -> Vec<NodeRef<'_>> {
    Decl::cast(node)
        .and_then(Decl::body)
        .map_or_default(|b| b.children().collect())
}

/// The items of a module source, in source order, with the members of
/// each and the methods of its inherent `impl` blocks. Private items and
/// members are kept only when `private` (`cli.doc.public-modules`,
/// `cli.doc.private-modules`). With `foreign`, the methods of an inherent `impl` on
/// a type the module does not declare, as `impl string:` in std has for a
/// built-in type, get a section for that type to stand under.
pub(crate) fn items(text: &str, parse: &Parse, private: bool, foreign: bool) -> Vec<Item> {
    collect(text, parse, private, foreign, Vec::new())
}

/// Only a renderer with resolution scopes needs the signature type spans.
/// Indexing summaries and anchors skips the generic binding walk.
pub(crate) fn linked_items(text: &str, parse: &Parse, private: bool, foreign: bool) -> Vec<Item> {
    collect(text, parse, private, foreign, type_ranges(text, parse))
}

fn collect(
    text: &str,
    parse: &Parse,
    private: bool,
    foreign: bool,
    types: Vec<Range<usize>>,
) -> Vec<Item> {
    let s = Src {
        text,
        parse,
        toks: &parse.tokens,
        types,
    };
    let mut out: Vec<Item> = Vec::new();
    // Each inherent `impl` block with methods: its type, head, doc and
    // methods.
    let mut blocks: Vec<(String, Signature, String, Vec<Section>)> = Vec::new();
    for node in parse.tree.root().children() {
        if node.kind() == SyntaxKind::ImplDecl {
            if let Some((owner, found)) = inherent_methods(&s, node, private) {
                blocks.push((owner, s.signature(node, false), s.doc(node), found));
            }
            continue;
        }
        if !(private || s.is_pub(node)) {
            continue;
        }
        let Some(name) = s.item_name(node) else {
            continue;
        };
        out.push(item(&s, node, name, private));
    }
    // Join each block to its owner once, including synthetic builtin pages.
    let mut owners = HashMap::default();
    for (i, item) in out.iter().enumerate() {
        if let Some(name) = &item.type_name {
            owners.entry(name.clone()).or_insert(i);
        }
    }
    if foreign {
        for (owner, signature, doc, _) in &blocks {
            if !owners.contains_key(owner) {
                owners.insert(owner.clone(), out.len());
                let (owner, signature, doc) = (owner.clone(), signature.clone(), doc.clone());
                out.push(Item {
                    section: Section {
                        anchor: owner.clone(),
                        signature,
                        doc,
                        impls: Vec::new(),
                        block: None,
                        method: false,
                        marks: Vec::new(),
                        annotations: Vec::new(),
                        fact: None,
                    },
                    type_name: Some(owner),
                    members: Vec::new(),
                    blocks: Vec::new(),
                });
            }
        }
    }
    for (owner, mut head, doc, methods) in blocks {
        head.doc = doc;
        if let Some(&index) = owners.get(&owner) {
            let it = &mut out[index];
            let block = it.blocks.len();
            it.blocks.push(head);
            it.members.extend(methods.into_iter().map(|m| Section {
                block: Some(block),
                ..m
            }));
        }
    }
    for item in &mut out {
        // Only inline anchors can collide here. A type with no inline
        // fields needs no set of its methods, however many it has.
        if item.section.signature.inline.is_empty() {
            continue;
        }
        let methods: hd_base::HashSet<_> = item
            .members
            .iter()
            .filter_map(|s| s.anchor.split_once('.').map(|(_, n)| n))
            .collect();
        for (_, name) in &mut item.section.signature.inline {
            if methods.contains(name.as_str()) {
                name.insert_str(0, "field-");
            }
        }
    }
    out
}

fn item(s: &Src<'_>, node: NodeRef<'_>, name: String, private: bool) -> Item {
    let mut member_sections = Vec::new();
    let mut header = None;
    let mut omitted = false;
    for m in members(node) {
        let shown = match m.kind() {
            SyntaxKind::DataField => private || s.is_pub(m),
            SyntaxKind::EmbeddedField | SyntaxKind::EnumVariant => true,
            SyntaxKind::FnDecl => node.kind() == SyntaxKind::TraitDecl,
            SyntaxKind::AssociatedTypeDecl => node.kind() == SyntaxKind::TraitDecl,
            _ => false,
        };
        if !shown {
            omitted |= m.kind() == SyntaxKind::DataField;
            continue;
        }
        let text = if m.kind() == SyntaxKind::FnDecl {
            s.signature(m, false)
        } else {
            s.whole(m)
        };
        let sig = header.get_or_insert_with(|| s.signature(node, true));
        if node.kind() == SyntaxKind::TraitDecl {
            let kind = if m.kind() == SyntaxKind::AssociatedTypeDecl {
                TraitMember::Type
            } else if m.direct_token(s.toks, TokenKind::Colon).is_some() {
                TraitMember::Provided
            } else {
                TraitMember::Required
            };
            sig.members.push((sig.text.len(), kind));
        }
        let annotations = s.annotations(m);
        for note in &annotations {
            sig.member(note);
        }
        let start = sig.text.len();
        sig.member(&text);
        let doc = s.doc(m);
        let marks = s.marks(m);
        // A trait lists every member, documented or not: each one is
        // required or provided, and its implementations show them all.
        // A marked member has a row for its mark.
        let listed = !doc.is_empty() || !marks.is_empty() || node.kind() == SyntaxKind::TraitDecl;
        let Some(member) = s.name(m) else { continue };
        if listed {
            member_sections.push(Section {
                anchor: format!("{name}.{member}"),
                signature: text,
                doc,
                impls: Vec::new(),
                block: None,
                method: m.kind() == SyntaxKind::FnDecl,
                marks,
                annotations,
                fact: None,
            });
        } else {
            sig.inline.push((start..sig.text.len(), member));
        }
    }
    if omitted {
        header
            .get_or_insert_with(|| s.signature(node, true))
            .text
            .push_str("\n    # private fields omitted");
    }
    let kind = node.kind();
    let signature = match kind {
        SyntaxKind::FnDecl => s.signature(node, false),
        // A binding through its type, as a function without its body.
        SyntaxKind::LetStmt => node.direct_token(s.toks, TokenKind::Eq).map_or_else(
            || s.whole(node),
            |eq| s.slice(s.start(Src::head(node)), s.start(eq)),
        ),
        SyntaxKind::TypeDecl => s.whole(node),
        _ => header.unwrap_or_else(|| s.signature(node, false)),
    };
    let is_type = matches!(
        kind,
        SyntaxKind::StructDecl | SyntaxKind::EnumDecl | SyntaxKind::TypeDecl
    );
    Item {
        section: Section {
            anchor: name.clone(),
            signature,
            doc: s.doc(node),
            impls: Vec::new(),
            block: None,
            method: false,
            marks: s.marks(node),
            annotations: s.annotations(node),
            fact: s.fact(node),
        },
        type_name: is_type.then_some(name),
        members: member_sections,
        blocks: Vec::new(),
    }
}

/// The type of an inherent `impl T:` block and its shown methods, each as
/// `T.method`; `None` for a trait implementation or a block with none.
fn inherent_methods(
    s: &Src<'_>,
    node: NodeRef<'_>,
    private: bool,
) -> Option<(String, Vec<Section>)> {
    let Some((None, Some(target))) =
        hd_syntax::ImplDecl::cast(node).map(hd_syntax::ImplDecl::header_types)
    else {
        return None;
    };
    let owner = s.name(target)?;
    let found: Vec<Section> = members(node)
        .into_iter()
        .filter(|m| m.kind() == SyntaxKind::FnDecl && (private || s.is_pub(*m)))
        .filter_map(|m| {
            let name = s.name(m)?;
            Some(Section {
                anchor: format!("{owner}.{name}"),
                signature: s.signature(m, false),
                doc: s.doc(m),
                impls: Vec::new(),
                method: true,
                block: None,
                marks: s.marks(m),
                annotations: s.annotations(m),
                fact: None,
            })
        })
        .collect();
    (!found.is_empty()).then_some((owner, found))
}

/// A declaration of a module as the link check sees it: whether it is
/// `pub`, and its members by name with whether each is shown without
/// `--private`.
pub(crate) struct Declared {
    pub name: String,
    pub public: bool,
    pub members: Vec<(String, bool)>,
}

/// Every top-level declaration of a module source, private ones included,
/// with the members a link may name: fields, variants, trait methods and
/// the methods of inherent `impl` blocks.
/// The signature and doc of the declaration at byte `offset`: the member
/// whose source holds it, else the top-level item, which shows as its
/// page does, members included. Private declarations count. Cost: a walk
/// of the top level and of one item's members, and for a top-level item
/// [`items`] once.
pub(crate) fn declared_at(
    text: &str,
    parse: &Parse,
    offset: usize,
) -> Option<(String, String, Vec<Lifecycle>)> {
    let s = Src {
        text,
        parse,
        toks: &parse.tokens,
        types: Vec::new(),
    };
    // A completion anchor can start at the declaration's first decorator.
    let holds =
        |n: NodeRef<'_>| s.start(n.first_token()) <= offset && offset < s.end(n.last_token());
    let node = parse.tree.root().children().find(|&n| holds(n))?;
    if let Some(m) = members(node).into_iter().find(|&m| holds(m)) {
        let signature = if m.kind() == SyntaxKind::FnDecl {
            s.signature(m, false)
        } else {
            s.whole(m)
        };
        return Some((signature.text, s.doc(m), s.marks(m)));
    }
    let shown = s.item_name(node).and_then(|name| {
        items(text, parse, true, false)
            .into_iter()
            .find(|it| it.section.anchor == name)
    });
    Some(match shown {
        Some(it) => (it.section.signature.text, it.section.doc, it.section.marks),
        None => (s.signature(node, false).text, s.doc(node), s.marks(node)),
    })
}

pub(crate) fn declared(text: &str, parse: &Parse) -> Vec<Declared> {
    let s = Src {
        text,
        parse,
        toks: &parse.tokens,
        types: Vec::new(),
    };
    let mut out: Vec<Declared> = Vec::new();
    let mut methods: Vec<(String, String, bool)> = Vec::new();
    for node in parse.tree.root().children() {
        if node.kind() == SyntaxKind::ImplDecl {
            let Some((None, Some(target))) =
                hd_syntax::ImplDecl::cast(node).map(hd_syntax::ImplDecl::header_types)
            else {
                continue;
            };
            let Some(owner) = s.name(target) else {
                continue;
            };
            for m in members(node) {
                if m.kind() == SyntaxKind::FnDecl
                    && let Some(name) = s.name(m)
                {
                    methods.push((owner.clone(), name, s.is_pub(m)));
                }
            }
            continue;
        }
        let Some(name) = s.item_name(node) else {
            continue;
        };
        let mut shown = Vec::new();
        for m in members(node) {
            if let Some(member) = s.name(m) {
                let public = match m.kind() {
                    SyntaxKind::DataField => s.is_pub(m),
                    _ => true,
                };
                shown.push((member, public));
            }
        }
        out.push(Declared {
            name,
            public: s.is_pub(node),
            members: shown,
        });
    }
    for (owner, name, public) in methods {
        if let Some(d) = out.iter_mut().find(|d| d.name == owner) {
            d.members.push((name, public));
        }
    }
    out
}

/// Written facts the semantic interface deliberately omits.
pub(super) struct Written {
    pub module: String,
    pub head: Signature,
    pub methods: hd_base::HashSet<String>,
    pub bindings: Vec<Signature>,
}

/// cost: inspect top-level declarations once. Collect type ranges once
/// per module with an implementation and visit each written member once.
pub(super) fn written(text: &str, parse: &Parse, module: &str) -> Vec<(String, String, Written)> {
    let mut result = Vec::new();
    let mut src = None;
    for node in parse.tree.root().children() {
        let Some((Some(tr), Some(ty))) =
            hd_syntax::ImplDecl::cast(node).map(hd_syntax::ImplDecl::header_types)
        else {
            continue;
        };
        let s = src.get_or_insert_with(|| Src {
            text,
            parse,
            toks: &parse.tokens,
            types: type_ranges(text, parse),
        });
        let mut head = s.signature(node, false);
        head.doc = s.doc(node);
        let mut methods = hd_base::HashSet::default();
        let mut bindings = Vec::new();
        for m in members(node) {
            if m.kind() == SyntaxKind::FnDecl {
                if let Some(name) = s.name(m) {
                    methods.insert(name);
                }
            } else if matches!(
                m.kind(),
                SyntaxKind::AssociatedTypeDecl | SyntaxKind::TypeDecl | SyntaxKind::LetStmt
            ) {
                bindings.push(s.whole(m));
            }
        }
        result.push((
            s.whole(tr).text,
            s.whole(ty).text,
            Written {
                module: module.to_owned(),
                head,
                methods,
                bindings,
            },
        ));
    }
    result
}

/// What a fact type's `@annotate` line says, as Markdown: the kinds of
/// target its values attach to (`annot.target.limit`), and how a target's
/// type is checked: an inferred parameter (`annot.typed-fact.pattern.trivial`),
/// a pattern (`annot.typed-fact.pattern`), a concrete type
/// (`annot.typed-fact.pattern.concrete`), or not at all
/// (`annot.typed-fact.untyped.reference-values`). `decl` is the fact type's
/// declaration, for its type parameters.
pub(crate) fn fact_note(fact: &Signature, decl: &Signature) -> String {
    let text = fact.text.trim();
    let rest = text.split_once("annotate").map_or("", |(_, r)| r);
    let (pattern, rest) = match rest.strip_prefix("::[") {
        Some(inner) => {
            let close = closing(inner);
            (Some(inner[..close].trim()), &inner[close + 1..])
        }
        None => (None, rest),
    };
    let kinds: Vec<&str> = rest
        .trim()
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or("")
        .split(',')
        .map(|k| k.trim().trim_start_matches('.'))
        .filter(|k| !k.is_empty())
        .map(|k| match k {
            "Fn" => "functions",
            "Data" => "structs",
            "Enum" => "enums",
            "Newtype" => "newtypes",
            "Field" => "fields",
            "Variant" => "variants",
            "Param" => "parameters",
            "Trait" => "traits",
            "Impl" => "`impl` blocks",
            "Method" => "methods",
            other => other,
        })
        .collect();
    let targets = match kinds.as_slice() {
        [] => "any target".to_owned(),
        [one] => (*one).to_owned(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    let mut out = format!(
        "A value of this type is a fact: it annotates {targets}, written as a decorator on the target."
    );
    let params = type_params(&decl.text);
    match pattern {
        None | Some("*dyn Any" | "&dyn Any") => {
            out.push_str(" Its values are not checked against the target's type.");
        }
        Some(p) if params.contains(&p) => {
            let _ = write!(out, " `{p}` is inferred as the target's type.");
        }
        Some(p) if params.iter().any(|q| mentions(p, q)) => {
            let _ = write!(
                out,
                " A target's type must match `{p}`, which infers the parameters it names."
            );
        }
        Some(p) => {
            let _ = write!(out, " A target's type must be `{p}`.");
        }
    }
    out
}

/// The index of the `]` that closes a `[` just before `text`.
fn closing(text: &str) -> usize {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' if depth == 0 => return i,
            ']' | ')' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

/// The type parameter names of a declaration's first bracket list, as `F`
/// in `pub struct NumSuffix[F]` or `T` in `struct Box[T < Hash]`.
fn type_params(decl: &str) -> Vec<&str> {
    let Some(open) = decl.lines().next().and_then(|l| l.find('[')) else {
        return Vec::new();
    };
    let inner = &decl[open + 1..];
    let inner = &inner[..closing(inner)];
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0);
    for (i, c) in inner.char_indices().chain([(inner.len(), ',')]) {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let part = inner[start..i].trim().trim_start_matches('$').trim();
                let name = part
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or("");
                if !name.is_empty() {
                    out.push(name);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    out
}

/// Whether `pattern` names the identifier `name`.
fn mentions(pattern: &str, name: &str) -> bool {
    pattern
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| word == name)
}
