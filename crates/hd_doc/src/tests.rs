use std::sync::Arc;

use hd_cache::MemoryStore;
use hd_driver::{Goal, Packages, build_packages};
use hd_project::{MemorySources, SourceSet};

use super::{Bar, DocFile, Module, Named, Package, lookup, page_stem, render, summary};

const LIB: &str = "\
## Tools for the shop.

pub use pkg.{text}

## A cart's line.
@derive(Eq)
pub struct Line:
    ## The product.
    pub name: string
    price: i32

## Shows a line.
pub trait Show:
    ## The text.
    fn show(self) -> string

impl Show for Line:
    fn show(self) -> string:
        self.name

impl Line:
    ## Makes a line.
    ##
    ## ```hd
    ## use pkg.{Line}
    ##
    ## l := Line.new(\"tea\")
    ## ```
    pub fn new(name: string) -> Line:
        Line { name: name, price: 0 }

    fn secret(self) -> i32: self.price

## Adds the prices
## of a cart. Then rounds.
##
## ```hd
## use pkg.{total}
##
## x := total(1)  # error: type-mismatch
## ```
pub fn total(
    prices: List[i32],
) -> i32:
    let sum = +0
    for price in prices:
        sum = sum + price
    sum

pub type Price = i32

fn helper() -> i32: 1
";

const TEXT: &str = "\
## Text helpers.

## Turns a title into a slug.
pub fn slugify(title: string) -> string:
    title
";

type Ifaces = Vec<(String, Arc<[u8]>)>;
type Scopes = Vec<(String, Vec<(String, Named)>)>;

/// The interfaces and module scopes of a package named `shop`.
fn built(sources: &[(&str, &str)]) -> (Ifaces, Scopes, Vec<String>) {
    let mut src = MemorySources::default();
    for (path, text) in sources {
        src.insert(path, text);
    }
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&src, &store);
    let packages = Packages {
        doc_scopes: true,
        ..Packages::default()
    };
    let out = build_packages(&host, "shop", &packages, &Goal::Analyze);
    assert!(!out.diags.has_errors(), "{}", out.render());
    (out.ifaces, out.scopes, out.doc_pages)
}

/// The distributed standard library, read as the compiler reads it.
fn std_modules() -> Vec<(String, Arc<str>)> {
    let sources = hd_testkit::std_library();
    sources
        .list()
        .into_iter()
        .filter_map(|entry| {
            if entry.path == hd_driver::ENTRY_PATH {
                return None;
            }
            // As `hd doc` reads it: `collections/mod.hd` is `collections`.
            let path = entry.path.strip_suffix(".hd")?;
            let path = path.strip_suffix("/mod").unwrap_or(path);
            Some((path.replace('/', "."), sources.text(&entry.path)?))
        })
        .collect()
}

/// Compare the actual HTML file set with an independent checker run.
/// Each import has a unique alias so repeated child names cannot collide.
#[test]
fn std_pages_match_external_imports() {
    use std::fmt::Write;
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(hd_testkit::std_library(), &store);
    let out = build_packages(
        &host,
        "std",
        &Packages {
            doc_scopes: true,
            ..Packages::default()
        },
        &Goal::Analyze,
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    let names = std_modules();
    let mut modules = std_of(&names);
    let mut imports = String::new();
    let mut ends = Vec::new();
    for m in &mut modules {
        if m.path == "mod" {
            m.path = "";
            continue;
        }
        writeln!(imports, "use std.{} as module{}", m.path, ends.len()).unwrap();
        ends.push((imports.len(), m.path));
    }
    let docs = render(
        &Package {
            name: "std",
            root: "std",
            modules: &modules,
            doc_pages: &out.doc_pages,
            ifaces: &out.ifaces,
            private: false,
            scopes: &out.scopes,
            deps: &[],
            std: &[],
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        &Bar::default(),
    );
    assert!(docs.export_errors.is_empty(), "{:?}", docs.export_errors);
    let mut src = MemorySources::default();
    src.insert("src/lib.hd", &imports);
    let host = hd_testkit::serial_host(&src, &store);
    let checked = build_packages(&host, "consumer", &Packages::default(), &Goal::Analyze);
    let mut hidden = hd_base::HashSet::default();
    for (code, span) in checked.diags.code.iter().zip(&checked.diags.primary) {
        // Runtime modules report std-only-use before the visibility check.
        assert!(
            matches!(code.as_str(), "private-module" | "std-only-use"),
            "{}",
            checked.render()
        );
        let i = ends.partition_point(|&(end, _)| end <= span.lo as usize);
        hidden.insert(ends[i].1);
    }
    assert!(!hidden.is_empty());
    let pages: hd_base::HashSet<_> = docs
        .files
        .iter()
        .filter_map(|f| f.path.strip_suffix(".html"))
        .collect();
    for (_, path) in ends {
        assert_eq!(
            pages.contains(page_stem(path).as_str()),
            !hidden.contains(path),
            "std.{path}"
        );
    }
}

fn std_of(names: &[(String, Arc<str>)]) -> Vec<Module<'_>> {
    names
        .iter()
        .map(|(path, text)| Module { path, text })
        .collect()
}

fn file<'a>(files: &'a [DocFile], path: &str) -> &'a str {
    &files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("no {path}"))
        .text
}

fn site(private: bool) -> Vec<DocFile> {
    site_with(private, &Bar::default())
}

fn site_with(private: bool, bar: &Bar<'_>) -> Vec<DocFile> {
    let (ifaces, scopes, pages) = built(&[("src/lib.hd", LIB), ("src/text.hd", TEXT)]);
    let modules = [
        Module {
            path: "text",
            text: TEXT,
        },
        Module {
            path: "",
            text: LIB,
        },
    ];
    let std = std_modules();
    let std = std_of(&std);
    render(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &std,
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        bar,
    )
    .files
}

fn page<'a>(files: &'a [DocFile], path: &str) -> &'a str {
    &files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("no {path}"))
        .text
}

/// `cli.doc.top-bar`: the bar names the package and links its own pages,
/// version, repository and configured links, and nothing of hd-lang's.
#[test]
fn the_top_bar_shows_the_package_and_its_configured_links() {
    let files = site(false);
    let plain = page(&files, "pkg.html");
    assert!(plain.contains("<span>shop</span>"), "{plain}");
    assert!(plain.contains(">API reference</a></nav>"), "{plain}");
    assert!(!plain.contains("hd-lang"), "{plain}");
    assert!(!plain.contains("class=\"version\""), "{plain}");
    assert!(!plain.contains("aria-label=\"GitHub\""), "{plain}");

    let links = [(
        "Guide".to_owned(),
        "https://shop.example/guide?a=1&b=2".to_owned(),
    )];
    let files = site_with(
        false,
        &Bar {
            site_nav: None,
            version: Some("1.4.0"),
            repository: Some("https://github.com/acme/shop"),
            links: &links,
        },
    );
    for path in ["pkg.html", "shop/text/index.html"] {
        let Some(html) = files.iter().find(|f| f.path == path).map(|f| &f.text) else {
            continue;
        };
        assert!(
            html.contains(">API reference</a><a href=\"https://shop.example/guide?a=1&amp;b=2\">Guide</a></nav>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"version\">v1.4.0</span>"),
            "{html}"
        );
        assert!(
            html.contains("<a href=\"https://github.com/acme/shop\" aria-label=\"GitHub\" title=\"GitHub\"><svg"),
            "{html}"
        );
    }

    // Another host gets the generic repository mark; a site's own links
    // replace the bar's, and the version and repository stay.
    let files = site_with(
        false,
        &Bar {
            site_nav: Some("<nav class=\"site-nav\">S</nav>"),
            version: Some("1.4.0"),
            repository: Some("https://git.example.org/shop.git"),
            links: &links,
        },
    );
    let html = page(&files, "pkg.html");
    assert!(!html.contains("id=\"topnav\""), "{html}");
    assert!(!html.contains("Guide"), "{html}");
    assert!(html.contains("<nav class=\"site-nav\">S</nav>"), "{html}");
    assert!(html.contains("aria-label=\"Repository\""), "{html}");
    assert!(html.contains("v1.4.0"), "{html}");
}

#[test]
fn stems_and_summaries() {
    assert_eq!(page_stem(""), "pkg");
    assert_eq!(page_stem("index"), "index/index");
    assert_eq!(page_stem("index.list"), "index/list");
    assert_eq!(page_stem("shop.cart"), "shop/cart");
    assert_eq!(
        summary("Adds the prices\nof a cart. Then."),
        "Adds the prices of a cart."
    );
    assert_eq!(summary("Version 1.2 is out"), "Version 1.2 is out");
    assert_eq!(summary(""), "");
}

/// A sentence never ends inside a code span.
#[test]
fn summaries_never_end_inside_a_code_span() {
    for (doc, first) in [
        (
            "Opens `open! $ FsRead` here. More.",
            "Opens `open! $ FsRead` here.",
        ),
        ("Calls `f. g` and `h? i`. More.", "Calls `f. g` and `h? i`."),
        ("Shows ``a ` b. c`` well. More.", "Shows ``a ` b. c`` well."),
        ("An unclosed ` tick. More.", "An unclosed ` tick."),
        ("Ends after `code`. More.", "Ends after `code`."),
        ("Mixed `` open. Then `x`. More.", "Mixed `` open."),
        (
            "No end inside `code. ` at all",
            "No end inside `code. ` at all",
        ),
    ] {
        assert_eq!(summary(doc), first, "{doc}");
    }
}

#[test]
fn the_page_set() {
    let files = site(false);
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "pkg.md",
            "pkg.html",
            "pkg/struct.Line.html",
            "pkg/trait.Show.html",
            "pkg/type.Price.html",
            "pkg/fn.total.html",
            "text.md",
            "text.html",
            "text/fn.slugify.html",
            "index.md",
            "index.html",
            "llms.txt",
            "llms-full.txt",
            // Each module and item page's data file (#3318).
            "data/pkg.json",
            "data/pkg/struct.Line.json",
            "data/pkg/trait.Show.json",
            "data/pkg/type.Price.json",
            "data/pkg/fn.total.json",
            "data/text.json",
            "data/text/fn.slugify.json",
            // The search index and its shard per module.
            "data/search/index.json",
            "data/search/shop.json",
            "data/search/shop.text.json"
        ]
    );
    // `Line`'s page names `Line` in `new` and `Show` in its trait head.
    let line = file(&files, "data/pkg/struct.Line.json");
    assert!(line.contains("\"page\":\"shop.Line\""), "{line}");
    assert!(line.contains("\"shop.Line\"]"), "{line}");
    assert!(line.contains("\"shop.Show\"]"), "{line}");
    // The shard holds `Line.new` with its declaration, runs and types; the
    // index lists `impl Show for Line`.
    let shard = file(&files, "data/search/shop.json");
    assert!(shard.contains("\"shop.Line.new\":{"), "{shard}");
    assert!(
        shard.contains("\"d\":\"pub fn new(name: string) -> Line\""),
        "{shard}"
    );
    assert!(shard.contains("\"r\":\"shop.Line\""), "{shard}");
    let index = file(&files, "data/search/index.json");
    assert!(
        index.contains("[\"shop.Show\",\"impl Show for Line\",\"shop.Line\"]"),
        "{index}"
    );
    assert_eq!(
        file(&files, "llms.txt"),
        "# shop\n\n> Tools for the shop.\n\n## Modules\n- [pkg](pkg.md): Tools for the shop.\n- [text](text.md): Text helpers.\n"
    );
    assert_eq!(
        file(&files, "index.md"),
        "# shop\n\n- [`pkg`](pkg.md): Tools for the shop.\n- [`text`](text.md): Text helpers.\n\n"
    );
    let full = file(&files, "llms-full.txt");
    assert!(full.starts_with("# Module `pkg`\n"), "{full}");
    assert!(full.contains("\n# Module `text`\n"), "{full}");
}

#[test]
fn items_signatures_members_impls_and_examples() {
    let files = site(false);
    let pkg = file(&files, "pkg.md");
    let want = [
        "# Module `pkg`\n\nTools for the shop.\n\n",
        "<a id=\"Line\"></a>\n## `Line`\n\n```hd\npub struct Line:\n    pub name: string\n    # private fields omitted\n```\n\nA cart's line.\n\n",
        "<a id=\"Line.name\"></a>\n### `Line.name`\n\n```hd\npub name: string\n```\n\nThe product.\n\n",
        "`impl Line`\n\n<h3 id=\"Line.new\"><code>pub fn new(name: string) -&gt; <a href=\"#Line\">Line</a></code></h3>\n\nMakes a line.\n\n```hd\nuse pkg.{Line}\n\nl := Line.new(\"tea\")\n```\n\n",
        "- `impl Show for Line`\n- `impl Eq for Line` (derived)\n\n",
        "## `Show`\n\n```hd\npub trait Show:\n    fn show(self) -> string\n```\n",
        "```hd\npub type Price = i32\n```\n",
        "<pre><code class=\"language-hd\">pub fn total(\n    prices: <a href=\"https://herringtondarkholme.github.io/hd-lang/std/collections/struct.List.html\">List</a>[i32],\n) -&gt; i32</code></pre>\n\nAdds the prices\nof a cart. Then rounds.\n\nDoes not compile (type-mismatch):\n```hd\nuse pkg.{total}\n\nx := total(1)  # error: type-mismatch\n```\n\n",
    ];
    let mut at = 0;
    for w in want {
        let found = pkg[at..]
            .find(w)
            .unwrap_or_else(|| panic!("{w:?} after {at} in\n{pkg}"));
        at += found + w.len();
    }
    assert!(!pkg.contains("fn helper") && !pkg.contains("secret") && !pkg.contains("sum + price"));
    // The module page indexes its items, each linked to its own page
    // (`cli.doc.page.index`, `cli.doc.item-page`).
    let index = file(&files, "pkg.html");
    assert!(
        index.contains(
            "class=\"symbol struct\" id=\"Line\" data-item href=\"pkg/struct.Line.html\""
        ) && index.contains("<div>A cart's line.</div>"),
        "{index}"
    );
    assert!(!index.contains("Makes a line."), "{index}");
    let html = file(&files, "pkg/struct.Line.html");
    assert!(
        html.contains(
            "<h1 id=\"Line\"><span class=\"ns\"><a href=\"../pkg.html\">shop</a>.</span>Line</h1>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<article id=\"Line.new\" data-name=\"new\"><div class=\"bar signature"),
        "{html}"
    );
    assert!(!html.contains("doc pkg.Line.new[0]"), "{html}");
    // The example's `use` header is hidden behind Show all code
    // (`cli.doc.example.hidden`).
    assert!(
        html.contains("<div class=\"example\"><pre><code><span class=\"omitted\">"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"omitted\"><span class=\"tok kw\">use</span> pkg.{<span class=\"tok ty\">Line</span>}"),
        "{html}"
    );
    // The item page's outline lists its members.
    assert!(
        html.contains(
            "<span>Fields</span><small>1</small></summary><a href=\"#Line.name\">name</a>"
        ),
        "{html}"
    );
    assert!(html.contains("href=\"../style.css\""), "{html}");
}

#[test]
fn private_items_and_members() {
    let files = site(true);
    let pkg = file(&files, "pkg.md");
    assert!(
        pkg.contains("## `helper`\n\n```hd\nfn helper() -> i32\n```\n"),
        "{pkg}"
    );
    assert!(pkg.contains("    price: i32\n```"), "{pkg}");
    assert!(pkg.contains("<h3 id=\"Line.secret\"><code>"), "{pkg}");
    assert!(!pkg.contains("private fields omitted"), "{pkg}");
}

/// `hd doc NAME` over the same package as `site`.
fn name(private: bool, name: &str) -> Result<String, Vec<String>> {
    let (ifaces, scopes, pages) = built(&[("src/lib.hd", LIB), ("src/text.hd", TEXT)]);
    let modules = [
        Module {
            path: "text",
            text: TEXT,
        },
        Module {
            path: "",
            text: LIB,
        },
    ];
    let std = std_modules();
    let std = std_of(&std);
    lookup(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &std,
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        name,
    )
}

#[test]
fn name_prints_an_item_section() {
    assert_eq!(
        name(false, "text.slugify").unwrap(),
        "## `slugify`\n\n```hd\npub fn slugify(title: string) -> string\n```\n\nTurns a title into a slug.\n"
    );
    // An item's section holds its members, and stops at the next item.
    let line = name(false, "pkg.Line").unwrap();
    assert!(line.starts_with("## `Line`\n"), "{line}");
    assert!(line.contains("<h3 id=\"Line.new\"><code>"), "{line}");
    assert!(!line.contains("## `Show`"), "{line}");
    // A member's section stops at the next heading of its level.
    let new = name(false, "pkg.Line.new").unwrap();
    assert!(
        new.starts_with("<h3 id=\"Line.new\"><code>pub fn new("),
        "{new}"
    );
    assert!(new.contains("Makes a line."), "{new}");
    assert!(
        !new.contains("## `Show`") && !new.contains("<a id"),
        "{new}"
    );
}

#[test]
fn name_prints_a_whole_module_page() {
    let files = site(false);
    assert_eq!(name(false, "pkg").unwrap(), file(&files, "pkg.md"));
    assert_eq!(name(false, "text").unwrap(), file(&files, "text.md"));
}

#[test]
fn name_hides_private_items_without_private() {
    let missing = name(false, "pkg.helper").unwrap_err();
    assert!(missing.contains(&"pkg.total".to_owned()), "{missing:?}");
    assert!(!missing.contains(&"pkg.helper".to_owned()), "{missing:?}");
    let shown = name(true, "pkg.helper").unwrap();
    assert!(shown.starts_with("## `helper`\n"), "{shown}");
    assert!(name(false, "pkg.Line.secret").is_err());
    assert!(name(true, "pkg.Line.secret").is_ok());
}

#[test]
fn name_suggests_in_each_space() {
    assert_eq!(name(false, "shop").unwrap_err(), ["pkg", "text"]);
    let items = name(false, "text.slug").unwrap_err();
    assert_eq!(items, ["text.slugify"]);
    let std_items = name(false, "std.text.nope").unwrap_err();
    assert!(!std_items.is_empty() && std_items.iter().all(|n| n.starts_with("std.text.")));
    let std_modules = name(false, "std.tex").unwrap_err();
    assert!(
        std_modules.contains(&"std.text".to_owned()),
        "{std_modules:?}"
    );
}

#[test]
fn name_prints_a_std_entry() {
    let split = name(false, "std.text.split").unwrap();
    assert!(
        split.starts_with(
            "```hd\npub fn split(self, separator: string) -> Split\n```\n\nIterates the pieces between each occurrence of `separator`, in order.\n\n"
        ),
        "{split}"
    );
    assert!(
        split.ends_with(
            "Reference: [std.text.string.split](https://herringtondarkholme.github.io/hd-lang/std/text/builtin.string.html#string.split)\n"
        ),
        "{split}"
    );
    assert_eq!(split, name(false, "std.text.string.split").unwrap());
    // `pad_start` had no summary in the table scraped from the reference.
    let pad = name(false, "std.text.pad_start").unwrap();
    assert!(pad.contains("Adds `fill` characters at the start"), "{pad}");
    assert!(pad.contains("fill: char = ' '"), "{pad}");
}

#[test]
fn name_prints_a_std_module_page() {
    let page = name(false, "std.text").unwrap();
    assert!(page.starts_with("# Module `std.text`\n"), "{page}");
    assert!(page.contains("## `process_escapes`"), "{page}");
    assert!(page.contains("<h3 id=\"string.split\"><code>"), "{page}");
    assert!(
        page.ends_with(
            "Reference: [std.text](https://herringtondarkholme.github.io/hd-lang/std/text.html)\n"
        ),
        "{page}"
    );
    assert!(!page.contains("](../../spec/"), "{page}");
    assert_eq!(
        name(false, "std.text.process_escapes")
            .unwrap()
            .matches("```hd")
            .count(),
        1
    );
}

const LINK_LIB: &str = "\
## The shop. See [`total`], [`Cart`], [`Cart.add`], [`std.text.split`], [`nothing`].

pub use pkg.{cart}
use pkg.cart.{Cart}

## Sums a [`helper`] result, not `[`plain`]` or [`a link`](x.md).
pub fn total() -> i32:
    helper()

fn helper() -> i32: 1
";

const LINK_CART: &str = "\
## Carts, summed by [`total`].

use pkg.{total}

## A cart.
pub struct Cart:
    pub n: i32

impl Cart:
    ## Adds one to a [`Cart`] with [`Cart.n`].
    pub fn add(self) -> Cart: self
";

const LINK_DEEP: &str = "\
## Deep. See [`total`], [`Cart.add`], [`cart.Cart`] and [`pkg.cart`].

use pkg.{total}
use pkg.cart
use pkg.cart.{Cart}

pub fn keep(value: cart.Cart) -> Cart: value
";

fn link_files(private: bool) -> super::Rendered {
    let sources = [
        ("src/lib.hd", LINK_LIB),
        ("src/cart.hd", LINK_CART),
        ("src/shop/deep.hd", LINK_DEEP),
    ];
    let (ifaces, scopes, pages) = built(&sources);
    let modules = [
        Module {
            path: "",
            text: LINK_LIB,
        },
        Module {
            path: "cart",
            text: LINK_CART,
        },
        Module {
            path: "shop.deep",
            text: LINK_DEEP,
        },
    ];
    let std = std_modules();
    let std = std_of(&std);
    render(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &std,
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        &Bar::default(),
    )
}

#[test]
fn a_link_to_an_item_of_the_same_module_is_its_anchor() {
    let out = link_files(false);
    let pkg = file(&out.files, "pkg.md");
    assert!(
        pkg.contains(
            "See [`total`](#total), [`Cart`](cart.md#Cart), [`Cart.add`](cart.md#Cart.add)"
        ),
        "{pkg}"
    );
    // In HTML each item has its own page (`cli.doc.item-page.anchor`).
    let html = file(&out.files, "pkg.html");
    assert!(
        html.contains("<a href=\"pkg/fn.total.html\"><code>total</code></a>"),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"cart/struct.Cart.html#Cart.add\"><code>Cart.add</code></a>"),
        "{html}"
    );
}

#[test]
fn a_name_from_a_use_links_to_the_page_of_its_module() {
    let out = link_files(false);
    let cart = file(&out.files, "cart.md");
    assert!(
        cart.contains("summed by [`total`](pkg.md#total)."),
        "{cart}"
    );
    assert!(
        cart.contains("Adds one to a [`Cart`](#Cart) with [`Cart.n`](#Cart)."),
        "{cart}"
    );
    let html = file(&out.files, "cart.html");
    assert!(
        html.contains("<a href=\"pkg/fn.total.html\"><code>total</code></a>"),
        "{html}"
    );
    // The entry page and the lists link with the same paths.
    let summary = file(&out.files, "llms.txt");
    assert!(
        summary.contains("- [cart](cart.md): Carts, summed by [`total`](pkg.md#total)."),
        "{summary}"
    );
}

#[test]
fn links_from_a_nested_module_page_climb_out() {
    let out = link_files(true);
    let deep = file(&out.files, "shop/deep.md");
    assert!(
        deep.contains(
            "See [`total`](../pkg.md#total), [`Cart.add`](../cart.md#Cart.add), [`cart.Cart`](../cart.md#Cart) and [`pkg.cart`](../cart.md)."
        ),
        "{deep}"
    );
    let html = file(&out.files, "shop/deep.html");
    assert!(
        html.contains("<a href=\"../cart/struct.Cart.html#Cart.add\">"),
        "{html}"
    );
    assert!(
        deep.contains("value: <a href=\"../cart.md#Cart\">cart.Cart</a>"),
        "{deep}"
    );
    assert!(
        deep.contains("-&gt; <a href=\"../cart.md#Cart\">Cart</a>"),
        "{deep}"
    );
    // An item page sits one directory below its module's page.
    let keep = file(&out.files, "shop/deep/fn.keep.html");
    assert!(
        keep.contains("class=\"tok ty symbol-link\" href=\"../../cart/struct.Cart.html\">"),
        "{keep}"
    );
    // `llms-full.txt` is read from the output directory.
    let full = file(&out.files, "llms-full.txt");
    assert!(full.contains("[`total`](pkg.md#total)"), "{full}");
    assert!(
        full.contains("Adds one to a [`Cart`](cart.md#Cart)"),
        "{full}"
    );
    assert!(!full.contains("](../"), "{full}");
}

#[test]
fn a_std_name_links_to_the_reference() {
    let out = link_files(false);
    let pkg = file(&out.files, "pkg.md");
    assert!(
        pkg.contains("[`std.text.split`](https://herringtondarkholme.github.io/hd-lang/std/text/builtin.string.html#string.split)"),
        "{pkg}"
    );
    let html = file(&out.files, "pkg.html");
    assert!(
        html.contains(
            "<a href=\"https://herringtondarkholme.github.io/hd-lang/std/text/builtin.string.html#string.split\">"
        ),
        "{html}"
    );
}

#[test]
fn a_broken_or_private_name_is_plain_code_and_one_warning() {
    let out = link_files(false);
    let pkg = file(&out.files, "pkg.md");
    assert!(
        pkg.contains("`nothing`") && !pkg.contains("[`nothing`]"),
        "{pkg}"
    );
    assert!(pkg.contains("Sums a `helper` result"), "{pkg}");
    // Markdown with a target, and a link that is not a name, are untouched.
    assert!(
        pkg.contains("not `[`plain`]` or [`a link`](x.md)."),
        "{pkg}"
    );
    let broken: Vec<(&str, &str, bool)> = out
        .broken
        .iter()
        .map(|b| (b.module.as_str(), b.name.as_str(), b.private))
        .collect();
    assert_eq!(
        broken,
        [("shop", "nothing", false), ("shop", "helper", true)],
        "{broken:?}"
    );
    assert!(out.files.iter().any(|f| f.path == "pkg.html"));
}

#[test]
fn a_private_name_links_when_private_items_are_documented() {
    let out = link_files(true);
    let pkg = file(&out.files, "pkg.md");
    assert!(pkg.contains("Sums a [`helper`](#helper) result"), "{pkg}");
    let names: Vec<&str> = out.broken.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["nothing"]);
}

/// A package of modules by path, with std, and no interfaces.
fn reexport_index(modules: &[Module<'_>], check: impl FnOnce(&crate::exports::Exports<'_>)) {
    let std = std_modules();
    let std = std_of(&std);
    let p = Package {
        name: "shop",
        root: "shop",
        modules,
        ifaces: &[],
        private: false,
        doc_pages: &[],
        scopes: &[],
        deps: &[("json".to_owned(), "json".to_owned())],
        std: &std,
        documentation: None,
        std_documentation: None,
        examples: None,
    };
    check(&crate::exports::Exports::new(&p));
}

#[test]
fn the_reexport_index_follows_groups_aliases_single_uses_and_chains() {
    let item = |module: &str, name: &str| Some((module.to_owned(), name.to_owned()));
    let module = |path, text| Module { path, text };
    let modules = [
        module("", include_str!("../tests/fixtures/reexport/lib.hd")),
        module("inner", include_str!("../tests/fixtures/reexport/inner.hd")),
        module("mid", include_str!("../tests/fixtures/reexport/mid.hd")),
        module("deep", include_str!("../tests/fixtures/reexport/deep.hd")),
        module("a", include_str!("../tests/fixtures/reexport/a.hd")),
        module("b", include_str!("../tests/fixtures/reexport/b.hd")),
    ];
    reexport_index(&modules, |ex| {
        assert_eq!(ex.resolve("shop", "Thing"), item("shop.inner", "Thing"));
        assert_eq!(ex.resolve("shop", "build"), item("shop.inner", "make"));
        assert_eq!(ex.resolve("shop", "make"), None);
        // A single use with an alias, then a chain through `mid`.
        assert_eq!(ex.resolve("shop", "Chained"), item("shop.deep", "Deep"));
        // A module is no item.
        assert_eq!(ex.resolve("shop", "inner"), None);
        // A loop ends, with no target.
        assert_eq!(ex.resolve("shop", "Loop"), None);
        assert_eq!(ex.resolve("shop.a", "Loop"), None);
        let listed: Vec<(String, String, String, bool)> = ex.items("shop");
        let listed: Vec<(&str, &str, &str, bool)> = listed
            .iter()
            .map(|(p, m, n, f)| (p.as_str(), m.as_str(), n.as_str(), *f))
            .collect();
        // The module re-export and the loop are no items; a dependency's
        // item is listed as written.
        assert_eq!(
            listed,
            [
                ("Thing", "shop.inner", "Thing", true),
                ("build", "shop.inner", "make", true),
                ("Chained", "shop.deep", "Deep", true),
                ("parse", "json", "parse", false),
            ]
        );
    });
}

#[test]
fn a_long_reexport_chain_resolves_without_recursion() {
    // 2000 modules, each passing `Deep` on to the next: the walk is a loop.
    let n = 2000;
    let texts: Vec<(String, String)> = (0..n)
        .map(|k| {
            let text = if k + 1 == n {
                include_str!("../tests/fixtures/reexport/deep.hd").to_owned()
            } else {
                format!("pub use pkg.m{}.{{Deep}}\n", k + 1)
            };
            (format!("m{k}"), text)
        })
        .collect();
    let modules: Vec<Module<'_>> = texts
        .iter()
        .map(|(path, text)| Module { path, text })
        .collect();
    reexport_index(&modules, |ex| {
        assert_eq!(
            ex.resolve("shop.m0", "Deep"),
            Some((format!("shop.m{}", n - 1), "Deep".to_owned()))
        );
    });
}

#[test]
fn std_names_follow_pub_use_not_child_modules() {
    // The declaring item's signature, under the public name.
    let url = name(false, "std.url.UrlComponent").unwrap();
    assert_eq!(
        url.lines().nth(1),
        Some(["pub enum", "UrlComponent:"].join(" ").as_str())
    );
    assert!(url.contains("Reference: [std.url.UrlComponent]("), "{url}");
    let hash = name(false, "std.hash.Hash").unwrap();
    assert!(
        hash.lines()
            .nth(1)
            .is_some_and(|l| l.starts_with("pub trait")),
        "{hash}"
    );
    assert!(hash.contains("Reference: [std.hash.Hash]("), "{hash}");
    // A member of a re-exported type, under its public path.
    let write = name(false, "std.hash.Hasher.write_i32").unwrap();
    assert!(write.contains("fn write_i32("), "{write}");
    assert!(write.contains("[std.hash.Hasher.write_i32]("), "{write}");
    // A chain: std.meta re-exports std.rt's re-export of std.rt.hint.
    assert!(
        name(false, "std.meta.inline")
            .unwrap()
            .contains("pub fn inline(")
    );
    // A child module's items are no items of its parent.
    // `path/posix.hd` declares `MAIN_SEPARATOR` and `std.path`
    // does not re-export it.
    let path = name(false, "std.path.MAIN_SEPARATOR").unwrap_err();
    assert!(
        !path.iter().any(|n| n.contains("MAIN_SEPARATOR")),
        "{path:?}"
    );
    assert!(name(false, "std.path.posix.MAIN_SEPARATOR").is_ok());
    assert!(name(false, "std.path.posix.join").is_ok());
    // Candidates are the module's own names and its re-exports, never the
    // declaring module's.
    let missing = name(false, "std.hash.nothing").unwrap_err();
    assert!(
        missing.contains(&"std.hash.Hasher".to_owned()),
        "{missing:?}"
    );
    assert!(
        !missing.iter().any(|n| n.starts_with("std.hash.Copy")),
        "{missing:?}"
    );
}

#[test]
fn a_std_module_page_lists_its_reexports() {
    let page = name(false, "std.hash").unwrap();
    assert!(
        page.contains("- [`Hash`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Hash.html): A type whose values write their hash bytes"),
        "{page}"
    );
    assert!(!page.contains("## `Hash`"), "{page}");
    // A module re-export is no item.
    let path = name(false, "std.path").unwrap();
    assert!(!path.contains("`posix`"), "{path}");
}

const REEXPORT_LIB: &str = "\
## See [`Thing`], [`pkg.Renamed`] and [`std.url.UrlComponent`].

pub use pkg.inner.{Thing, Thing as Renamed}
";

const REEXPORT_INNER: &str = "\
## A thing.
pub struct Thing:
    pub n: i32
";

#[test]
fn links_and_pages_follow_reexports() {
    let sources = [
        ("src/lib.hd", REEXPORT_LIB),
        ("src/inner.hd", REEXPORT_INNER),
    ];
    let (ifaces, scopes, pages) = built(&sources);
    let modules = [
        Module {
            path: "",
            text: REEXPORT_LIB,
        },
        Module {
            path: "inner",
            text: REEXPORT_INNER,
        },
    ];
    let std = std_modules();
    let std = std_of(&std);
    let out = render(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private: false,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &std,
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        &Bar::default(),
    );
    let pkg = file(&out.files, "pkg.md");
    assert_eq!(pkg.matches("## `Thing`").count(), 1);
    assert!(!out.files.iter().any(|f| f.path == "inner.html"));
    assert!(
        pkg.contains("[`Thing`](#Thing), [`pkg.Renamed`](#Thing)"),
        "{pkg}"
    );
    assert!(
        pkg.contains("[`std.url.UrlComponent`](https://herringtondarkholme.github.io/hd-lang/std/url/enum.UrlComponent.html)"),
        "{pkg}"
    );
    assert!(pkg.contains("- [`Renamed`](#Thing): A thing.\n"), "{pkg}");
    assert!(out.broken.is_empty(), "{:?}", out.broken);
}

#[test]
fn html_pages_have_the_module_sidebar_the_outline_and_highlighted_hd() {
    let files = site(false);
    let pkg = file(&files, "pkg.html");
    // The module sidebar marks the page's own module.
    assert!(
        pkg.contains("<a class=\"module active\" href=\"pkg.html\" aria-current=\"page\">"),
        "{pkg}"
    );
    assert!(
        pkg.contains("<a class=\"module\" href=\"text.html\">"),
        "{pkg}"
    );
    // The outline groups the module's items by kind, each linked to its
    // page (`cli.doc.outline.modules`).
    assert!(
        pkg.contains(
            "<span>Traits</span><small>1</small></summary><a href=\"pkg/trait.Show.html\">Show</a>"
        ),
        "{pkg}"
    );
    assert!(
        pkg.contains("<a href=\"pkg/fn.total.html\">total</a>"),
        "{pkg}"
    );
    assert!(
        pkg.contains("src=\"assets/doc.js\"")
            && pkg.contains("href=\"style.css\"")
            && !pkg.contains("<style>")
            && !pkg.contains("<script>"),
        "{pkg}"
    );
    // Signatures are highlighted with the website's token classes.
    let total = file(&files, "pkg/fn.total.html");
    assert!(
        total.contains("<span class=\"tok kw\">pub</span> <span class=\"tok kw\">fn</span>"),
        "{total}"
    );
    // A page with no items has no outline.
    assert!(!file(&files, "index.html").contains("<aside class=\"rail\""));
}

#[test]
fn type_offsets_follow_members_and_skip_shadowed_parameters() {
    let text = include_str!("../tests/fixtures/signature.hd");
    let parse = hd_syntax::parse(text.as_bytes());
    let items = super::items::linked_items(text, &parse, false, false);
    let names = |it: &super::items::Item| {
        let sig = &it.section.signature;
        sig.types
            .iter()
            .map(|r| sig.text[r.clone()].to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&items[0]), ["Pair"]);
    assert_eq!(names(&items[1]), ["T", "T"]);
}

#[test]
fn methods_are_single_headings_and_impls_follow_members() {
    let files = site(false);
    // The module page is its documentation and an index by kind; the
    // members are on the item pages.
    let index = file(&files, "pkg.html");
    let mut rest = index;
    for part in [
        "id=\"structs\"><h2>Structs",
        "id=\"traits\"><h2>Traits",
        "id=\"type-aliases\"><h2>Type Aliases",
        "id=\"functions\"><h2>Functions",
        "id=\"modules\"><h2>Modules",
        "On this page",
        ">Structs<",
        ">Traits<",
        ">Type Aliases<",
        ">Functions<",
        ">Modules<",
    ] {
        assert!(rest.contains(part), "missing {part} in {index}");
        rest = rest.split_once(part).map_or("", |(_, tail)| tail);
    }
    assert!(!index.contains("id=\"Line.new\""), "{index}");
    let html = file(&files, "pkg/struct.Line.html");
    assert_eq!(html.matches("id=\"Line.new\"").count(), 1);
    let mut rest = html;
    for part in [
        ">Fields <small>",
        ">Inherent methods <small>",
        "<details class=\"implBlock\" id=\"impl-Line.new",
        "<article id=\"Line.new\"",
        "Makes a line.",
        "id=\"traits\"><h2>Trait methods",
        "<details class=\"implBlock\" id=\"Line.impl-",
        "href=\"trait.Show.html\"",
        "href=\"#Line\"",
        "The text.</p>",
        "class=\"read-more\" href=\"trait.Show.html#Show.show\"",
        "class=\"tag\">derived<",
        "On this page",
        ">Fields<",
        ">Inherent methods<",
        ">Trait methods<",
    ] {
        assert!(rest.contains(part), "missing {part} in {html}");
        rest = rest.split_once(part).map_or("", |(_, tail)| tail);
    }
}

#[test]
fn index_keeps_direct_children_and_llms_keeps_all_paths() -> Result<(), String> {
    let sources = [
        (
            "src/lib.hd",
            include_str!("../tests/fixtures/navigation/src/lib.hd"),
        ),
        (
            "src/a/mod.hd",
            include_str!("../tests/fixtures/navigation/src/a/mod.hd"),
        ),
        (
            "src/a/b.hd",
            include_str!("../tests/fixtures/navigation/src/a/b.hd"),
        ),
        (
            "src/c.hd",
            include_str!("../tests/fixtures/navigation/src/c.hd"),
        ),
    ];
    let (ifaces, scopes, pages) = built(&sources);
    let modules: Vec<_> = ["", "a", "a.b", "c"]
        .into_iter()
        .zip(sources)
        .map(|(path, (_, text))| Module { path, text })
        .collect();
    let files = render(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private: false,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &[],
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        &Bar::default(),
    )
    .files;
    let md = file(&files, "index.md");
    assert!(
        md.contains("(a.md): Tools for `a.b`.") && md.contains("(c.md)"),
        "{md}"
    );
    assert!(!md.contains("(a/b.md)"));
    let main = file(&files, "index.html")
        .split_once("<main ")
        .ok_or("no entry page")?
        .1;
    assert!(main.contains("href=\"a.html\"") && main.contains("href=\"c.html\""));
    assert!(!main.contains("href=\"a/b.html\""));
    assert!(file(&files, "llms.txt").contains("[a.b](a/b.md)"));
    let nested = file(&files, "a/b.html");
    assert!(nested.contains("href=\"../style.css\""));
    assert!(nested.contains("src=\"../assets/doc.js\""));
    assert!(nested.contains("<body id=\"top\">"));
    assert!(file(&files, "a.html").contains("href=\"a/b.html\""));
    Ok(())
}

/// `cli.doc.lifecycle`: each mark is a label beside its name on the
/// page title, the member entry and the index row, and its message sits
/// under the summary. The search shard and the page data carry it.
#[test]
fn lifecycle_marks_show_beside_names_and_in_the_data() {
    const LIB: &str = include_str!("../tests/fixtures/lifecycle/lib.hd");
    const OLD: &str = include_str!("../tests/fixtures/lifecycle/old.hd");
    let (ifaces, scopes, pages) = built(&[("src/lib.hd", LIB), ("src/old.hd", OLD)]);
    let modules = [
        Module {
            path: "",
            text: LIB,
        },
        Module {
            path: "old",
            text: OLD,
        },
    ];
    let files = render(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private: false,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &[],
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        &Bar::default(),
    )
    .files;
    let deprecated = "<small class=\"tag deprecated\">deprecated</small>";
    let concat = file(&files, "pkg/fn.concat.html");
    assert!(
        concat.contains(&format!("concat{deprecated}</h1>")),
        "{concat}"
    );
    assert!(
        concat.contains(
            "<p>Joins two titles.</p><p class=\"notice deprecated\"><b>Deprecated:</b> call <a href=\"fn.join.html\"><code>join</code></a> instead</p>"
        ),
        "{concat}"
    );
    let index = file(&files, "pkg.html");
    assert!(
        index.contains(&format!("<s>concat</s>{deprecated}")),
        "{index}"
    );
    assert!(index.contains("Draft<small class=\"tag experimental\">experimental</small>"));
    assert!(
        index.contains(&format!("<s>old</s>{deprecated}")),
        "{index}"
    );
    assert!(!index.contains("<s>join</s>") && !index.contains("<s>Draft</s>"));
    let draft = file(&files, "pkg/struct.Draft.html");
    assert!(draft.contains("Draft<small class=\"tag experimental\">experimental</small></h1>"));
    // A bare mark has a label and no message.
    assert!(!draft.contains("notice experimental"), "{draft}");
    assert_eq!(draft.matches(deprecated).count(), 2, "{draft}");
    assert!(
        draft.contains(
            "<p class=\"notice deprecated\"><b>Deprecated:</b> read <code>body</code></p>"
        )
    );
    assert_eq!(draft.matches("notice deprecated").count(), 1, "{draft}");
    let old = file(&files, "old.html");
    assert!(old.contains(&format!("old{deprecated}</h1>")), "{old}");
    assert!(old.contains(
        "<p>The first shapes.</p><p class=\"notice deprecated\"><b>Deprecated:</b> use the root module</p>"
    ));
    let shard = file(&files, "data/search/shop.json");
    assert!(
        shard.contains("\"dep\":\"call <code>join</code> instead\""),
        "{shard}"
    );
    assert!(shard.contains("\"exp\":\"\""), "{shard}");
    assert_eq!(shard.matches("\"dep\"").count(), 3, "{shard}");
    assert!(file(&files, "data/search/shop.old.json").contains("\"dep\":\"use the root module\""));
    let data = file(&files, "data/pkg/struct.Draft.json");
    assert!(
        data.contains("\"marks\":{\"shop.Draft\":{\"exp\":\"\"},\"shop.Draft.legacy\":{\"dep\":\"read <code>body</code>\"},\"shop.Draft.size\":{\"dep\":\"\"}}"),
        "{data}"
    );
    assert!(!file(&files, "data/pkg/fn.join.json").contains("\"marks\""));
}

/// A page's text without its tags, as a reader sees it.
fn shown(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[test]
fn interface_annotations_stand_above_their_declarations() {
    const LIB: &str = include_str!("../tests/fixtures/annotations/lib.hd");
    let (ifaces, scopes, pages) = built(&[("src/lib.hd", LIB)]);
    let modules = [Module {
        path: "",
        text: LIB,
    }];
    let files = render(
        &Package {
            name: "shop",
            root: "shop",
            modules: &modules,
            ifaces: &ifaces,
            private: false,
            doc_pages: &pages,
            scopes: &scopes,
            deps: &[],
            std: &[],
            documentation: None,
            std_documentation: None,
            examples: None,
        },
        &Bar::default(),
    )
    .files;
    // The declaration block shows the item's and each member's annotations
    // as written; each is a code element of its own.
    let failure = file(&files, "pkg/enum.Failure.html");
    assert!(
        shown(failure).contains(
            "@error\npub enum Failure:\n    @error(\"missing ${path}\")\n    Missing(path: string)\n    @error(\"busy\")\n    Busy"
        ),
        "{failure}"
    );
    assert!(failure.contains("<code class=\"annot\">"), "{failure}");
    // A member's row shows its own annotations above its signature.
    let row = &failure[failure
        .find("<article id=\"Failure.Missing\"")
        .expect("row")..];
    assert!(row.starts_with("<article id=\"Failure.Missing\" data-name=\"Missing\"><pre class=\"annots\"><code class=\"annot\">"), "{row}");
    // A build directive changes no caller's code and is left out.
    let read = file(&files, "pkg/fn.read.html");
    assert!(
        shown(read).contains("@must_use(\"the number is the point\")\npub fn read() -> i32"),
        "{read}"
    );
    assert!(
        !read.contains("@inline") && !shown(read).contains("inline"),
        "{read}"
    );
    let md = file(&files, "pkg.md");
    assert!(
        md.contains("```hd\n@error\npub enum Failure:\n    @error(\"missing ${path}\")"),
        "{md}"
    );
    assert!(
        md.contains("```hd\n@must_use(\"the number is the point\")\npub fn read() -> i32\n```"),
        "{md}"
    );
    assert!(!md.contains("@inline") && !md.contains("@derive"), "{md}");
    // An attached fact shows as written, its name linked to its declaration.
    let home = file(&files, "pkg/fn.home.html");
    assert!(
        home.contains("<code class=\"annot\">@<a class=\"tok ty symbol-link\" href=\"fn.route.html\">route</a>("),
        "{home}"
    );
    assert!(
        shown(home).contains("@route(\"/\")\npub fn home() -> string"),
        "{home}"
    );
    // A derive shows as its implementations, each marked derived.
    assert!(md.contains("- `impl Eq for Failure` (derived)"), "{md}");
}
