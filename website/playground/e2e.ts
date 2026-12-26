// The playground's end-to-end steps, which `pnpm run website:e2e` runs in a
// headless Chromium after the website's own steps:
//
//   pnpm run website:build && pnpm run website:e2e
//
// The site is served under /hd-lang/, the GitHub Pages base, so the
// playground runs under /hd-lang/playground/. That proves its build only uses
// relative URLs.

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { text as readStreamText } from "node:stream/consumers";
import { fileURLToPath } from "node:url";

import type { Browser, Locator, Page } from "playwright-core";

import { classify, tokenClass } from "../src/highlight.ts";
import { encodeBase64Url } from "./src/share.ts";
import { assertBackgroundToken } from "./test/theme.ts";

interface PlaygroundE2e {
  readonly browser: Browser;
  /** The origin serving the site, such as `http://127.0.0.1:4173`. */
  readonly origin: string;
  /** The playground's URL path, such as `/hd-lang/playground/`. */
  readonly base: string;
  /** Runs one named check and reports it. */
  readonly step: (name: string, body: () => Promise<void>) => Promise<void>;
  /** A directory for screenshots, when set. */
  readonly screenshots?: string;
}

/**
 * Runs a program that fetches `pageUrl`, of the playground's own origin, and
 * another origin, which the grant refuses before any request
 * (spec/std/http.md#playground). No request leaves 127.0.0.1.
 */
async function sameOriginHttp(
  open: (source: string) => Promise<Page>,
  pageUrl: string,
): Promise<void> {
  const source = [
    "use std.http.{Http, get}",
    "",
    "fn status!(url: string) -> string $ Http:",
    "    match get!(url):",
    '        .Ok(response) => "status ${response.status.code()}"',
    '        .Err(.NotGranted(host)) => "no ${host}"',
    '        .Err(error) => "${error}"',
    "",
    "pub fn main!() -> void $ Console + Http:",
    `    println(status!("${pageUrl}"))`,
    '    println(status!("https://example.com/"))',
    "",
  ].join("\n");
  const page = await open(source);
  await page.click("#run");
  await page.locator(".outcome.passed").waitFor();
  assert.equal(await page.locator(".stdout").textContent(), "status 200\nno example.com\n");
  await page.context().close();
}

/**
 * Hovers a function's name in a call: the tooltip shows its signature as
 * code and its doc as text, from the language server in the compiler wasm.
 */
async function hoverShowsSignature(open: (source: string) => Promise<Page>): Promise<void> {
  const source = [
    "## The area of a square.",
    "fn area(side: i64) -> i64:",
    "    side * side",
    "",
    "pub fn main() -> void $ Console:",
    "    println(area(3).to_string())",
    "",
  ].join("\n");
  const page = await open(source);
  await page.locator(".cm-line").nth(5).getByText("area", { exact: true }).hover();
  const tip = page.locator(".cm-hd-hover");
  await tip.waitFor({ timeout: 30_000 });
  assert.equal(await tip.locator("pre").textContent(), "fn area(side: i64) -> i64");
  assert.equal(await tip.locator("p").textContent(), "The area of a square.");
  await page.context().close();
}

/**
 * Types `.` after a struct value, inside the call's parentheses as the
 * editor closes them: the completion list offers its method and its field,
 * with the field's type, from the language server.
 */
async function completionOffersMembers(open: (source: string) => Promise<Page>): Promise<void> {
  const source = [
    "struct P:",
    "    x: i64",
    "",
    "impl P:",
    "    ## Doubles the x.",
    "    fn twice(self) -> i64:",
    "        self.x * 2",
    "",
    "pub fn main() -> void:",
    "    let p = P { x: 1 }",
    "    println(p)",
  ].join("\n");
  const page = await open(source);
  await page.locator(".cm-line").last().click();
  await page.keyboard.press("End");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.type(".");
  const list = page.locator(".cm-tooltip-autocomplete");
  await list.waitFor({ timeout: 30_000 });
  assert.deepEqual(await list.locator(".cm-completionLabel").allTextContents(), [
    "clone",
    "twice",
    "x",
  ]);
  assert.equal(await list.locator(".cm-completionDetail").first().textContent(), "i64");
  // The selected item's documentation, resolved when it is shown: that of
  // `twice`, after `clone`. The list takes no key in its first 75 ms.
  await page.waitForTimeout(150);
  await page.keyboard.press("ArrowDown");
  const info = page.locator(".cm-completionInfo", { hasText: "twice" });
  await info.waitFor({ timeout: 30_000 });
  assert.deepEqual(await info.locator("pre, p").allTextContents(), [
    "fn twice(self) -> i64",
    "Doubles the x.",
  ]);
  await page.context().close();
}

/** Opens a program in the editor and checks its token classes against `classify`. */
async function editorClassesMatch(open: (source: string) => Promise<Page>): Promise<void> {
  const source = [
    'println("total ${count + 1} for $name")  # note',
    'raw := r"C:\\dir\\${x}"',
    "fn read!(path: string) -> List[Map[string, i64]] $ Files:",
    "    ok := !done && (ready || `match`) != false",
    "use pkg.a.{B as C}",
    "fn make[T](value: T) -> T: value",
    "big := 1_000i64 + 0xFF + 2.5e3",
  ].join("\n");
  const page = await open(source);
  const lines = await page.$$eval(".cm-line", (nodes) =>
    nodes.map((line) => {
      const runs: [string, string][] = [];
      const walk = (node: Node, className: string): void => {
        if (node.nodeType === Node.TEXT_NODE) {
          const last = runs.at(-1);
          if (last && last[1] === className) {
            last[0] += node.textContent;
          } else {
            runs.push([node.textContent ?? "", className]);
          }
          return;
        }
        const own = (node as Element).matches(".tok") ? (node as Element).className : undefined;
        for (const child of node.childNodes) {
          walk(child, own ?? className);
        }
      };
      for (const child of line.childNodes) {
        walk(child, "");
      }
      return runs.filter(([text]) => text !== "");
    }),
  );
  const expected = source.split("\n").map((line) => {
    const runs: [string, string][] = [];
    for (const { text, kind } of classify(line)) {
      const className = kind === "plain" ? "" : tokenClass(kind);
      const last = runs.at(-1);
      if (last && last[1] === className) {
        last[0] += text;
      } else {
        runs.push([text, className]);
      }
    }
    return runs;
  });
  assert.deepEqual(lines, expected);
  await page.context().close();
}

/** Read a clipped preview's full module, whose entry may follow the line limit. */
async function wholeWat(page: Page, preview: string, id: string): Promise<string> {
  if (!(await page.locator(".wat-truncated").isVisible())) {
    return preview;
  }
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.click("#wat-download"),
  ]);
  const whole = await readStreamText(await download.createReadStream());
  assert.ok(whole.length > preview.length, `${id}: the download includes the clipped lines`);
  return whole;
}

/** A first visit opens the reminders example from the shared catalogue. */
async function checkDefaultExample(page: Page): Promise<void> {
  const source = join(import.meta.dirname, "../../examples/effects-in-signature.hd");
  const firstLine = readFileSync(source, "utf8").split("\n")[0];
  assert.equal(await page.locator(".cm-line").first().textContent(), firstLine);
}

// A UI reporting fixture, independent from the public task catalogue.
const RUNTIME_PANIC_SOURCE = [
  "fn average(total: i32, count: i32) -> i32: total / count",
  "pub fn main() -> void $ Console:",
  '    println("before panic")',
  "    println(average(10, 0))",
].join("\n");

/** Drives the built playground at `origin + base` through every check. */
/**
 * The editor's language steps: hover, completion with its docs panel, and
 * the token classes, each on a program `open` loads in a new page.
 */
async function editorLanguageSteps(
  step: PlaygroundE2e["step"],
  open: (source: string) => Promise<Page>,
): Promise<void> {
  await step(
    "hover shows a signature and doc; `.` completes a receiver's members with their docs",
    async () => {
      await hoverShowsSignature(open);
      await completionOffersMembers(open);
    },
  );
  await step("editor token classes match classify", () => editorClassesMatch(open));
}

export async function playgroundSteps(options: PlaygroundE2e): Promise<void> {
  const { browser, origin, base, step, screenshots } = options;

  async function openPage(hash = "", colorScheme: "light" | "dark" = "light"): Promise<Page> {
    const context = await browser.newContext({
      colorScheme,
      viewport: { width: 1280, height: 800 },
    });
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin });
    const page = await context.newPage();
    page.on("pageerror", (error) => console.error("page error:", error.message));
    await page.goto(`${origin}${base}${hash}`);
    await page.getByText("Compiler ready").waitFor({ timeout: 60_000 });
    return page;
  }

  const code = (source: string): string => `#code=${encodeBase64Url(source)}`;
  const outcome = (page: Page) => page.locator(".outcome").first();

  await step("hello world runs and prints", async () => {
    const page = await openPage(
      code('pub fn main() -> void $ Console:\n    println("hello, world")\n'),
    );
    await page.click("#run");
    await page.locator(".outcome.passed").waitFor();
    assert.equal(await page.locator(".stdout").textContent(), "hello, world\n");
    await page.context().close();
  });

  await editorLanguageSteps(step, (source) => openPage(code(source)));

  await step("Http fetches the playground's own origin, and refuses another", () =>
    sameOriginHttp((source) => openPage(code(source)), `${origin}${base}`),
  );

  await step("Ctrl+Enter runs; a type error jumps to its line", async () => {
    // `count` is read, so the type error is the only diagnostic.
    const source =
      'pub fn main() -> void $ Console:\n    println("start")\n    let count: i32 = "three"\n    println(count)\n';
    const page = await openPage(code(source));
    await page.click(".cm-content");
    await page.keyboard.press("Control+Enter");
    await page.locator(".outcome.failed").waitFor();
    const location = page.locator(".diagnostic .location").first();
    assert.equal(await location.textContent(), "src/main.hd:3:22");
    assert.equal(await page.locator(".diagnostic .code").first().textContent(), "type-mismatch");
    await page.locator(".diagnostic .jump").first().click();
    assert.equal(
      await page.locator(".cm-activeLine").textContent(),
      '    let count: i32 = "three"',
    );
    assert.equal(await page.locator(".cm-lintRange-error").count(), 1);
    await page.click("#check");
    await page.locator(".outcome.failed").waitFor();
    await page.context().close();
  });

  await step("Stop ends an endless loop and the next run works", async () => {
    // A program runs in the run worker, so a Stop leaves the compiler's
    // worker, and its warm store, in place (#254).
    const workers: string[] = [];
    const page = await openPage(code("pub fn main() -> void:\n    while true:\n        pass\n"));
    page.on("worker", (worker) => workers.push(new URL(worker.url()).pathname.split("/").pop()!));
    const before = workers.length;
    // Stop only once the program runs: the run worker loads when the
    // compile is done, so a Stop before it would end the compiler's worker.
    const running = page.waitForEvent("worker", {
      predicate: (worker) => worker.url().endsWith("/run-worker.js"),
    });
    await page.click("#run");
    await running;
    await page.locator("#stop").waitFor();
    await page.waitForTimeout(300);
    await page.click("#stop");
    assert.equal(await page.locator(".outcome.failed").textContent(), "Stopped.");
    // A new #code= hash on the same page loads it (hashchange); the restarted
    // worker then runs it.
    const again = code('pub fn main() -> void $ Console:\n    println("again")\n');
    await page.evaluate((hash) => (location.hash = hash), again);
    await page.getByText("Loaded the shared project").waitFor();
    await page.click("#run");
    await page.locator(".outcome.passed").waitFor();
    assert.equal(await page.locator(".stdout").textContent(), "again\n");
    assert.deepEqual(
      workers.slice(before).filter((name) => name === "worker.js"),
      [],
      "a Stop restarts no compiler worker",
    );
    assert.equal(workers.filter((name) => name === "run-worker.js").length, 2);
    await page.context().close();
  });

  await step("a runtime panic is reported", async () => {
    const page = await openPage(code(RUNTIME_PANIC_SOURCE));
    await page.click("#run");
    await page.locator(".outcome.panic").waitFor();
    assert.match(
      (await outcome(page).textContent()) ?? "",
      /integer-division-by-zero: division by zero/,
    );
    assert.match((await page.locator(".stdout").textContent()) ?? "", /before panic/);
    await page.context().close();
  });

  await step("Clock and Random run in the browser; FsRead stops before running", () =>
    hostCapabilities(openPage, code, outcome),
  );
  await step("Workers run in a browser worker", () => browserWorkers(openPage, code));

  await step("the multi-file example runs; tabs add, rename, and share", async () => {
    const page = await openPage();
    await page.selectOption("#examples", "package");
    assert.deepEqual(await page.locator(".tab-name").allTextContents(), [
      "main.hd",
      "models/mod.hd",
      "models/user.hd",
    ]);
    await page.click("#run");
    await page.locator(".outcome.passed").waitFor();
    assert.equal(
      await page.locator(".stdout").textContent(),
      "Ada: subtotal 42.00; tax 3.36; total 45.36\nGrace: subtotal 21.00; tax 1.68; total 22.68\n",
    );
    await page.click(".tab-add");
    const rename = page.locator(".tab-rename");
    await rename.fill("src/util/text.hd");
    await rename.press("Enter");
    assert.ok((await page.locator(".tab-name").allTextContents()).includes("util/text.hd"));
    await page.click("#share");
    await page.getByText("Link copied").waitFor();
    const hash = await page.evaluate(() => location.hash);
    assert.match(hash, /^#project=[A-Za-z0-9_-]+$/);
    const clipboard = await page.evaluate(() => navigator.clipboard.readText());
    assert.ok(clipboard.endsWith(hash));
    const reopened = await openPage(hash);
    assert.equal(await reopened.locator(".tab-name").count(), 4);
    await reopened.click("#run");
    await reopened.locator(".outcome.passed").waitFor();
    await reopened.context().close();
    await page.context().close();
  });

  await step("without main, Run runs the top-level statements as a script", async () => {
    const source = 'x := 21\nprintln("start")\nprintln(x * 2)\n[x, x + 1]\n';
    const page = await openPage(code(source));
    await page.click("#run");
    await page.locator(".outcome.passed").waitFor();
    assert.equal(await page.locator(".stdout").textContent(), "start\n42\n");
    assert.match((await outcome(page).textContent()) ?? "", /exited normally/);
    await page.context().close();
  });

  await step("an error without main points at its line; Test and exit codes report", async () => {
    const page = await openPage(code("x := 1\ny := missing\n"));
    await page.click("#run");
    await page.locator(".outcome.failed").waitFor();
    assert.equal(
      await page.locator(".diagnostic .location").first().textContent(),
      "src/main.hd:2:6",
    );
    const tests = [
      "use std.testing.assert_equal",
      "",
      "pub fn main() -> void $ Console:",
      '    println("main")',
      "",
      "tests:",
      '    it("adds"):',
      '        assert_equal(1 + 1, 2, reason="sum")',
    ].join("\n");
    await page.evaluate((hash) => (location.hash = hash), code(tests));
    await page.getByText("Loaded the shared project").waitFor();
    await page.click("#test");
    await page.locator(".outcome.passed").waitFor();
    assert.match((await outcome(page).textContent()) ?? "", /1 test passed/);
    await page.selectOption("#examples", "contracts");
    await page.click("#test");
    await page.locator(".outcome.passed").waitFor();
    assert.match((await outcome(page).textContent()) ?? "", /3 tests passed/);
    const exiting = "use std.process.ExitCode\npub fn main() -> ExitCode: ExitCode(1)\n";
    await page.evaluate((hash) => (location.hash = hash), code(exiting));
    await page.getByText("Loaded the shared project").waitFor();
    await page.click("#run");
    await page.locator(".outcome.failed").waitFor();
    assert.equal(await outcome(page).textContent(), "✗ main exited with code 1");
    await page.context().close();
  });

  await step("an unedited example is stored by id; an edit stores the text", () =>
    exampleStorage(openPage),
  );

  await step("the WAT view shows the module, copies, downloads, and reports errors", async () => {
    const source =
      'pub fn main() -> void $ Console:\n    println("WAT fixture")\n    println(42)\n';
    const page = await openPage(code(source));
    assert.equal(await page.locator("#wat-copy").isVisible(), false);
    await page.click("#view-wat");
    assert.equal(await page.locator("#view-wat").getAttribute("aria-selected"), "true");
    assert.equal(await page.locator("#output").isVisible(), false);
    const module = page.locator(".wat-code");
    await module.waitFor();
    const text = (await module.textContent()) ?? "";
    assert.ok(text.startsWith("(module"), text.slice(0, 40));

    for (const kind of ["keyword", "instruction", "type", "name", "string", "number"]) {
      assert.ok((await page.locator(`.wat-code .wat-${kind}`).count()) > 0, kind);
    }
    const definition = page.locator(".wat-line", { hasText: /^\s*\(func / }).first();
    assert.equal(await definition.locator(".wat-keyword").first().textContent(), "func");
    if (screenshots) {
      await page.screenshot({ path: join(screenshots, "desktop-wat.png") });
    }
    await page.click("#wat-copy");
    await page.getByText("WAT copied").waitFor();
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    assert.ok(copied.startsWith("(module"));
    assert.match(copied, /\(func \$playground\/main\/main#0 /);
    // The view shows at most the first 10,000 lines; the copy has them all.
    const copiedLines = copied.replace(/\n$/, "").split("\n").length;
    assert.equal(await page.locator(".wat-line").count(), Math.min(copiedLines, 10_000));
    assert.equal(await page.locator(".wat-truncated").isVisible(), copiedLines > 10_000);
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      page.click("#wat-download"),
    ]);
    assert.equal(download.suggestedFilename(), "main.wat");
    assert.equal(await readStreamText(await download.createReadStream()), copied);
    // A type error replaces the module with its diagnostics.
    const broken = code('pub fn main() -> void:\n    let x: i32 = "no"\n');
    await page.evaluate((hash) => (location.hash = hash), broken);
    await page.locator("#wat .outcome.failed").waitFor();
    assert.equal(await page.locator(".wat-code").count(), 0);
    assert.equal(
      await page
        .locator("#wat .diagnostic", { hasText: "type-mismatch" })
        .locator(".location")
        .textContent(),
      "src/main.hd:2:18",
    );
    assert.equal(await page.locator("#wat-copy").isDisabled(), true);
    // Fixing it in the editor brings the module back.
    await page.click(".cm-content");
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.insertText("pub fn main() -> void:\n    pass\n");
    await page.locator(".wat-code").waitFor();
    await page.click("#view-output");
    assert.equal(await page.locator("#wat").isVisible(), false);
    assert.equal(await page.locator("#clear").isVisible(), true);
    await page.context().close();
  });

  await step("the WAT view shows the module of every example", async () => {
    const page = await openPage();
    await page.click("#view-wat");
    const ids = await page
      .locator("#examples option")
      .evaluateAll((options) =>
        options
          .map((option) => (option as HTMLOptionElement).value)
          .filter((value) => value !== ""),
      );
    assert.equal(ids.length, 9, "the audited real-task catalogue");
    const result = page.locator("#wat .wat-code, #wat .outcome.failed").first();
    for (const id of ids) {
      const previous = await result.elementHandle();
      assert.ok(previous, `${id}: the previous result is ready`);
      await page.selectOption("#examples", id);
      // Wait for the new result's element: different examples may compile
      // to identical text, especially when the preview is clipped.
      await previous.waitForElementState("hidden");
      await previous.dispose();
      await result.waitFor();
      const failed = await page.locator("#wat .outcome.failed").count();
      assert.equal(failed, 0, `${id} compiles for the WAT view`);
      const text = (await page.locator(".wat-code").textContent()) ?? "";
      assert.ok(text.startsWith("(module"), `${id}: ${text.slice(0, 40)}`);
      assert.match(await wholeWat(page, text, id), /\(func \$playground\/main\//, id);
    }
    await page.context().close();
  });

  await step("dark mode and a phone-width layout", async () => {
    const page = await openPage("", "dark");
    await checkDefaultExample(page);
    await assertBackgroundToken(page.locator("body"), "--editor-bg", "dark");
    await page.setViewportSize({ width: 375, height: 740 });
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    assert.equal(overflow, 0);
    if (screenshots) {
      await page.screenshot({ path: join(screenshots, "phone-dark.png") });
    }
    await page.click("#view-wat");
    await page.locator(".wat-code").waitFor();
    const watOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    assert.equal(watOverflow, 0);
    assert.notEqual(
      await page
        .locator(".wat-keyword")
        .first()
        .evaluate((node) => getComputedStyle(node).color),
      await page
        .locator(".wat-name")
        .first()
        .evaluate((node) => getComputedStyle(node).color),
    );
    if (screenshots) {
      await page.screenshot({ path: join(screenshots, "phone-dark-wat.png") });
    }
    await page.context().close();
    const light = await openPage();
    await light.click("#run");
    await light.locator(".outcome.passed").waitFor();
    if (screenshots) {
      await light.screenshot({ path: join(screenshots, "desktop-light.png") });
    }
    await light.context().close();
  });
}

/**
 * The default profile's traits a browser provides, `Clock` and `Random`,
 * run; a `main` that needs another stops before it runs.
 */
/** An unedited example is stored by its id, so a later visit opens today's version; an edit stores the text. */
async function exampleStorage(openPage: () => Promise<Page>): Promise<void> {
  const page = await openPage();
  const saved = () =>
    page.evaluate(() => JSON.parse(localStorage.getItem("hd-playground-project") ?? "null"));
  await page.selectOption("#examples", "contracts");
  assert.deepEqual(await saved(), { example: "contracts" });
  await page.locator(".cm-content").click();
  await page.keyboard.press("End");
  await page.keyboard.type(" # edited");
  await page.waitForFunction(() =>
    (localStorage.getItem("hd-playground-project") ?? "").includes("# edited"),
  );
  assert.equal(typeof (await saved()).files, "object");
  await page.context().close();
}

async function hostCapabilities(
  openPage: (hash?: string) => Promise<Page>,
  code: (source: string) => string,
  outcome: (page: Page) => Locator,
): Promise<void> {
  const source = [
    "use std.time.{Clock, ms, now, sleep}",
    "use std.random.{Random, rng}",
    "",
    "pub fn main!() -> void $ Console + Clock + Random:",
    "    println(now().unix_milliseconds() > 0)",
    "    sleep!(ms(5))",
    "    let mut draws = rng()",
    "    println(draws.int(0..10) < 10)",
    "",
  ].join("\n");
  const page = await openPage(code(source));
  await page.click("#run");
  await page.locator(".outcome.passed").waitFor();
  assert.equal(await page.locator(".stdout").textContent(), "true\ntrue\n");
  const files = code(
    'use std.fs.{FsRead, read_text}\nuse std.path.Path\n\npub fn main!() -> void $ Console + FsRead:\n    _ := read_text!(Path("notes.txt"))\n',
  );
  await page.evaluate((hash) => (location.hash = hash), files);
  await page.getByText("Loaded the shared project").waitFor();
  await page.click("#run");
  await page.locator(".outcome.failed").waitFor();
  assert.match(
    (await outcome(page).textContent()) ?? "",
    /main needs FsRead, which the playground does not provide/,
  );
  await page.context().close();
}

/**
 * Runs each runtime case of spec/conformance/std/remote/workers in the
 * playground, whose `Workers` start a browser worker (host/web.ts), and
 * checks its standard output. The playground has no threads, so
 * `background!` runs its closure in place. The page takes each next program
 * from its hash, as a reader who opens another link does, so one compiler
 * reads std for all of them.
 */
async function browserWorkers(
  openPage: (hash: string) => Promise<Page>,
  code: (source: string) => string,
): Promise<void> {
  const dir = join(
    dirname(fileURLToPath(import.meta.url)),
    "../../spec/conformance/std/remote/workers",
  );
  let page: Page | undefined;
  // cost: one listing of one case directory and one page per e2e run, and one
  // compile per case in the directory.
  for (const name of readdirSync(dir).sort()) {
    const text = readFileSync(join(dir, name), "utf8");
    const expected = [...text.matchAll(/^# expect-stdout: (.*)$/gm)].map(
      (match) => `${match[1]}\n`,
    );
    if (expected.length === 0) {
      continue;
    }
    if (page === undefined) {
      page = await openPage(code(text));
    } else {
      await page.evaluate((hash) => (location.hash = hash), code(text));
      await page.getByText("Loaded the shared project").waitFor();
    }
    await page.click("#run");
    await page.locator(".outcome.passed").waitFor();
    assert.equal(await page.locator(".stdout").textContent(), expected.join(""), name);
  }
  assert.ok(page, "no case of the directory runs");
  await page.context().close();
}
