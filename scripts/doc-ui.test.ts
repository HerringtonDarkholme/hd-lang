// hd doc's interactive layer (crates/hd_command/doc-ui): the committed bundle matches
// its sources and stays within the size budget, and the query language
// matches what crates/hd_command/doc-ui/DESIGN.md I3 says (#3317).

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { gzipSync } from "node:zlib";

import { BUDGET_GZIP_BYTES, BUNDLE, bundleText } from "../crates/hd_command/doc-ui/build.ts";
import { type Candidate, matches, parseQuery } from "../crates/hd_command/doc-ui/src/query.ts";

import { exampleInput, granted, runnable } from "../crates/hd_command/doc-ui/src/examples.ts";

test("the committed doc bundle is built from its sources", async () => {
  const committed = await readFile(BUNDLE, "utf8");
  assert.equal(
    committed,
    await bundleText(),
    "run: node --experimental-strip-types crates/hd_command/doc-ui/build.ts",
  );
});

test("the doc bundle stays within its gzipped budget", async () => {
  const size = gzipSync(await readFile(BUNDLE)).length;
  assert.ok(
    size <= BUDGET_GZIP_BYTES,
    `assets/doc.js is ${size} bytes gzipped; the budget is ${BUDGET_GZIP_BYTES}`,
  );
});

// The query language (crates/hd_command/doc-ui/DESIGN.md I3), on real std signatures.
const list = "std.collections.List[T]";
const signatures: Omit<Candidate, "qualified">[] = [
  { name: "pop", inputs: ["&mut " + list], output: "T?" },
  { name: "remove", inputs: ["&mut " + list, "usize"], output: "T" },
  {
    name: "find_ref",
    inputs: ["&'a " + list, "F"],
    output: "(&'a T)?",
    params: { F: "std.ops.FnMut(&T) -> bool" },
  },
  { name: "index_of", inputs: ["&" + list, "&T"], output: "usize?" },
  {
    name: "extend",
    inputs: ["&mut " + list, "I"],
    output: "void",
    params: { I: "std.iter.Iterable[T]" },
  },
  { name: "len", inputs: ["&" + list], output: "usize" },
  { name: "fetch", inputs: ["&" + list, "string"], output: "string", suspending: true },
];
const methods: Candidate[] = signatures.map((method) => ({
  ...method,
  qualified: "std.collections.List." + method.name,
}));

function hits(text: string): string[] {
  const query = parseQuery(text);
  return methods.filter((method) => matches(query, method)).map((method) => method.name);
}

test("a plain query matches names", () => {
  assert.deepEqual(hits("re"), ["remove", "find_ref"]);
  assert.deepEqual(parseQuery("  "), { kind: "empty" });
});

test("a type query keeps one binding per variable, and the receiver fixes the owner's", () => {
  assert.deepEqual(hits("List[T] -> T?"), ["pop"]);
  assert.deepEqual(hits("List[T] -> (&T)?"), ["find_ref"]);
  assert.deepEqual(hits("List[string] -> string?"), []);
  assert.deepEqual(hits("-> usize"), ["len"]);
});

test("a bounded generic matches only through its bounds", () => {
  assert.deepEqual(hits("Iterable[T] -> void"), ["extend"]);
  assert.deepEqual(hits("Iterable -> void"), ["extend"]);
  assert.deepEqual(hits("Iterable[string] -> void"), []);
});

test("an input without a reference matches through one, and a bare name ignores arguments", () => {
  assert.deepEqual(hits("&T -> usize?"), ["index_of"]);
  assert.deepEqual(hits("List -> usize"), ["len"]);
});

test("fn! keeps suspending functions only", () => {
  assert.deepEqual(hits("fn!"), ["fetch"]);
  assert.deepEqual(hits("fn! string -> string"), ["fetch"]);
});

test("impl queries match the implemented trait", () => {
  const impls: Candidate[] = [
    "std.cmp.Ord",
    "std.cmp.Ord",
    "std.cmp.Eq",
    "std.iter.Iterator[T]",
  ].map((trait) => ({ name: trait, qualified: trait, trait }));
  const found = (text: string): number =>
    impls.filter((impl) => matches(parseQuery(text), impl)).length;
  assert.equal(found("impl Ord"), 2);
  assert.equal(found("impl Iterator"), 1);
  assert.equal(found("impl Iterator[T]"), 1);
});

test("resolved callable facts take precedence over display syntax", () => {
  const fn = {
    name: "read",
    qualified: "pkg.read",
    sig: "fn read(x: Alias) -> Alias",
    inputs: ["string"],
    output: "bool",
    suspending: true,
  };
  assert.ok(matches(parseQuery("string -> bool"), fn));
  assert.ok(!matches(parseQuery("Alias -> Alias"), fn));
  assert.ok(matches(parseQuery("fn! read"), fn));
  assert.ok(!matches(parseQuery("fn! read"), { ...fn, suspending: false }));
});

test("impl search respects the resolved trait even when the header uses an alias", () => {
  const item = {
    name: "Item",
    qualified: "pkg.Item",
    impl: "impl Alias for Item",
    trait: "pkg.Ord",
  };
  assert.ok(matches(parseQuery("impl Ord"), item));
  assert.ok(matches(parseQuery("impl pkg.Ord"), item));
  assert.ok(!matches(parseQuery("impl other.Ord"), item));
});

test("qualification, quoted names, repeated identities and incomplete queries", () => {
  const item = { name: "read", qualified: "pkg.read", inputs: ["a.List[a.Key]"], output: "b.Key?" };
  assert.ok(matches(parseQuery("List[Key] -> Key?"), item));
  assert.ok(!matches(parseQuery("List[T] -> T?"), item));
  assert.ok(!matches(parseQuery("b.List ->"), item));
  assert.ok(matches(parseQuery("a.List -> b.Key?"), item));
  assert.ok(!matches(parseQuery("-> `T`?"), item));
  assert.ok(!matches(parseQuery("-> N?", ["N"]), item));
  assert.deepEqual(hits("&mut collections.List[T] -> T?"), ["pop"]);
  assert.deepEqual(hits("&List[T] -> T?"), []);
  assert.deepEqual(hits("-> List[T]"), []);
  assert.deepEqual(hits("std.collections.List.pop"), ["pop"]);
  assert.deepEqual(hits("fn! -> string"), ["fetch"]);
  assert.ok(
    matches(parseQuery("string -> string"), {
      ...item,
      inputs: ["A"],
      output: "A",
      params: { A: null },
    }),
  );
  assert.ok(
    !matches(parseQuery("string -> bool"), {
      ...item,
      inputs: ["A"],
      output: "A",
      params: { A: null },
    }),
  );
  for (const partial of [
    "->",
    "impl ",
    "List[",
    "List[T ->",
    "-> (T]",
    "-> A[B,]",
    "-> X ->",
    "List -",
    "-> " + "&".repeat(50000),
  ]) {
    assert.equal(parseQuery(partial).kind, "incomplete", partial);
  }
});

test("structural paths use whole segments and show both qualified owners", () => {
  const rows = ["a.Map", "b.Map", "a.HashMap"].map((path) => ({
    name: "get",
    qualified: path + ".get",
    inputs: [path],
    output: "i32",
  }));
  const paths = (text: string) =>
    rows.filter((row) => matches(parseQuery(text), row)).map((row) => row.qualified);
  assert.deepEqual(paths("Map ->"), ["a.Map.get", "b.Map.get"]);
  assert.deepEqual(paths("a.Map ->"), ["a.Map.get"]);
  assert.deepEqual(paths("Map -> `T`"), []);
  assert.deepEqual(paths("Map -> T"), ["a.Map.get", "b.Map.get"]);
});

test("a known type wins over a variable and a literal bypasses variable binding", () => {
  const read = { name: "read", qualified: "pkg.read", inputs: ["i32"], output: "i32" };
  assert.ok(matches(parseQuery("fn(T) -> T"), read));
  assert.ok(!matches(parseQuery("fn(T) -> T"), { ...read, output: "string" }));
  assert.ok(matches(parseQuery("-> N"), read));
  assert.ok(!matches(parseQuery("-> N", ["N"]), read));
  assert.ok(matches(parseQuery("-> `N`"), { ...read, output: "pkg.N" }));
  assert.ok(matches(parseQuery("-> N", ["N"]), { ...read, output: "pkg.N" }));
});

test("doc layout takes colors, syntax and fonts from the site theme", async () => {
  const css = (path: string) =>
    readFile(new URL("../crates/hd_command/doc-ui/" + path, import.meta.url), "utf8");
  const layout = (await css("style.css")).replaceAll(/\/\*[\s\S]*?\*\//g, "");
  const theme = (await css("static/theme.css")) + (await css("static/fonts/fonts.css"));
  const tokens = new Set(Array.from(theme.matchAll(/(--[\w-]+)\s*:/g), (match) => match[1]));
  // The layout's own lengths and motion; every color, syntax color and font
  // is the theme's.
  const local = new Set([
    "--header",
    "--toolbar",
    "--main-end",
    // Full and dedented source widths come from the example renderer.
    "--i",
    "--short",
    "--indent",
    "--motion-quick",
    "--motion",
    "--motion-move",
    "--ease",
  ]);
  for (const [, name] of layout.matchAll(/(--[\w-]+)\s*:/g)) {
    assert.ok(local.has(name), `local doc token ${name}`);
  }
  for (const [, name] of layout.matchAll(/var\((--[\w-]+)/g)) {
    assert.ok(tokens.has(name) || local.has(name), `missing token ${name}`);
  }
  assert.doesNotMatch(layout, /#[\da-f]{3,8}\b|(?:rgb|hsl|light-dark)\(|@font-face|color-scheme:/i);
});

test("Run needs a known browser grant and rebuilds the input from the shown lines", () => {
  const source = "use std.cmp.min\n\nassert_equal(min(3, 5), 3)";
  const input: (string | [number, number, number])[] = [
    "use std.testing.assert_equal",
    [0, 2, 0],
    "fn example!():",
    [2, 3, 4],
    "example!()",
  ];
  const example = { source, repl: { input, capabilities: [] } };
  assert.equal(
    exampleInput(example),
    "use std.testing.assert_equal\nuse std.cmp.min\n\nfn example!():\n    assert_equal(min(3, 5), 3)\nexample!()",
  );
  assert.ok(runnable(example));
  assert.equal(runnable({ source }), false);
  assert.ok(granted(["Console", "Clock", "Random", "Args"]));
  for (const keys of [undefined, null, "Console", ["FsWrite"], ["Console", "Future"], ["Http"]]) {
    assert.equal(granted(keys), false);
  }
  assert.equal(runnable({ source, repl: { input, capabilities: ["FsWrite"] } }), false);
});

test("Run keeps a padded body's blank lines empty and follows moved lines", () => {
  const source = "x := 1\n\nassert(x == 1)\nfn one() -> i32: 1";
  const repl = { capabilities: [] };
  const input: (string | [number, number, number])[] = [
    [3, 4, 0],
    "fn example!():",
    [0, 3, 4],
    "example!()",
  ];
  assert.equal(
    exampleInput({ source, repl: { ...repl, input } }),
    "fn one() -> i32: 1\nfn example!():\n    x := 1\n\n    assert(x == 1)\nexample!()",
  );
  assert.equal(exampleInput({ source, repl }), "");
});
