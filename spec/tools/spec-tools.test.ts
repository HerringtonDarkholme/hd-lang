import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";

import { knownCodes } from "./spec-prose.ts";
import { loadCorpus, REPO_ROOT, SPEC_ROOT } from "./spec-corpus.ts";
import { compilerPasses, coverage, coverageReport } from "./spec-coverage.ts";
import { type Citation, type RefIndex, ruleHistory } from "./spec-hd-index.ts";
import { failures, rewrite, rewriteSummary } from "./spec-rewrite.ts";
import { run } from "./spec.ts";

/** Whether this checkout's history holds `rev`; a shallow clone may not. */
function hasCommit(rev: string): boolean {
  try {
    execFileSync("git", ["-C", REPO_ROOT, "cat-file", "-e", `${rev}^{commit}`], {
      stdio: "ignore",
    });
    return true;
  } catch {
    return false;
  }
}

// A miniature specification: one language chapter, one stdlib chapter, and
// the README tables the tools read.
const README = `# Spec

### Diagnostics

| Severity | Stable diagnostic codes |
| --- | --- |
| Error | \`bad-thing\`, \`never-named\`, \`syntax-error\` |
`;

const LEXICAL = `# Lexical Structure

## Widgets

1. r[lex.widget.one] A widget must be blue. Error: \`bad-thing\`.
2. r[lex.widget.two] A widget may be round and must sit on the left of the gadget line.
3. r[lex.widget.three] This sentence has far too many words because it keeps going on and on and on, well past the twenty-five word target that the style guide sets for every sentence.

\`\`\`text
widget
\`\`\`

## Gadgets

1. r[lex.gadget.one] A widget may be round and must sit on the left of the gadget line.
2. r[lex.gadget.two] A gadget is bad. Error: \`unlisted-code\`.
`;

const STD_ITER = `# std.iter

## Adapters

1. r[std-iter.map.lazy] \`map\` is lazy.

\`\`\`text
xs.map(f)
\`\`\`
`;

test("the remaining spec CLI reports usage errors", () => {
  assert.throws(() => run(["nope"]), /unknown command/);
});

// A rewrite of LEXICAL: one rule retired, one added, one reworded, a code
// dropped, one example moved to the stdlib chapter, and one lost.
const LEXICAL_AFTER = `# Lexical Structure

## Widgets

1. r[lex.widget.one] A widget must be blue.
2. r[lex.widget.two] A widget may be round and must sit on the right of the gadget line.
3. r[lex.widget.four] A widget has four corners.

\`\`\`text
widget
\`\`\`

## Gadgets

1. r[lex.gadget.one] A widget may be round and must sit on the left of the gadget line.
2. r[lex.gadget.two] A gadget is bad. Error: \`unlisted-code\`.

\`\`\`text
gadget
\`\`\`
`;

const LEXICAL_BASE = `${LEXICAL}
\`\`\`text
gadget
\`\`\`

\`\`\`text
moved to iter
\`\`\`

\`\`\`text
dropped for good
\`\`\`
`;

const STD_ITER_AFTER = `${STD_ITER}
\`\`\`text
moved to iter
\`\`\`
`;

async function withSpecs(
  files: Record<string, string>,
  run: (spec: string) => Promise<void> | void,
): Promise<void> {
  const root = await mkdtemp(join(tmpdir(), "hd-spec-tools-"));
  try {
    const spec = join(root, "spec");
    await mkdir(join(spec, "std"), { recursive: true });
    await mkdir(join(spec, "lang"), { recursive: true });
    for (const [name, text] of Object.entries(files)) {
      await writeFile(join(spec, name), text);
    }
    await run(spec);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

function assertRewrite(baseSpec: string, headSpec: string): void {
  const result = rewrite({
    base: loadCorpus(baseSpec),
    head: loadCorpus(headSpec),
    baseLabel: "base",
    headLabel: "head",
    earlierIds: new Set(["lex.widget.four"]),
  });
  assert.deepEqual(result.tiers.language, {
    before: 5,
    after: 5,
    delta: 0,
  });
  assert.deepEqual(result.retired, [
    { id: "lex.widget.three", chapter: "lang/01-lexical-structure.md" },
  ]);
  assert.deepEqual(
    result.added.map((entry) => entry.id),
    ["lex.widget.four"],
  );
  assert.deepEqual(result.revived, ["lex.widget.four"]);
  assert.deepEqual(
    result.changed.map((entry) => entry.id),
    ["lex.widget.one", "lex.widget.two"],
  );
  assert.deepEqual(result.lostCodes, ["bad-thing"]);
  assert.equal(result.examples.statuses.unchanged, 3, "widget, gadget, and xs.map(f)");
  assert.equal(result.examples.statuses.moved, 1);
  assert.deepEqual(
    result.examples.lost.map((entry) => [entry.chapter, entry.index, entry.missing]),
    [["lang/01-lexical-structure.md", 4, ["dropped for good"]]],
  );
  assert.deepEqual(failures(result, ["lost-codes", "lost-examples", "reused-ids"]), [
    "lost-codes",
    "lost-examples",
    "reused-ids",
  ]);
  assert.match(
    rewriteSummary(result),
    /^rules: language 5 -> 5 \(0\), stdlib 1 -> 1 \(0\), cli 0 -> 0 \(0\); IDs: 1 retired, 1 added, 0 moved, 2 changed text, 1 reused; codes: 1 lost/,
  );
}

test("rewrite reports counts, IDs, codes, and examples between two versions", async () => {
  const shared = { "README.md": README, "std/README.md": "# Std\n" };
  await withSpecs(
    {
      ...shared,
      "lang/01-lexical-structure.md": LEXICAL_BASE,
      "std/iter.md": STD_ITER,
    },
    async (baseSpec) =>
      withSpecs(
        {
          ...shared,
          "lang/01-lexical-structure.md": LEXICAL_AFTER,
          "std/iter.md": STD_ITER_AFTER,
        },
        (headSpec) => assertRewrite(baseSpec, headSpec),
      ),
  );
});

test("rewrite reads batch 34 from git history", { skip: !hasCommit("42090f42") }, () => {
  const { status, stdout } = run([
    "rewrite",
    "42090f42",
    "5125d42b",
    "--fail-on",
    "lost-codes,reused-ids",
  ]);
  assert.equal(status, 0);
  assert.match(stdout, /Language tier: 3,614 -> 3,624 \(\+10\)/);
  assert.match(
    stdout,
    /Retired IDs \(2\): `fn\.vararg\.collect\.tuple`, `fn\.vararg\.collect\.tuple\.rest`/,
  );
  assert.match(stdout, /Added IDs \(12\): /);
  assert.match(stdout, /lost: lang\/02-grammar\.md example \d+/);
  const failing = run(["rewrite", "42090f42", "5125d42b", "--fail-on", "lost-examples", "--json"]);
  assert.equal(failing.status, 1);
  assert.deepEqual((JSON.parse(failing.stdout) as { failed: string[] }).failed, ["lost-examples"]);
  assert.throws(() => run(["rewrite", "42090f42", "--fail-on", "nope"]), /unknown --fail-on kind/);
});

test("coverage counts rules cited by fixtures and cases.tsv, not by the README", () => {
  const corpus = loadCorpus(SPEC_ROOT);
  const rules = corpus.chapters.flatMap((chapter) =>
    chapter.inventory.rules.map((rule) => ({ chapter: chapter.name, id: rule.id })),
  );
  const first = rules[0]!;
  const second = rules[1]!;
  assert.equal(first.chapter, second.chapter);
  const cite = (file: string, id: string): Citation => ({
    file,
    line: 1,
    id,
    form: "id",
    target: "",
    area: file.startsWith("spec/conformance/") ? "fixtures" : "spec",
    history: false,
    text: id,
  });
  const index: RefIndex = {
    live: new Map(),
    history: ruleHistory(REPO_ROOT),
    citations: [
      cite("spec/conformance/runtime/valid/x.hd", first.id),
      cite("spec/conformance/README.md", second.id),
      cite("spec/lang/01-lexical-structure.md", second.id),
    ],
  };
  const result = coverage(corpus, index);
  assert.equal(result.cited, 1);
  assert.equal(result.rules, rules.length);
  const own = result.chapters.find((item) => item.chapter === first.chapter)!;
  assert.equal(own.cited, 1);
  assert.ok(!own.uncovered.includes(first.id));
  assert.ok(own.uncovered.includes(second.id));
  assert.ok(coverageReport(result).includes("total"));
  assert.ok(coverageReport(result, first.chapter).includes(second.id));
  assert.throws(() => coverageReport(result, "99-nothing"), /no chapter matches/);
  assert.throws(() => run(["coverage", "--uncovered", "99-nothing"]), /no chapter matches/);
});

test("compiler coverage counts rules cited by passing new-compiler fixtures", () => {
  const corpus = loadCorpus(SPEC_ROOT);
  const rules = corpus.chapters.flatMap((chapter) =>
    chapter.inventory.rules.map((rule) => ({ chapter: chapter.name, id: rule.id })),
  );
  const first = rules[0]!;
  const second = rules.find((entry) => entry.chapter === first.chapter && entry.id !== first.id)!;
  const cite = (file: string, id: string, text: string): Citation => ({
    file,
    line: 1,
    id,
    form: "id",
    target: "",
    area: "fixtures",
    history: false,
    text,
  });
  const index: RefIndex = {
    live: new Map(),
    history: ruleHistory(REPO_ROOT),
    citations: [
      cite("spec/conformance/parse/valid/pass.hd", first.id, first.id),
      cite("spec/conformance/cases.tsv", second.id, `typing/valid/fail.hd\ttype\taccept`),
    ],
  };
  const passes = compilerPasses(
    "path\tphase\texpectation\tspecification\nparse/valid/pass.hd\tparse\taccept\tx\ntyping/valid/fail.hd\ttype\taccept\tx\n",
    "case\trules\nbuild-ok\tx\n",
    "path\tissue\tengine\treason\ntyping/valid/fail.hd\t#1\t\tunsupported\n",
  );
  assert.deepEqual([...passes].sort(), ["cli/build-ok", "parse/valid/pass.hd"]);
  assert.throws(() => compilerPasses("", "", "path\texpected\n"), /header/);
  const result = coverage(corpus, index, passes);
  const own = result.chapters.find((chapter) => chapter.chapter === first.chapter)!;
  assert.equal(own.cited, 2);
  assert.equal(own.compiler, 1);
  assert.ok(!own.compilerUncovered!.includes(first.id));
  assert.ok(own.compilerUncovered!.includes(second.id));
  assert.match(coverageReport(result), /Compiler share/);
  assert.equal(result.compiler, 1);
});

test("the spec tools import only Node built-ins and spec/", async () => {
  const tools = resolve(SPEC_ROOT, "tools");
  for (const name of (await readdir(tools)).filter((item) => /^spec.*\.ts$/.test(item))) {
    const text = await readFile(resolve(tools, name), "utf8");
    for (const match of text.matchAll(/^import [^"]*"([^"]+)"/gm)) {
      const specifier = match[1]!;
      assert.ok(
        specifier.startsWith("node:") || /^\.\/[\w-]+\.(?:ts|json)$/.test(specifier),
        `${name} imports ${specifier}`,
      );
    }
  }
});

test("the registry preserves lint code identities beside loading errors", () => {
  const codes = knownCodes(
    "| Error | `unknown-manifest-key` |\n| Lint finding (default warning) | `unsigned-comparison-always`, `private-main` |\n",
    "",
  );
  assert.deepEqual([...codes].sort(), [
    "private-main",
    "unknown-manifest-key",
    "unsigned-comparison-always",
  ]);
});
