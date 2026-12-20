// hd doc's interactive layer (crates/hd_doc/ui): the committed bundle matches
// its sources and stays within the size budget, and the query language
// matches what HD_DOC.md I3 says (#3317).

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { gzipSync } from "node:zlib";

import { BUDGET_GZIP_BYTES, BUNDLE, bundleText } from "../crates/hd_doc/ui/build.ts";
import { type Candidate, matches, parseQuery } from "../crates/hd_doc/ui/src/query.ts";

import { exampleInput, exampleHash, granted, runnable } from "../crates/hd_doc/ui/src/examples.ts";
import { sessionFromHash } from "../website/playground/src/repl-state.ts";

test("the committed doc bundle is built from its sources", async () => {
  const committed = await readFile(BUNDLE, "utf8");
  assert.equal(
    committed,
    await bundleText(),
    "run: node --experimental-strip-types crates/hd_doc/ui/build.ts",
  );
});

test("the doc bundle stays within its gzipped budget", async () => {
  const size = gzipSync(await readFile(BUNDLE)).length;
  assert.ok(
    size <= BUDGET_GZIP_BYTES,
    `assets/doc.js is ${size} bytes gzipped; the budget is ${BUDGET_GZIP_BYTES}`,
  );
});

// The query language (HD_DOC.md I3), on real std signatures.
const LIST = "List[T]";
const methods: Candidate[] = [
  ["pop", "pub fn pop(&mut self) -> T?"],
  ["remove", "pub fn remove(&mut self, index: usize) -> T"],
  ["find_ref", "pub fn find_ref[F < FnMut(&T) -> bool, 'a](&'a self, mut test: F) -> (&'a T)?"],
  ["index_of", "pub fn index_of(&self, value: &T) -> usize?"],
  ["extend", "pub fn extend[I < Iterable[T]](&mut self, other: I) -> void"],
  ["len", "pub fn len(&self) -> usize"],
  ["fetch", "pub fn! fetch(&self, url: string) -> string"],
].map(([name, sig]) => ({ name: name!, qualified: `List.${name}`, sig, self: LIST }));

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
    "impl[T < Ord] Ord for List[T]",
    "impl Ord for Duration",
    "impl[T < Eq] Eq for List[T]",
    "impl Iterator[T] for ListIter[T, 'a]",
  ].map((header) => ({ name: header, qualified: header, impl: header }));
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
  assert.ok(!matches(parseQuery("fn! read"), { ...fn, sig: "fn! read()", suspending: false }));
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

test("doc layout takes colors, syntax and fonts from the site theme", async () => {
  const css = (path: string) =>
    readFile(new URL("../crates/hd_doc/" + path, import.meta.url), "utf8");
  const layout = (await css("ui/style.css")).replaceAll(/\/\*[\s\S]*?\*\//g, "");
  const theme = (await css("src/assets/theme.css")) + (await css("src/assets/fonts/fonts.css"));
  const tokens = new Set(Array.from(theme.matchAll(/(--[\w-]+)\s*:/g), (match) => match[1]));
  for (const [, name] of layout.matchAll(/(--[\w-]+)\s*:/g)) {
    assert.ok(name === "--header" || name === "--toolbar", `local doc token ${name}`);
  }
  for (const [, name] of layout.matchAll(/var\((--[\w-]+)/g)) {
    assert.ok(
      tokens.has(name) || name === "--header" || name === "--toolbar",
      `missing token ${name}`,
    );
  }
  assert.doesNotMatch(layout, /#[\da-f]{3,8}\b|(?:rgb|hsl|light-dark)\(|@font-face|color-scheme:/i);
});

test("Run needs a known browser grant and preserves a complete input", async () => {
  const source = "use std.cmp.min\n\nassert_equal(min(3, 5), 3)";
  const input = "use std.testing.assert_equal\n" + source;
  const example = { source, repl: { input, capabilities: [] } };
  const hash = await exampleHash(example);
  assert.ok(hash);
  const session = await sessionFromHash(hash);
  assert.deepEqual(session?.inputs, [[1, input]]);
  assert.deepEqual(session?.files, {});
  assert.equal(runnable({ source }), false);
  assert.ok(granted(["Console", "Clock", "Random", "Args"]));
  for (const keys of [undefined, null, "Console", ["FsWrite"], ["Console", "Future"], ["Http"]]) {
    assert.equal(granted(keys), false);
  }
  assert.equal(
    await exampleHash({ source, repl: { input, capabilities: ["FsWrite"] } }),
    undefined,
  );
});

test("a compact example restores the header, indentation and blank lines", () => {
  const source = "use std.cmp.min\n\nassert_equal(min(3, 5), 3)";
  const input = exampleInput({ source, repl: { input: 1, capabilities: [] } });
  assert.equal(
    input,
    "use std.testing.{assert, assert_equal}\nuse std.cmp.min\nif true:\n\n    assert_equal(min(3, 5), 3)\n",
  );
  for (const split of [-1, 0.5, 3]) {
    assert.equal(runnable({ source, repl: { input: split, capabilities: [] } }), false);
  }
});
