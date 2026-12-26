//! `hd lsp` over a package on the disk, message by message: what each request
//! answers, and that it reads unsaved text. What the framing and the documents
//! do has `cli/lsp-*` cases; `src/lsp_job_tests.rs` counts the compiler's work.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_testkit::Scratch;
use serde_json::{Value, json};

/// The protocol's numbers of the kinds of item a completion offers.
const METHOD: u64 = 2;
const FIELD: u64 = 5;
const VARIABLE: u64 = 6;
const MODULE: u64 = 9;
const VALUE: u64 = 12;
/// Its number of the tag of a deprecated item.
const DEPRECATED: u64 = 1;

/// One package, `app`. The messages name its directory `/p`.
struct Memory {
    dir: Scratch,
    /// The URI of the directory.
    root: String,
}

impl Memory {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("lsp-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), &name);
        let manifest = ("hd.toml", "[package]\nname = \"app\"\n");
        for (path, text) in [&[manifest], files].concat() {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
            std::fs::write(path, text).expect("a file");
        }
        let path = hd_base::path::canonicalize(&dir).expect("the package");
        // As VS Code writes a drive.
        let path = path.to_string_lossy().replace('\\', "/");
        let root = format!(
            "file:///{}",
            path.trim_start_matches('/').replace(':', "%3A")
        );
        Memory { dir, root }
    }
}

/// A running `hd lsp`.
struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    root: String,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Client {
    fn new(disk: &Memory) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hd"))
            .arg("lsp")
            .current_dir(&disk.dir)
            .env("HD_CACHE", crate::shared_objects(disk.dir.cache()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("run hd");
        Client {
            input: child.stdin.take().expect("standard input"),
            output: BufReader::new(child.stdout.take().expect("standard output")),
            child,
            root: disk.root.clone(),
        }
    }

    fn send(&mut self, message: &Value) {
        let body = message.to_string().replace("file:///p", &self.root);
        write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len()).expect("a message");
        self.input.flush().expect("a message");
    }

    /// The next message of the server's.
    fn hear(&mut self) -> Value {
        let mut header = String::new();
        self.output.read_line(&mut header).expect("a header");
        let length = header.strip_prefix("Content-Length: ").expect("a length");
        let mut body = vec![0; length.trim().parse().expect("a number")];
        self.output.read_line(&mut header).expect("an empty line");
        self.output.read_exact(&mut body).expect("a body");
        let body = String::from_utf8(body).expect("UTF-8");
        serde_json::from_str(&body.replace(&self.root, "file:///p")).expect("JSON")
    }

    fn notify(&mut self, method: &str, params: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": method, "method": method, "params": params}));
        let answer = self.hear();
        // A notification has no answer, so this is the request's.
        assert_eq!(answer["id"], method);
        assert_eq!(answer.get("error"), None, "{method}");
        answer["result"].clone()
    }
}

const SHAPES: &str = include_str!("programs/lsp/shapes.hd");
const LIB: &str = include_str!("programs/lsp/lib.hd");

/// An initialized server with `src/lib.hd` open as `text`.
fn opened(disk: &Memory, text: &str) -> Client {
    let mut server = Client::new(disk);
    server.request("initialize", &json!({"capabilities": {}}));
    open(&mut server, "src/lib.hd", text);
    server
}

fn open(server: &mut Client, file: &str, text: &str) {
    let uri = format!("file:///p/{file}");
    server.notify(
        "textDocument/didOpen",
        &json!({"textDocument": {"uri": uri, "languageId": "hd", "version": 1, "text": text}}),
    );
}

/// The whole of `file`, which is open, becomes `text`.
fn change(server: &mut Client, file: &str, text: &str) {
    let uri = format!("file:///p/{file}");
    server.notify(
        "textDocument/didChange",
        &json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": text}]
        }),
    );
}

fn at_of(file: &str, line: u32, character: u32) -> Value {
    json!({
        "textDocument": {"uri": format!("file:///p/{file}")},
        "position": {"line": line, "character": character}
    })
}

fn at(line: u32, character: u32) -> Value {
    at_of("src/lib.hd", line, character)
}

fn hover(server: &mut Client, line: u32, character: u32) -> Option<String> {
    let shown = server.request("textDocument/hover", &at(line, character));
    Some(shown.get("contents")?["value"].as_str()?.to_owned())
}

/// A hover's code block and the doc after it.
fn parts(shown: &str) -> (&str, &str) {
    let rest = shown.strip_prefix("```hd\n").expect("a code block");
    let (code, doc) = rest.split_once("\n```").expect("a closed code block");
    (code, doc.trim_start())
}

/// A location's URI, and the line and character it starts at.
fn place_of(place: &Value) -> (String, (u32, u32)) {
    let start = &place["range"]["start"];
    let number = |name: &str| start[name].as_u64().and_then(|n| u32::try_from(n).ok());
    let uri = place["uri"].as_str().expect("a URI").to_owned();
    let (line, character) = (number("line"), number("character"));
    (
        uri,
        (line.expect("a line"), character.expect("a character")),
    )
}

fn definition(server: &mut Client, line: u32, character: u32) -> Option<(String, (u32, u32))> {
    let found = server.request("textDocument/definition", &at(line, character));
    (!found.is_null()).then(|| place_of(&found))
}

/// The items a completion at `(line, character)` of `src/lib.hd` offers.
fn offered(server: &mut Client, line: u32, character: u32) -> Vec<Value> {
    let found = server.request("textDocument/completion", &at(line, character));
    let items = found.get("items").unwrap_or(&found);
    items.as_array().cloned().unwrap_or_default()
}

/// The documentation of the item labelled `label` among `items`, as
/// `completionItem/resolve` gives it.
fn resolved(server: &mut Client, items: &[Value], label: &str) -> Option<String> {
    let item = items.iter().find(|item| item["label"] == label)?;
    let item = server.request("completionItem/resolve", item);
    Some(item.get("documentation")?["value"].as_str()?.to_owned())
}

#[test]
fn hover_shows_an_items_signature_and_doc_and_definition_finds_it() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // `area` in `shapes.area(twice)`.
    let shown = hover(&mut server, 4, 12).expect("hover");
    assert_eq!(
        parts(&shown),
        ("pub fn area(side: i64) -> i64", "The area of a square.")
    );
    let (uri, start) = definition(&mut server, 4, 12).expect("definition");
    assert_eq!(uri, "file:///p/src/shapes.hd");
    assert_eq!(start.0, 1);
}

#[test]
fn hover_shows_a_locals_type_and_definition_finds_its_binding() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // `twice` after `+`.
    assert_eq!(
        hover(&mut server, 4, 26).as_deref(),
        Some("```hd\nlet twice: i64\n```")
    );
    let (uri, start) = definition(&mut server, 4, 26).expect("definition");
    assert_eq!(uri, "file:///p/src/lib.hd");
    assert_eq!(start, (3, 8));
    // A parameter.
    assert_eq!(
        hover(&mut server, 3, 16).as_deref(),
        Some("```hd\nlet n: i64\n```")
    );
}

#[test]
fn nothing_shows_where_no_name_is() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    assert_eq!(hover(&mut server, 1, 0), None);
    assert_eq!(definition(&mut server, 2, 0), None);
}

#[test]
fn hover_reads_the_unsaved_text() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // Rename the local in the buffer only.
    change(
        &mut server,
        "src/lib.hd",
        include_str!("programs/lsp/renamed.hd"),
    );
    assert_eq!(
        hover(&mut server, 2, 5).as_deref(),
        Some("```hd\nlet label: string\n```")
    );
}

const DEMO: &str = include_str!("programs/lsp/demo.hd");

#[test]
fn hover_and_definition_find_an_item_of_the_same_module() {
    let disk = Memory::new(&[("src/lib.hd", DEMO)]);
    let mut server = opened(&disk, DEMO);
    let shown = hover(&mut server, 5, 10).expect("hover");
    assert_eq!(
        parts(&shown),
        ("fn double(x: i32) -> i32", "Doubles a number.")
    );
    let (uri, start) = definition(&mut server, 5, 10).expect("definition");
    assert_eq!((uri.as_str(), start), ("file:///p/src/lib.hd", (1, 3)));
}

const POINT: &str = include_str!("programs/lsp/point.hd");

#[test]
fn a_method_and_a_field_show_their_declarations() {
    let disk = Memory::new(&[("src/lib.hd", POINT)]);
    let mut server = opened(&disk, POINT);
    // `twice` in `p.twice()`.
    let shown = hover(&mut server, 10, 16).expect("hover");
    assert_eq!(parts(&shown), ("fn twice(self) -> i64", "Twice x."));
    let (_, start) = definition(&mut server, 10, 16).expect("definition");
    assert_eq!(start, (6, 7));
    // `x` in `p.x`.
    let shown = hover(&mut server, 11, 14).expect("hover");
    assert_eq!(parts(&shown), ("x: i64", "Across."));
    let (_, start) = definition(&mut server, 11, 14).expect("definition");
    assert_eq!(start, (2, 4));
}

const COMPLETE: &str = include_str!("programs/lsp/complete.hd");
const COMPLETE_DERIVED: &str = include_str!("programs/lsp/complete_derived.hd");

/// The labels and kinds a completion at `(line, character)` of `text`,
/// open as `src/lib.hd`, offers.
fn complete(text: &str, line: u32, character: u32) -> Vec<(String, u64)> {
    let disk = Memory::new(&[("src/lib.hd", text), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, text);
    offered(&mut server, line, character)
        .iter()
        .map(|item| {
            let label = item["label"].as_str().expect("a label");
            (label.to_owned(), item["kind"].as_u64().expect("a kind"))
        })
        .collect()
}

fn has(items: &[(String, u64)], label: &str, kind: u64) -> bool {
    items.iter().any(|(l, k)| l == label && *k == kind)
}

#[test]
fn completion_after_a_dot_offers_the_fields_and_methods_of_the_receivers_type() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.)");
    let items = complete(&text, 13, 14);
    assert!(has(&items, "x", FIELD), "{items:?}");
    assert!(has(&items, "twice", METHOD), "{items:?}");
    // A name being written after the dot gets the same list.
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.tw)");
    let items = complete(&text, 13, 16);
    assert!(has(&items, "twice", METHOD), "{items:?}");
}

/// Only the methods a call on the receiver resolves are offered: `p.` on
/// a plain struct offers its own members, not the built-in types' or the
/// blanket impls', and `clone`, which every such struct has
/// (`ref.clone.auto`). A derive adds exactly the derived trait's methods.
#[test]
fn completion_after_a_dot_offers_only_the_methods_the_receiver_has() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.)");
    assert_eq!(
        complete(&text, 13, 14),
        [
            ("clone".to_owned(), METHOD),
            ("twice".to_owned(), METHOD),
            ("x".to_owned(), FIELD),
        ]
    );
    // `@derive(Eq)` adds exactly `eq`; a field and a method may share a
    // name, and both are offered.
    let text = COMPLETE_DERIVED.replace("println(p.twice().to_string())", "println(p.)");
    assert_eq!(
        complete(&text, 15, 14),
        [
            ("clone".to_owned(), METHOD),
            ("eq".to_owned(), METHOD),
            ("twice".to_owned(), METHOD),
            ("x".to_owned(), FIELD),
            ("x".to_owned(), METHOD),
        ]
    );
}

#[test]
fn completion_after_a_module_name_offers_its_public_items() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "shapes.");
    let items = complete(&text, 13, 11);
    assert_eq!(items, [("area".to_owned(), VALUE)]);
}

#[test]
fn completion_elsewhere_offers_the_names_in_scope() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(co)");
    let items = complete(&text, 13, 14);
    for (label, kind) in [
        ("count", VARIABLE),
        ("p", VARIABLE),
        ("P", VALUE),
        ("main", VALUE),
        ("println", VALUE),
        ("shapes", MODULE),
    ] {
        assert!(has(&items, label, kind), "{label}: {items:?}");
    }
    // A local of another function is not in scope.
    assert!(!items.iter().any(|(l, _)| l == "side"), "{items:?}");
}

#[test]
fn completion_in_a_use_path_offers_modules() {
    let text = COMPLETE.replace("use pkg.shapes", "use pkg.");
    let items = complete(&text, 0, 8);
    assert!(has(&items, "shapes", MODULE), "{items:?}");
    let text = COMPLETE.replace("use pkg.shapes", "use std.coll");
    let items = complete(&text, 0, 12);
    assert!(has(&items, "collections", MODULE), "{items:?}");
}

const AREA_USER: &str = include_str!("programs/lsp/area_user.hd");

/// `textDocument/references` at a position of `src/lib.hd`: each place
/// as its file and `line:character` start.
fn references(
    server: &mut Client,
    (line, character): (u32, u32),
    include_declaration: bool,
) -> Vec<(String, u32, u32)> {
    let mut params = at(line, character);
    params["context"] = json!({"includeDeclaration": include_declaration});
    let found = server.request("textDocument/references", &params);
    let places = found.as_array().map_or_default(Vec::as_slice);
    places
        .iter()
        .map(|place| {
            let (uri, (line, character)) = place_of(place);
            let file = uri
                .strip_prefix("file:///p/")
                .expect("a file of the package");
            (file.to_owned(), line, character)
        })
        .collect()
}

#[test]
fn references_find_an_items_uses_across_the_package() {
    let disk = Memory::new(&[
        ("src/lib.hd", LIB),
        ("src/shapes.hd", SHAPES),
        ("src/area_user.hd", AREA_USER),
    ]);
    let mut server = opened(&disk, LIB);
    // `area` in `shapes.area(twice)`: its call there, the `use` and both
    // calls in `area_user.hd`, and with the declaration, its name in
    // `shapes.hd`.
    let uses = [
        ("src/area_user.hd".to_owned(), 0, 16),
        ("src/area_user.hd".to_owned(), 3, 4),
        ("src/area_user.hd".to_owned(), 3, 14),
        ("src/lib.hd".to_owned(), 4, 11),
    ];
    assert_eq!(references(&mut server, (4, 12), false), uses);
    let mut with = uses.to_vec();
    with.push(("src/shapes.hd".to_owned(), 1, 7));
    assert_eq!(references(&mut server, (4, 12), true), with);
}

/// A module with a check error keeps its uses of a method, which only
/// its checked bodies name: `user.hd`'s `wrong` returns `b.grow()` as a
/// string, and its three calls are found from `lib.hd`, cold and from
/// the cache.
#[test]
fn references_find_uses_in_another_module_with_errors() {
    let lib = include_str!("programs/lsp/boxes_lib.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", lib),
        ("src/boxes.hd", include_str!("programs/lsp/boxes.hd")),
        (
            "src/user.hd",
            include_str!("programs/lsp/boxes_user_errors.hd"),
        ),
    ]);
    let mut server = opened(&disk, lib);
    let uses = [
        ("src/lib.hd".to_owned(), 3, 6),
        ("src/user.hd".to_owned(), 3, 6),
        ("src/user.hd".to_owned(), 3, 17),
        ("src/user.hd".to_owned(), 6, 6),
    ];
    for _ in 0..2 {
        assert_eq!(references(&mut server, (3, 7), false), uses);
    }
}

#[test]
fn references_find_a_locals_uses_in_its_function() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // `twice` after `+`: its binding, and its two reads.
    assert_eq!(
        references(&mut server, (4, 26), true),
        [
            ("src/lib.hd".to_owned(), 3, 8),
            ("src/lib.hd".to_owned(), 4, 16),
            ("src/lib.hd".to_owned(), 4, 25),
        ]
    );
    assert_eq!(
        references(&mut server, (4, 26), false),
        [
            ("src/lib.hd".to_owned(), 4, 16),
            ("src/lib.hd".to_owned(), 4, 25),
        ]
    );
    // No name there: `null`, shown as no places.
    assert_eq!(references(&mut server, (0, 0), true), []);
}

/// References from a use and from the declaration agree: a field's
/// include its label in a struct literal, a method's its call, a type's
/// its `impl` and its literal; a module's name answers none.
#[test]
fn references_find_members_and_types_from_a_use_or_the_declaration() {
    let disk = Memory::new(&[("src/lib.hd", COMPLETE), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, COMPLETE);
    let at = |places: &[(u32, u32)]| -> Vec<(String, u32, u32)> {
        places
            .iter()
            .map(|&(l, c)| ("src/lib.hd".to_owned(), l, c))
            .collect()
    };
    // `x`: `self.x`, then its declaration `x: i64`.
    let x = at(&[(4, 4), (8, 13), (11, 16)]);
    assert_eq!(references(&mut server, (8, 13), true), x);
    assert_eq!(references(&mut server, (4, 4), true), x);
    // `twice`: the call, then `fn twice`.
    let twice = at(&[(7, 7), (13, 14)]);
    assert_eq!(references(&mut server, (13, 15), true), twice);
    assert_eq!(references(&mut server, (7, 8), true), twice);
    // `P`: `struct P`, then `P { x: 1 }`.
    let p = at(&[(2, 7), (6, 5), (11, 12)]);
    assert_eq!(references(&mut server, (2, 7), true), p);
    assert_eq!(references(&mut server, (11, 12), true), p);
    // `shapes` in `use pkg.shapes`.
    assert_eq!(references(&mut server, (0, 8), true), []);
}

/// `grammar.recovery.unclosed`: a delimiter still open where the input
/// or the function ends closes there, so `.` in it completes as if it
/// were closed: in a call, a list, a struct literal and nested calls.
#[test]
fn completion_inside_a_delimiter_left_open_offers_the_members() {
    let members = [
        ("clone".to_owned(), METHOD),
        ("twice".to_owned(), METHOD),
        ("x".to_owned(), FIELD),
    ];
    for written in [
        "println(p.",
        "let l = [p.",
        "let q = P { x: p.",
        "println(shapes.area(p.",
    ] {
        let text = COMPLETE.replace("println(p.twice().to_string())", written);
        let col = 4 + u32::try_from(written.len()).unwrap();
        assert_eq!(complete(&text, 13, col), members, "{written}");
    }
    // Mid-file: the delimiter's scope ends at the next item.
    let text = include_str!("programs/lsp/complete_unclosed.hd");
    assert_eq!(complete(text, 13, 14), members);
}

/// A check error anywhere leaves hover to every name that resolved: an
/// error in an earlier function, in the hovered one after the name, in a
/// later one, and in another module (the owner's `s.split(",")` case).
#[test]
fn hover_answers_in_a_module_with_errors() {
    let text = include_str!("programs/lsp/hover_errors.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", text),
        (
            "src/other.hd",
            include_str!("programs/lsp/hover_errors_other.hd"),
        ),
    ]);
    let mut server = opened(&disk, text);
    let split = hover(&mut server, 8, 22).unwrap_or_default();
    assert_eq!(
        parts(&split).0,
        "pub fn split(self, separator: string) -> Split"
    );
    for ((line, character), shown) in [
        ((10, 5), "let parts: Split"),
        ((17, 12), "pub fn broken() -> i64"),
        ((17, 23), "fn before() -> i64"),
        ((17, 34), "fn after() -> i64"),
    ] {
        let got = hover(&mut server, line, character);
        let got = got.unwrap_or_else(|| panic!("no hover at {line}:{character}"));
        assert_eq!(parts(&got).0, shown, "{line}:{character}");
    }
    // A function whose last line is half typed, `println(line.`, with a
    // check error besides: hover, definition and references read it as
    // written, as completion does.
    let typing = format!(
        "{text}{}",
        include_str!("programs/lsp/hover_errors_typing.hd")
    );
    let disk = Memory::new(&[
        ("src/lib.hd", &typing),
        (
            "src/other.hd",
            include_str!("programs/lsp/hover_errors_other.hd"),
        ),
    ]);
    let mut server = opened(&disk, &typing);
    for (line, character) in [(22, 24), (8, 22)] {
        let got = hover(&mut server, line, character).unwrap_or_default();
        assert_eq!(
            parts(&got).0,
            "pub fn split(self, separator: string) -> Split",
            "{line}:{character}"
        );
    }
}

/// `cli.lsp.documents`: a line being typed, `p.` at the end of a
/// line, `let m = p.`, `println(p.` and `p.` before another statement,
/// leaves its function whole for every request: hover, definition and
/// references inside it, and completion at the dot.
#[test]
fn a_half_typed_line_leaves_its_function_to_every_request() {
    let head = include_str!("programs/lsp/half_typed.hd");
    for form in include_str!("programs/lsp/half_typed_forms.hd").split("# ---\n") {
        let text = format!("{head}{form}");
        let disk = Memory::new(&[("src/lib.hd", &text)]);
        let mut server = opened(&disk, &text);
        let split = hover(&mut server, 8, 24).unwrap_or_default();
        assert_eq!(
            parts(&split).0,
            "pub fn split(self, separator: string) -> Split",
            "{form}"
        );
        let to = definition(&mut server, 7, 13).map(|(_, at)| at);
        assert_eq!(to, Some((3, 3)), "{form}");
        assert_eq!(
            references(&mut server, (3, 3), false),
            [("src/lib.hd".to_owned(), 7, 12)],
            "{form}"
        );
        let dot = text.rfind("p.").expect("a dot") + 2;
        let line = u32::try_from(text[..dot].matches('\n').count()).unwrap();
        let character = u32::try_from(dot - text[..dot].rfind('\n').unwrap() - 1).unwrap();
        assert_eq!(
            complete(&text, line, character),
            [("clone".to_owned(), METHOD), ("x".to_owned(), FIELD),],
            "{form}"
        );
    }
}

/// A literal's members are those of the type a method call on it sees
/// (`types.literal.local.method`): the default an open literal takes
/// (`usize`, `i32` for a signed one, `f64`), or the type a use before the
/// `.` decided, each offered exactly as the same type written out.
#[test]
fn a_literals_members_are_those_of_the_type_it_settles_on() {
    let text = include_str!("programs/lsp/literal_probe.hd");
    let labels = |value: &str, before: &str| -> Vec<String> {
        let source = text.replace("VALUE", value).replace("BEFORE", before);
        complete(&source, 3, 14)
            .into_iter()
            .map(|(label, _)| label)
            .collect()
    };
    for (bare, typed, before) in [
        ("3", "usize(3)", "let w = 0"),
        ("+3", "i32(+3)", "let w = 0"),
        ("1.5", "f64(1.5)", "let w = 0"),
        ("3", "u8(3)", "let w: u8 = v"),
    ] {
        let got = labels(bare, before);
        assert!(got.iter().any(|l| l == "to_string"), "{bare}: {got:?}");
        assert_eq!(got, labels(typed, before), "{bare} after {before}");
    }
    assert!(!labels("3", "let w = 0").iter().any(|l| l == "abs"));
    assert!(labels("+3", "let w = 0").iter().any(|l| l == "abs"));
}

/// `completionItem/resolve` gives an item the documentation its hover
/// shows, from the declaration its key names: a field, a method of the
/// module, a std method, another module's item and a private struct. A
/// local has none, and a key from an earlier list resolves nothing.
#[test]
fn a_resolved_completion_item_shows_its_hover() {
    let disk = Memory::new(&[("src/lib.hd", COMPLETE), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, COMPLETE);
    let twice = hover(&mut server, 13, 15).expect("twice");
    let x = hover(&mut server, 8, 14).expect("x");
    assert!(x.contains("Across."), "{x}");
    change(
        &mut server,
        "src/lib.hd",
        &COMPLETE.replace("println(p.twice().to_string())", "println(p.)"),
    );
    let members = offered(&mut server, 13, 14);
    assert_eq!(resolved(&mut server, &members, "twice"), Some(twice));
    assert_eq!(resolved(&mut server, &members, "x"), Some(x));
    change(
        &mut server,
        "src/lib.hd",
        &COMPLETE.replace(
            "println(p.twice().to_string())",
            "println(p.x.abs().to_string())",
        ),
    );
    let abs = hover(&mut server, 13, 19).expect("abs");
    assert!(parts(&abs).0.starts_with("pub fn abs("), "{abs}");
    change(
        &mut server,
        "src/lib.hd",
        &COMPLETE.replace("println(p.twice().to_string())", "println(p.x.)"),
    );
    let methods = offered(&mut server, 13, 16);
    assert_eq!(resolved(&mut server, &methods, "abs"), Some(abs));
    change(
        &mut server,
        "src/lib.hd",
        &COMPLETE.replace("println(p.twice().to_string())", "println(shapes.)"),
    );
    let items = offered(&mut server, 13, 19);
    let area = resolved(&mut server, &items, "area").unwrap_or_default();
    assert_eq!(
        parts(&area),
        ("pub fn area(side: i64) -> i64", "The area of a square.")
    );
    change(
        &mut server,
        "src/lib.hd",
        &COMPLETE.replace("println(p.twice().to_string())", "println()"),
    );
    let scope = offered(&mut server, 13, 12);
    let p = resolved(&mut server, &scope, "P").expect("P");
    assert!(parts(&p).0.starts_with("struct P"), "{p}");
    assert_eq!(resolved(&mut server, &scope, "count"), None);
    // The earlier list's keys are stale once another completion ran.
    assert_eq!(resolved(&mut server, &members, "twice"), None);
}

/// A variant's references: its declaration, a qualified use
/// (`Color.Green(n)`, `Color.Green(2)`) and a contextual one (`.Red` in a
/// pattern and as a value), asked from each of them.
#[test]
fn references_find_a_variants_uses() {
    let text = include_str!("programs/lsp/variants.hd");
    let disk = Memory::new(&[("src/lib.hd", text)]);
    let mut server = opened(&disk, text);
    let at = |places: &[(u32, u32)]| -> Vec<(String, u32, u32)> {
        places
            .iter()
            .map(|&(l, c)| ("src/lib.hd".to_owned(), l, c))
            .collect()
    };
    let red = at(&[(1, 4), (6, 9), (10, 5)]);
    for from in [(1, 4), (6, 9), (10, 5)] {
        assert_eq!(
            references(&mut server, from, true),
            red,
            "Red from {from:?}"
        );
    }
    let green = at(&[(2, 4), (7, 14), (13, 10)]);
    for from in [(2, 4), (7, 14), (13, 10)] {
        assert_eq!(
            references(&mut server, from, true),
            green,
            "Green from {from:?}"
        );
    }
}

/// A variant of another module's enum: written qualified through its
/// module (`shade.Shade.Light`), through the imported enum
/// (`Shade.Dark`) and in context (`.Light`), each found with its
/// declaration. A payload field's label (`r = 1`) is a use of the field,
/// not of its variant. `Option`'s `.Some`, from std, is found at each
/// use.
#[test]
fn references_find_variants_of_another_module_and_of_std() {
    let user = include_str!("programs/lsp/shade_user.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", user),
        ("src/shade.hd", include_str!("programs/lsp/shade.hd")),
    ]);
    let mut server = opened(&disk, user);
    let lib = |l, c| ("src/lib.hd".to_owned(), l, c);
    let shade = |l, c| ("src/shade.hd".to_owned(), l, c);
    let light = [lib(4, 16), lib(8, 9), shade(1, 4)];
    for from in [(4, 16), (8, 9)] {
        assert_eq!(references(&mut server, from, true), light, "{from:?}");
    }
    assert_eq!(
        references(&mut server, (9, 14), true),
        [lib(9, 14), shade(2, 4)]
    );
    let rgb = [lib(10, 9), lib(13, 10), shade(3, 4)];
    for from in [(10, 9), (13, 10)] {
        assert_eq!(references(&mut server, from, true), rgb, "{from:?}");
    }
    assert_eq!(
        references(&mut server, (13, 14), true),
        [lib(13, 14), shade(3, 8)]
    );
    let some = [lib(17, 9), lib(17, 21), lib(18, 18)];
    for from in [(17, 9), (17, 21), (18, 18)] {
        assert_eq!(references(&mut server, from, false), some, "{from:?}");
    }
    // `Option` is built in (`types.option.decl`): no source declares it.
    assert_eq!(references(&mut server, (17, 9), true), some);
}

/// Hover and definition on a variant: a contextual `.Red` as a value and
/// in a pattern, `Color.Green(n)` in a pattern and `Color.Green(2)` as a
/// value each show the variant's line and go to its declaration.
#[test]
fn hover_and_definition_find_a_variant() {
    let text = include_str!("programs/lsp/variants.hd");
    let disk = Memory::new(&[("src/lib.hd", text)]);
    let mut server = opened(&disk, text);
    for (from, line, shown) in [
        ((10, 5), 1, "Red"),
        ((6, 9), 1, "Red"),
        ((7, 14), 2, "Green(i32)"),
        ((13, 10), 2, "Green(i32)"),
    ] {
        let hovered = hover(&mut server, from.0, from.1);
        let hovered = hovered.unwrap_or_else(|| panic!("no hover at {from:?}"));
        assert_eq!(parts(&hovered).0, shown, "{from:?}");
        let (uri, start) = definition(&mut server, from.0, from.1).expect("definition");
        assert_eq!(uri, "file:///p/src/lib.hd", "{from:?}");
        assert_eq!(start, (line, 4), "{from:?}");
    }
}

/// Hover and definition on a variant of another module's enum, written
/// qualified, through the imported enum and in context, and on
/// `Option`'s `.Some`, which is built in: a hover and no source to go to.
#[test]
fn hover_and_definition_find_a_variant_of_another_module_and_of_std() {
    let user = include_str!("programs/lsp/shade_user.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", user),
        ("src/shade.hd", include_str!("programs/lsp/shade.hd")),
    ]);
    let mut server = opened(&disk, user);
    for (from, line, shown) in [
        ((4, 16), 1, "Light"),
        ((8, 9), 1, "Light"),
        ((9, 14), 2, "Dark"),
        ((10, 9), 3, "Rgb(r: i32, g: i32)"),
        ((13, 10), 3, "Rgb(r: i32, g: i32)"),
    ] {
        let hovered = hover(&mut server, from.0, from.1);
        let hovered = hovered.unwrap_or_else(|| panic!("no hover at {from:?}"));
        assert_eq!(parts(&hovered).0, shown, "{from:?}");
        let (uri, start) = definition(&mut server, from.0, from.1).expect("definition");
        assert_eq!(uri, "file:///p/src/shade.hd", "{from:?}");
        assert_eq!(start, (line, 4), "{from:?}");
    }
    for from in [(17, 9), (17, 21), (18, 18)] {
        let shown = hover(&mut server, from.0, from.1).expect("hover");
        assert_eq!(parts(&shown).0, "std.core.Option.Some", "{from:?}");
        assert_eq!(definition(&mut server, from.0, from.1), None, "{from:?}");
    }
}

/// Hover and definition on a variant a sub-pattern tests: in a payload,
/// in each row after the first and in a tuple's elements.
#[test]
fn hover_and_definition_find_a_variant_in_a_sub_pattern() {
    let text = include_str!("programs/lsp/nested_variants.hd");
    let disk = Memory::new(&[("src/lib.hd", text)]);
    let mut server = opened(&disk, text);
    for (from, line, shown) in [
        ((6, 15), 1, "Red"),
        ((7, 20), 2, "Green(i32)"),
        ((8, 15), 2, "Green(i32)"),
        ((13, 10), 1, "Red"),
        ((13, 16), 1, "Red"),
        ((14, 13), 2, "Green(i32)"),
    ] {
        let hovered = hover(&mut server, from.0, from.1);
        let hovered = hovered.unwrap_or_else(|| panic!("no hover at {from:?}"));
        assert_eq!(parts(&hovered).0, shown, "{from:?}");
        let (_, start) = definition(&mut server, from.0, from.1).expect("definition");
        assert_eq!(start, (line, 4), "{from:?}");
    }
    let shown = hover(&mut server, 8, 9).expect("hover");
    assert_eq!(parts(&shown).0, "std.core.Option.Some");
}

#[test]
fn marks_follow_the_declared_name_in_hover_and_completion() {
    let text = include_str!("programs/lsp/marks.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", text),
        (
            "src/shapes.hd",
            include_str!("programs/lsp/marks_shapes.hd"),
        ),
    ]);
    let mut server = opened(&disk, text);
    let tagged = |items: &[Value], label: &str| {
        let item = items.iter().find(|item| item["label"] == label);
        item.expect(label)["tags"] == json!([DEPRECATED])
    };
    let members = offered(&mut server, 15, 18);
    assert!(tagged(&members, "twice"));
    assert!(tagged(&members, "x"));
    assert!(!tagged(&members, "y"));
    let field = resolved(&mut server, &members, "x").expect("field");
    assert!(field.contains("**Deprecated:** read `y`"), "{field}");
    assert_eq!(hover(&mut server, 11, 13), Some(field));
    let method = hover(&mut server, 15, 19).expect("method");
    assert!(method.contains("**Deprecated.**"), "{method}");
    let items = offered(&mut server, 15, 11);
    assert!(tagged(&items, "area"));
    let area = resolved(&mut server, &items, "area").expect("area");
    assert!(area.contains("**Deprecated:** use square"), "{area}");
    assert!(area.contains("The area of a square."), "{area}");
    assert_eq!(hover(&mut server, 15, 12), Some(area));
    let module = hover(&mut server, 15, 6).expect("module");
    assert!(module.contains("**Deprecated:** use geometry"), "{module}");
    let scope = offered(&mut server, 19, 12);
    assert!(tagged(&scope, "old"));
    assert!(tagged(&scope, "shapes"));
    assert!(!tagged(&scope, "Point"));
    assert!(!tagged(&scope, "p"));
    let point = resolved(&mut server, &scope, "Point").expect("Point");
    assert!(
        point.contains("**Experimental:** layout may change"),
        "{point}"
    );
}

/// A stored index of a module's uses follows an edit above them.
#[test]
fn references_follow_an_edit_of_another_open_file() {
    let disk = Memory::new(&[
        ("src/lib.hd", LIB),
        ("src/shapes.hd", SHAPES),
        ("src/area_user.hd", AREA_USER),
    ]);
    let mut server = opened(&disk, LIB);
    open(&mut server, "src/area_user.hd", AREA_USER);
    // The lines of `area_user.hd` with a use of `area`.
    let mut run = |text: &str| -> Vec<u32> {
        change(&mut server, "src/area_user.hd", text);
        let places = references(&mut server, (4, 12), true);
        let edited = places
            .iter()
            .filter(|(file, ..)| file == "src/area_user.hd");
        edited.map(|&(_, line, _)| line).collect()
    };
    assert_eq!(run(AREA_USER), [0, 3, 3]);
    assert_eq!(run(&format!("\n{AREA_USER}")), [1, 4, 4]);
    assert_eq!(run(&AREA_USER.replace(" * area(3)", "")), [0, 3]);
}
