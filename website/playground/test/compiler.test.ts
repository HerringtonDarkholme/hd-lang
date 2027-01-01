// The playground's compiler through its own host and wire modules: each goal
// over real files, its refusals, and how its memory grows.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { ensureCompiler } from "../../../host/web-build.ts";
import { readCompiler } from "../../src/std-assets.ts";
import { startCompiler } from "../src/compiler-host.ts";
import {
  GOAL,
  OUTCOME,
  STATUS,
  encodePosition,
  encodeReplInput,
  encodeReplOutcome,
  encodeReplRebuildInput,
  encodeReplStart,
  encodeRequest,
  encodeResolve,
  programBytes,
  type Compiled,
  type Compiler,
} from "../src/compiler-wire.ts";

ensureCompiler();
const { module: bytes, std } = readCompiler();
const module = new WebAssembly.Module(bytes);
const started = (): Compiler => startCompiler(module, std);
/** The compiler of the tests that do not ask what is there already. */
const shared = started();

const root = join(import.meta.dirname, "../../..");
const example = (path: string) => readFileSync(join(root, "examples", path), "utf8");
const input = (name: string) =>
  readFileSync(join(import.meta.dirname, "fixtures/compiler", name), "utf8");

const MAIN = "src/main.hd";
const one = (text: string, goal: number) => encodeRequest({ [MAIN]: text }, MAIN, goal);
const isModule = (wasm: Uint8Array) =>
  assert.deepEqual([...wasm.subarray(0, 4)], [0, 0x61, 0x73, 0x6d]);
const ok = (answer: Compiled): Compiled => {
  assert.equal(answer.status, STATUS.ok, JSON.stringify(answer.json));
  return answer;
};
const codes = (answer: Compiled) => (answer.json.diagnostics ?? []).map(({ code }) => code);

test("an example, a package and a script run to one module each", () => {
  isModule(ok(shared.compile(one(example("contracts.hd"), GOAL.run))).wasm);
  const paths = [MAIN, "src/models/mod.hd", "src/models/user.hd"];
  const files = Object.fromEntries(paths.map((path) => [path, example(`package/${path}`)]));
  isModule(ok(shared.compile(encodeRequest(files, MAIN, GOAL.run))).wasm);
  isModule(ok(shared.compile(one("println(42)\n", GOAL.run))).wasm);
});

test("a broken file reports what `hd check` reports, with the end of each place", () => {
  const broken = shared.compile(
    encodeRequest({ "broken.hd": input("broken.hd") }, "broken.hd", GOAL.check),
  );
  assert.equal(broken.status, STATUS.errors);
  assert.equal(broken.wasm.length, 0);
  const found = broken.json.diagnostics!.map(({ path, code, line, column }) => [
    path,
    code,
    line,
    column,
  ]);
  assert.deepEqual(found, [
    ["broken.hd", "type-mismatch", 6, 5],
    ["broken.hd", "unknown-name", 9, 13],
  ]);
  const { endLine, endColumn } = broken.json.diagnostics![1]!;
  assert.deepEqual([endLine, endColumn], [9, 17]);
});

test("a tests block lists its cases", () => {
  const text = readFileSync(join(import.meta.dirname, "fixtures/testing-report.hd"), "utf8");
  const built = ok(shared.compile(one(text, GOAL.test)));
  isModule(built.wasm);
  assert.deepEqual(
    built.json.tests!.map(({ name, kind }) => [name, kind]),
    [
      ["lowers and joins words", "it"],
      ["keeps one word", "it_each"],
      ["renders a title", "it"],
      ["an empty list has no first item", "it"],
    ],
  );
});

// As `hd test` builds them (`module.test.integration.program`): the unit-test
// program leaves them out, and the cases come in file and line order.
test("each file directly under tests/ is a program of its own", () => {
  const lib =
    'pub fn add(a: i32, b: i32) -> i32:\n    a + b\n\ntests:\n    it("adds"):\n        pass\n';
  const it =
    'use pkg.{add}\nuse std.testing.assert_equal\n\nit("sums"):\n    assert_equal(add(1, 2), 3, reason="sum")\n';
  const files = { "src/lib.hd": lib, "tests/b.hd": it, "tests/a.hd": it };
  const built = ok(shared.compile(encodeRequest(files, "src/lib.hd", GOAL.test)));
  assert.deepEqual(
    built.json.programs!.map(({ file }) => file),
    [null, "tests/a.hd", "tests/b.hd"],
  );
  const programs = programBytes(built);
  programs.forEach(isModule);
  assert.equal(
    programs.reduce((sum, { length }) => sum + length, 0),
    built.wasm.length,
  );
  assert.deepEqual(
    built.json.tests!.map(({ program, name, file }) => [program, name, file]),
    [
      [0, "adds", "src/lib.hd"],
      [1, "sums", "tests/a.hd"],
      [2, "sums", "tests/b.hd"],
    ],
  );
});

test("an edit of one body checks its module alone", () => {
  const compiler = started();
  const text = example("contracts.hd");
  const edited = input("contracts_body_edit.hd");
  const lines = text.split("\n");
  const changed = edited.split("\n").filter((line, at) => line !== lines[at]);
  assert.equal(changed.length, 1, "the fixture changes one line of a body");
  const cold = ok(compiler.compile(one(text, GOAL.run)));
  assert.ok(cold.checked.length > 1, "std is checked first");
  const warm = ok(compiler.compile(one(edited, GOAL.run)));
  isModule(warm.wasm);
  assert.deepEqual(warm.checked, ["playground.main"]);
});

test("a parse answers only what the parser reports, and checks nothing", () => {
  const compiler = started();
  const unclosed = compiler.compile(one(input("unclosed.hd"), GOAL.parse));
  assert.equal(unclosed.status, STATUS.errors);
  assert.ok(codes(unclosed).includes("unclosed-delimiter"));
  assert.deepEqual(unclosed.checked, []);
  assert.deepEqual(compiler.compile(one(input("unclosed.hd"), GOAL.check)).json, unclosed.json);
  const unknown = input("unknown_name.hd");
  assert.equal(compiler.compile(one(unknown, GOAL.check)).status, STATUS.errors);
  assert.deepEqual(ok(compiler.compile(one(unknown, GOAL.parse))).json, { diagnostics: [] });
  const absent = compiler.compile(encodeRequest({ "a.hd": "" }, "b.hd", GOAL.parse));
  assert.equal(absent.status, STATUS.malformed);
});

test("the property engine builds once the compiler has done other work too", () => {
  isModule(shared.engine());
});

const at = (files: Record<string, string>, file: string, line: number, character: number) =>
  ok(shared.compile(encodePosition(GOAL.hover, files, file, { line, character }))).json.hover;

test("a hover reads the files as given, not as last shown", () => {
  const main = input("lsp_hover.hd");
  const shown = at({ [MAIN]: main }, MAIN, 5, 12);
  assert.match(shown ?? "", /^```hd\nfn area\(side: i64\) -> i64[^]*The area of a square\./);
  assert.equal(at({ [MAIN]: main }, MAIN, 3, 0), null);
  const renamed = at({ [MAIN]: main.replaceAll("area", "surface") }, MAIN, 5, 12);
  assert.match(renamed ?? "", /fn surface\(side: i64\) -> i64/);

  const files = { "src/lib.hd": input("lsp_lib.hd"), "src/shapes.hd": input("lsp_shapes.hd") };
  assert.match(at(files, "src/lib.hd", 4, 12) ?? "", /The area of a square\./);
  at(files, "src/shapes.hd", 1, 8);
  const shapes = files["src/shapes.hd"].replace("The area of a square.", "Side times side.");
  assert.match(
    at({ ...files, "src/shapes.hd": shapes }, "src/lib.hd", 4, 12) ?? "",
    /Side times side\./,
  );
});

test("a completion offers a receiver's members, and an item resolves to its text", () => {
  const members = ok(
    shared.compile(
      encodePosition(GOAL.complete, { [MAIN]: input("lsp_member.hd") }, MAIN, {
        line: 10,
        character: 14,
      }),
    ),
  );
  // A struct of `Copy` members has `clone` (`ref.clone.auto`).
  assert.deepEqual(members.json, {
    completion: [
      { label: "clone", kind: "method", detail: null, key: [1, 0] },
      { label: "twice", kind: "method", detail: null, key: [1, 1] },
      { label: "x", kind: "field", detail: "i64", key: [1, 2] },
    ],
  });
  const request = encodePosition(GOAL.complete, { [MAIN]: input("lsp_hover.hd") }, MAIN, {
    line: 5,
    character: 14,
  });
  const area = ok(shared.compile(request)).json.completion!.find(({ label }) => label === "area")!;
  assert.deepEqual(ok(shared.compile(encodeResolve(area.key!))).json, {
    documentation: "```hd\nfn area(side: i64) -> i64\n```\n\nThe area of a square.",
  });
  assert.deepEqual(shared.compile(encodeResolve([0, 0])).json, { documentation: null });
  for (const cut of [encodeResolve(area.key!.slice(0, 1)), request.slice(0, -1)]) {
    assert.equal(shared.compile(cut).status, STATUS.malformed);
  }
});

// The REPL: each input's module imports those of the inputs before it.

/** A compiler with a session over `files`. */
const session = (files: Record<string, string> = {}): Compiler => {
  const compiler = started();
  const start = ok(compiler.compile(encodeReplStart(files)));
  assert.deepEqual(start.json, { diagnostics: [], input: 0 });
  assert.equal(start.wasm.length, 0);
  return compiler;
};
const outcome = (compiler: Compiler, number: number, value: number) =>
  ok(compiler.compile(encodeReplOutcome(number, value)));
/** Builds `text` as the next input and says how it ended. */
const ran = (compiler: Compiler, text: string, value: number = OUTCOME.joined): Compiled => {
  const built = ok(compiler.compile(encodeReplInput(text)));
  isModule(built.wasm);
  outcome(compiler, built.json.input!, value);
  return built;
};
const refused = (compiler: Compiler, text: string): Compiled => {
  const answer = compiler.compile(encodeReplInput(text));
  assert.equal(answer.status, STATUS.errors, text);
  assert.equal(answer.wasm.length, 0);
  return answer;
};
const exportsOf = ({ wasm }: Compiled) =>
  WebAssembly.Module.exports(new WebAssembly.Module(wasm)).map(({ name }) => name);
/** The modules of the session that a program imports. */
const imported = ({ wasm }: Compiled) => [
  ...new Set(
    WebAssembly.Module.imports(new WebAssembly.Module(wasm))
      .map(({ module: name }) => name)
      .filter((name) => name.startsWith("hd:session:")),
  ),
];

// A literal's type stays open across its statements
// (`types.literal.local.class.open`), as an example's Run button builds it (#3331).
test("an example of the documentation builds as one input", () => {
  for (const text of input("repl_inputs.txt").split("---\n")) {
    assert.equal(shared.compile(encodeReplStart({})).status, STATUS.ok);
    ran(shared, text);
  }
});

// `cli.repl.redeclare.binding`.
test("a session gives one module for each input", () => {
  const compiler = session();
  const rate = ran(compiler, "rate := +3\n");
  assert.ok(exportsOf(rate).includes("hd.reset"));
  ran(compiler, "fn price(n: i32) -> i32: n * rate\n");
  ran(compiler, "fn total() -> i32: price(+2)\n");
  const call = ran(compiler, "total()\n");
  assert.equal(call.json.input, 4);
  const starts = exportsOf(call).filter((name) => /^hd\.(?:init|poll)\./.test(name));
  assert.deepEqual(starts.toSorted(), ["hd.init.4", "hd.poll.4"]);
  assert.ok(imported(call).length > 0);
  const again = refused(compiler, "fn price(n: i32) -> i32: n * rate + 1\n");
  const { path, code } = again.json.diagnostics![0]!;
  assert.deepEqual([path, code], ["repl#5", "duplicate-binding"]);
  // A `let` binding is assigned, not declared again.
  ran(compiler, "let count = +1\n");
  ran(compiler, "count = count + 1\n");
});

// `cli.repl.panic.binding`.
test("an input that panicked, did not run or did not build leaves no name", () => {
  const compiler = session();
  ran(compiler, "x := 1\n", OUTCOME.failed);
  assert.ok(codes(refused(compiler, "x + 1\n")).includes("unknown-name"));
  const second = ran(compiler, "x := 2\n");
  assert.equal(second.json.input, 3);
  // The code of the one that failed stays in the module that has it.
  assert.ok(!exportsOf(second).includes("hd.init.1"));
  assert.deepEqual(imported(second), ["hd:session:0"]);
  ran(compiler, "z := 3\n", OUTCOME.dropped);
  refused(compiler, "y := missing\n");
  assert.ok(!exportsOf(ran(compiler, "y := x\nz := 4\n")).includes("hd.init.4"));
});

test("a dropped input's module is none that later ones import", () => {
  const compiler = session();
  ran(compiler, "let count = +1\n");
  ran(compiler, "ghost := count + 10\n", OUTCOME.dropped);
  assert.deepEqual(imported(ran(compiler, "count = count + 1\ncount\n")), ["hd:session:0"]);
  assert.ok(codes(refused(compiler, "ghost\n")).includes("unknown-name"));
});

test("a rebuild makes one module that the next input imports", () => {
  const compiler = session();
  ok(compiler.compile(encodeReplRebuildInput("let count = +1\n", 1)));
  outcome(compiler, 1, OUTCOME.joined);
  const two = ok(compiler.compile(encodeReplRebuildInput("count = count + 1\n", 2)));
  for (const name of ["hd.init.1", "hd.init.2"]) {
    assert.ok(exportsOf(two).includes(name), name);
  }
  assert.deepEqual(imported(two), []);
  outcome(compiler, 2, OUTCOME.joined);
  assert.deepEqual(imported(ran(compiler, "count\n")), ["hd:session:0"]);
});

// `cli.repl.package.lib`: the session is code inside `src/lib.hd`.
test("a broken file of the package stops only the inputs that reach it", () => {
  const files = {
    "src/lib.hd": 'fn secret() -> i32: "seven"\n',
    [MAIN]: "pub fn main() -> void $ Console:\n    println(missing)\n",
    "src/junk.hd": "fn (\n",
  };
  const broken = session(files);
  ran(broken, "1 + 2\n");
  ran(broken, "n := +3\n");
  const named = refused(broken, "n + secret()\n");
  assert.deepEqual([...new Set(named.json.diagnostics!.map(({ path }) => path))], ["src/lib.hd"]);
  const fixed = session({ ...files, "src/lib.hd": "fn secret() -> i32: +7\n" });
  ran(fixed, "n := +3\n");
  ran(fixed, "n + secret()\n");
});

test("a request out of turn is refused, and says why", () => {
  const compiler = started();
  const wrong = (request: Uint8Array, why?: string) => {
    const { status, json } = compiler.compile(request);
    assert.equal(status, STATUS.malformed, JSON.stringify(json));
    if (why !== undefined) {
      assert.deepEqual(json, { error: why });
    }
  };
  wrong(Uint8Array.of(1), "request ends early");
  wrong(encodeReplInput("1\n"), "no REPL session: start one first");
  wrong(encodeReplOutcome(0, OUTCOME.joined));
  ok(compiler.compile(encodeReplStart({})));
  assert.deepEqual(ok(compiler.compile(encodeReplInput("x := 20\n"))).json, {
    diagnostics: [],
    input: 1,
  });
  wrong(encodeReplInput("2\n"), "input 1 has no outcome yet");
  wrong(encodeReplOutcome(2, OUTCOME.joined));
  assert.deepEqual(outcome(compiler, 1, OUTCOME.dropped).json, {
    diagnostics: [],
    input: 1,
    outcome: "dropped",
  });
  // An outcome is taken once.
  wrong(encodeReplOutcome(1, OUTCOME.joined));
  const seven = compiler.compile(encodeReplInput("y\n", 7));
  assert.deepEqual([seven.status, seven.json.input], [STATUS.errors, 7]);
  wrong(encodeReplStart({ "repl#1": "x := 1\n" }));
});

// What a run puts aside goes when it ends, and the entries of the same four
// texts are there already, so the memory of the first ones serves all.
test("a hundred edits take no more memory than the first ten", () => {
  const compiler = started();
  let after = 0;
  for (let edit = 1; edit <= 100; edit++) {
    const files = {
      [MAIN]: `use pkg.helper.val\n\npub fn main() -> void:\n    _ := val() + ${edit % 4}\n`,
      "src/helper.hd": `pub fn val() -> i32:\n    ${10 + (edit % 4)}\n`,
    };
    ok(compiler.compile(encodeRequest(files, MAIN, GOAL.run)));
    after = edit === 10 ? compiler.memoryBytes() : after;
  }
  assert.equal(compiler.memoryBytes(), after);
});

test("a REPL grows with the inputs that it keeps, not with those it drops", () => {
  const compiler = session();
  ran(compiler, "k := +1\n");
  // The heap's free lists settle within the first inputs.
  let settled = 0;
  for (let number = 1; number <= 100; number++) {
    ran(compiler, `k + ${number % 3}\n`, OUTCOME.dropped);
    settled = number === 20 ? compiler.memoryBytes() : settled;
  }
  assert.equal(compiler.memoryBytes(), settled);
});
