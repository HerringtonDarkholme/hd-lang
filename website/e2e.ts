// End-to-end check of the built site in a headless Chromium: the spec page
// layout, the tour, the playground page, and then the playground itself
// (website/playground/e2e.ts):
//
//   pnpm run website:build && pnpm run website:e2e
//
// website/dist/ is served under SITE_BASE (default /hd-lang/), the base it is built
// for. The tour's worker is the playground's compiler worker. Set
// CHROME_PATH to pick the browser, and E2E_SCREENSHOTS to a directory to save
// screenshots there.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { cp, mkdtemp, rm, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { chromium, type Page } from "playwright-core";

import { PAGES_BASE as DEFAULT_BASE } from "./build.ts";
import { exampleChecker } from "./src/doc-examples.ts";
import { siteNav } from "./src/layout.ts";
import { docExampleSteps } from "./doc-examples-e2e.ts";
import { docGolden } from "./doc-golden.ts";
import { compilerCommand } from "./src/learn-check.ts";
import { playgroundSteps } from "./playground/e2e.ts";
import { replSteps } from "./playground/e2e-repl.ts";
import { encodeBase64Url } from "./playground/src/share.ts";
import { browserPath } from "./playground/test/chrome.ts";
import { assertBackgroundToken } from "./playground/test/theme.ts";
import { PLAYGROUND_APP_DIR, PLAYGROUND_PAGE } from "./src/pages.ts";

const PAGES_BASE = process.env.SITE_BASE ?? DEFAULT_BASE;
const DIST = join(dirname(fileURLToPath(import.meta.url)), "dist");
const SCREENSHOTS = process.env.E2E_SCREENSHOTS;
const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".svg": "image/svg+xml",
  ".txt": "text/plain; charset=utf-8",
};
/** How long the first run may take: it waits for the worker to load the compiler. */
const FIRST_REPLY_MS = 60_000;

const server = createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", "http://localhost");
  if (!url.pathname.startsWith(PAGES_BASE)) {
    response.writeHead(404).end();
    return;
  }
  let relative = normalize(decodeURIComponent(url.pathname.slice(PAGES_BASE.length)));
  if (relative === "." || relative.endsWith("/")) {
    relative = join(relative, "index.html");
  }
  try {
    const body = await readFile(join(DIST, relative));
    response.writeHead(200, {
      "content-type": TYPES[extname(relative)] ?? "application/octet-stream",
    });
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
const address = server.address();
const origin = `http://127.0.0.1:${typeof address === "object" && address ? address.port : 0}`;

const browser = await chromium.launch({ executablePath: browserPath(), headless: true });
let passed = 0;

async function step(name: string, body: () => Promise<void>): Promise<void> {
  await body();
  passed += 1;
  console.log(`ok - ${name}`);
}

interface Opened {
  readonly page: Page;
  /** URLs of the worker scripts the page has requested so far. */
  readonly workers: string[];
}

async function openPage(
  path: string,
  options: { colorScheme?: "light" | "dark"; width?: number; ready?: string } = {},
): Promise<Opened> {
  const context = await browser.newContext({
    colorScheme: options.colorScheme ?? "light",
    viewport: { width: options.width ?? 1280, height: 800 },
  });
  const page = await context.newPage();
  const workers: string[] = [];
  page.on("pageerror", (error) => console.error("page error:", error.message));
  page.on("request", (request) => {
    if (request.url().endsWith("/worker.js")) {
      workers.push(request.url());
    }
  });
  await page.goto(`${origin}${PAGES_BASE}${path}`);
  await page.locator(options.ready ?? "body").waitFor();
  return { page, workers };
}

try {
  await step("generated std matches the approved static pages at five widths", () =>
    docGolden(browser, origin + PAGES_BASE + "std/"),
  );
  await step(
    "std examples copy imports and lazy-load a docked REPL without navigating",
    async () => {
      const { page } = await openPage("std/cmp/fn.min.html");
      await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
      const example = page.locator(".reading .example").first();
      const full = await example.locator(":scope > pre code").textContent();
      assert.match(full ?? "", /^use std\.cmp\.min/);
      // Copy takes the code on screen, so the imports come with Show all code.
      await example.getByRole("checkbox", { name: "Show all code" }).press("Space");
      await example.locator(".allcode input:checked").waitFor({ state: "attached" });
      await example.getByRole("button", { name: "Copy code with setup" }).press("Enter");
      await example.getByRole("button", { name: "Copied" }).waitFor();
      assert.equal(await page.evaluate(() => navigator.clipboard.readText()), full);
      const run = example.getByRole("button", { name: "Run in REPL" });
      await run.waitFor();
      assert.equal(
        await example.locator("pre > .tools > .run-example:has(svg) + .copy").count(),
        1,
      );
      const url = page.url();
      const resources = () =>
        page.evaluate(() =>
          performance
            .getEntriesByType("resource")
            .map((entry) => new URL(entry.name).pathname)
            .filter((path) =>
              /\/(?:repl\.(?:css|js)|worker\.js|hd_web\.wasm|hd-std-.*\.bundle)$/.test(path),
            ),
        );
      assert.deepEqual(await resources(), []);
      assert.equal(page.workers().length, 0);
      assert.equal(await page.locator("#repl-panel").count(), 0);
      await run.press("Enter");
      await page.locator("#repl-panel .repl-echo").waitFor();
      await page.locator("#repl-panel .repl-status", { hasText: "REPL ready" }).waitFor();
      const echo = await page.locator("#repl-panel .repl-echo").innerText();
      assert.equal(page.url(), url);
      assert.ok(await run.isVisible());
      assert.equal(
        await page.locator("#repl-panel").evaluate((node) => getComputedStyle(node).position),
        "fixed",
      );
      assert.equal(page.workers().length, 1);
      assert.match(echo, /use std\.cmp\.min/);
      assert.match(echo, /assert_equal\(min\(3, 5\), 3\)/);
      assert.equal(await page.locator("#repl-panel .repl-error").count(), 0);
      await page.locator("#repl-panel .repl-input").press("Escape");
      // The dock slides away, then leaves the layout.
      await page.locator("#repl-panel").waitFor({ state: "hidden", timeout: 2000 });
      assert.ok(await run.evaluate((button) => button === document.activeElement));
      await run.click();
      await page.locator("#repl-panel .repl-status", { hasText: "REPL ready" }).waitFor();
      assert.equal(await page.locator("#repl-panel").count(), 1);
      assert.equal((await resources()).filter((path) => path.endsWith("/repl.js")).length, 1);
      await page.getByRole("button", { name: "Close the REPL" }).click();
      await page.locator("#repl-panel").waitFor({ state: "hidden" });
      assert.ok(await run.evaluate((button) => button === document.activeElement));
      assert.equal(page.url(), url);
      await page.context().close();
    },
  );
  await step("std previews use the current page and load search shards on demand", async () => {
    const { page } = await openPage("std/cmp/fn.min.html");
    const declaration = page.locator("pre.decl").first();
    const generic = declaration.locator('[data-bind="T"][tabindex]').first();
    await generic.focus();
    await page.locator("#tip code", { hasText: "T < Ord" }).waitFor();
    assert.equal(await declaration.locator(".sameBind").count(), 4);
    const requests = () =>
      page.evaluate(() =>
        performance
          .getEntriesByType("resource")
          .map((entry) => new URL(entry.name).pathname)
          .filter((path) => path.includes("/std/data/search/"))
          .map((path) => path.split("/").at(-1)),
      );
    assert.deepEqual(await requests(), []);
    await declaration.locator('[data-sym="std.cmp.Ord"]').first().focus();
    await page.locator("#tip code", { hasText: "trait Ord" }).waitFor();
    assert.deepEqual(await requests(), ["index.json", "std.cmp.json"]);
    await page.keyboard.press("Escape");
    await page.keyboard.press("/");
    await page.getByPlaceholder("Search declarations and methods").fill("List.len");
    await page.locator("#results a.hit", { hasText: "std.collections.List.len" }).first().waitFor();
    const search = page.getByPlaceholder("Search declarations and methods");
    await search.fill("List[T] -> T?");
    await page.locator("#results a.hit", { hasText: "std.collections.List.pop" }).first().waitFor();
    assert.equal(await page.locator("#results a.hit", { hasText: "List.index_of" }).count(), 0);
    await search.fill("List[T] -> (");
    await page.locator("#results .none", { hasText: "Finish the query" }).waitFor();
    await search.fill("impl Display");
    await page
      .locator("#results a.hit", { hasText: "impl Display for ConsoleStream" })
      .first()
      .waitFor();
    await search.fill("fn! Archive.next");
    await page
      .locator("#results a.hit", { hasText: "std.archive.tar.Archive.next" })
      .first()
      .waitFor();
    const fetched = await requests();
    assert.ok(fetched.includes("std.collections.json"));
    assert.equal(fetched.length, new Set(fetched).size);
    await page.goto(origin + PAGES_BASE + "std/collections/struct.List.html");
    const filter = page.getByPlaceholder("Filter methods");
    const ready = page.waitForResponse((response) =>
      response.url().endsWith("/data/search/std.collections.json"),
    );
    const parameter = page
      .locator('article[id="List.push"] .signature .tok.generic[data-bind="T"]', { hasText: /^T$/ })
      .first();
    await parameter.waitFor();
    assert.equal(await parameter.getAttribute("data-bind"), "T");
    await filter.fill("List -> usize");
    await ready;
    await page.locator('article[data-name="push"]').waitFor({ state: "hidden" });
    await page.locator('article[data-name="len"]').waitFor();
    await filter.fill("&mut std.collections.List[T] -> T?");
    await page.locator('article[id="List.pop"]').waitFor();
    assert.ok(!(await page.locator('article[id="List.index_of"]').isVisible()));
    await filter.fill("List[");
    await page.locator('article[id="List.push"]').waitFor();
    await filter.fill("List -> usize");
    assert.ok(!(await page.locator('article[data-name="push"]').isVisible()));
    assert.deepEqual(await requests(), ["index.json", "std.collections.json"]);
    await page.context().close();
  });
  await step("Show all code expands in place and preserves the visible line wraps", async () => {
    for (const javaScriptEnabled of [false, true]) {
      const context = await browser.newContext({
        javaScriptEnabled,
        viewport: { width: 1280, height: 900 },
      });
      try {
        if (javaScriptEnabled) {
          await context.grantPermissions(["clipboard-read", "clipboard-write"]);
        }
        const page = await context.newPage();
        await page.goto(origin + PAGES_BASE + "std/cli.html");
        await page.evaluate(() => document.fonts.ready.then(() => true));
        const example = page.locator(".example", { hasText: "ArgParser::new" }).first();
        const code = example.locator("pre code");
        assert.equal(await code.count(), 1);
        const full = await code.textContent();
        const short = await code.innerText();
        assert.match(full ?? "", /^use std\.cli/);
        assert.match(short, /^parser :=/);
        const wraps = () =>
          code.evaluate((block) => {
            const range = document.createRange();
            range.selectNodeContents(block);
            const rows = [...range.getClientRects()].filter((rect) => rect.width > 0);
            return rows.map((rect) => [rect.left, rect.width]);
          });
        const before = await wraps();
        // Copy takes the code on screen: the short form, then all of it.
        const copied = async (expected: string) => {
          if (!javaScriptEnabled) {
            return;
          }
          const button = example.getByRole("button", {
            name: expected === full ? "Copy code with setup" : "Copy visible code",
            exact: true,
          });
          const copy = await button.elementHandle();
          await button.press("Enter");
          await page.waitForFunction((el) => el?.getAttribute("data-state") === "done", copy);
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), expected);
          await page.waitForFunction((el) => !el?.hasAttribute("data-state"), copy);
        };
        // With JavaScript the toggle animates, so wait for the text it ends on.
        const shows = (text: string) =>
          code.evaluate(
            (block, want) =>
              new Promise<void>((done) => {
                const check = () =>
                  (block as HTMLElement).innerText === want ? done() : requestAnimationFrame(check);
                check();
              }),
            text,
          );
        await copied(short);
        const toggle = example.getByRole("checkbox", { name: "Show all code" });
        await toggle.press("Space");
        await shows(full ?? "");
        assert.deepEqual((await wraps()).slice(-before.length), before);
        await copied(full ?? "");
        await toggle.press("Space");
        await shows(short);
      } finally {
        await context.close();
      }
    }
  });
  await step("plain example text keeps local types and exact borrow ranges", async () => {
    const page = await browser.newPage();
    try {
      // The highlighter leaves both locals in text nodes. The emoji takes
      // two UTF-16 units and the method has its own syntax highlighting.
      const source = "# 🍎\nfirst := xs.first_ref()\nfirst";
      const code = source.replace("first_ref", '<span class="tok call">first_ref</span>');
      await page.route("**/std/ranges.html", (route) =>
        route.fulfill({
          contentType: "text/html",
          body: `<meta charset="utf-8"><script defer src="assets/doc.js"></script><pre><code>${code}</code></pre>`,
        }),
      );
      await page.route("**/std/data/ranges.json", (route) =>
        route.fulfill({
          json: {
            v: 1,
            page: "std.ranges",
            code: {
              c7d7bc8f: {
                t: [
                  [5, 10, 0],
                  [29, 34, 0],
                ],
                b: [{ k: "local", n: "first", d: [5, 10], t: "&i32", f: [14, 16] }],
              },
            },
          },
        }),
      );
      await page.goto(origin + PAGES_BASE + "std/ranges.html");
      const block = page.locator("body > pre code");
      await block.locator("[data-bind][tabindex]").focus();
      await page.locator("#tip pre code", { hasText: "&i32" }).waitFor();
      assert.deepEqual(await block.locator(".sameBind").allTextContents(), ["first", "first"]);
      assert.deepEqual(await block.locator(".borrowSource").allTextContents(), ["xs"]);
      assert.equal(await block.textContent(), source);
      assert.equal(await block.locator(".tok.call").textContent(), "first_ref");
      await page.keyboard.press("Escape");
      assert.equal(await block.locator(".borrowSource").count(), 0);
    } finally {
      await page.close();
    }
  });

  await step("hd doc renders a standalone nested library with local assets", async () => {
    const scratch = await mkdtemp(join(tmpdir(), "hd-doc-browser-"));
    const root = join(scratch, "shop");
    const [hd, ...args] = compilerCommand();
    // cost: two processes per fixture, one hd new and one hd doc, independent of module count.
    const run = (cwd: string, ...command: string[]) =>
      execFileSync(hd!, [...args, ...command], { cwd, timeout: 120000 });
    const page = await browser.newPage({ viewport: { width: 1440, height: 820 } });
    try {
      run(scratch, "new", "--lib", "--vcs", "none", "shop");
      await cp(
        join(import.meta.dirname, "../crates/hd_doc/tests/fixtures/navigation/src"),
        join(root, "src"),
        { recursive: true },
      );
      run(root, "doc", "--out", "site");
      await page.goto(pathToFileURL(join(root, "site/index.html")).href);
      assert.deepEqual(await page.locator("main .symbol > span").allTextContents(), [
        "pkg",
        "a",
        "c",
      ]);
      await page.locator('main a.symbol[href="a.html"]').click();
      await page.locator('main a.symbol[href="a/b.html"]').click();
      assert.equal(await page.locator("main h1").innerText(), "shop.a.b");
      const fonts = await page.evaluate(async () => {
        await document.fonts.ready;
        return [...document.fonts]
          .filter((face) => face.status === "loaded")
          .map((face) => face.family.replaceAll('"', ""));
      });
      assert.ok(fonts.includes("Inter") && fonts.includes("DM Mono"));
      assert.equal(await page.locator(".rail a").count(), 1);
      await page.locator('main a.symbol[href="b/struct.Counter.html"]').click();
      assert.equal(await page.locator("main h1").innerText(), "shop.a.b.Counter");
      await page.getByPlaceholder("Filter methods").fill("double");
      assert.equal(await page.locator("article[data-name]:visible").count(), 1);
      await page.getByPlaceholder("Filter methods").blur();
      await page.keyboard.press("/");
      await page.keyboard.type("Counter.get");
      await page.locator("#results a.hit").first().waitFor();
      await page.keyboard.press("Enter");
      await page.waitForURL("**/a/b/struct.Counter.html#Counter.get");
      await page.locator('article[data-name="get"]').waitFor();
      assert.ok(await page.locator('article[data-name="get"]').isVisible());
      // Serve the package page with the same site navigation and compiler
      // as std. The two middle examples need neither the package nor FsWrite.
      const facts = JSON.parse(await readFile(join(root, "site/data/a/b.json"), "utf8"));
      assert.deepEqual(
        facts.examples.map(
          (example: { repl: { capabilities: string[] } }) => example.repl.capabilities,
        ),
        [[], [], ["Console"], ["FsWrite"]],
      );
      assert.match(facts.examples[1].source, /use std\.cmp\.min\n\nn := 42/);
      const check = await exampleChecker(join(DIST, PLAYGROUND_APP_DIR, "assets"));
      assert.ok(check);
      for (const example of facts.examples) {
        example.linked = check(example);
      }
      assert.deepEqual(
        facts.examples.map((example: { linked: boolean }) => example.linked),
        [false, true, true, false],
      );
      const html = await readFile(join(root, "site/a/b.html"), "utf8");
      await page.route("**/std/a/b.html", (route) =>
        route.fulfill({
          contentType: "text/html",
          body: html.replace("<header>", "<header>" + siteNav(PAGES_BASE, true)),
        }),
      );
      await page.route("**/std/data/a/b.json", (route) => route.fulfill({ json: facts }));
      await page.goto(origin + PAGES_BASE + "std/a/b.html");
      const examples = page.locator(".reading .example");
      const pure = examples.nth(1);
      await pure.getByRole("button", { name: "Run in REPL" }).waitFor();
      const local = pure.locator('code [data-name="n"][data-bind]');
      assert.equal(await local.count(), 2);
      assert.equal(await local.first().isVisible(), false);
      assert.ok(await local.last().isVisible());
      await pure.getByRole("checkbox").press("Space");
      await local.first().waitFor();
      assert.ok(await local.first().isVisible());
      assert.equal(
        await local.first().getAttribute("data-bind"),
        await local.last().getAttribute("data-bind"),
      );
      assert.equal(await pure.locator("pre code").textContent(), facts.examples[1].source);
      assert.equal(await examples.first().locator(".run-example").count(), 0);
      assert.ok(
        await examples
          .first()
          .getByRole("button", { name: /^Copy (visible )?code/ })
          .isVisible(),
      );
      const runButton = examples.nth(2).getByRole("button", { name: "Run in REPL" });
      const panel = page.locator("#repl-panel");
      const echo = panel.locator(".repl-echo");
      assert.deepEqual(facts.examples[2].repl, {
        capabilities: ["Console"],
        input: [[0, 6, 0]],
      });
      assert.match(facts.examples[2].source, /\n\ngreet!\(\)$/);
      for (let attempt = 0; attempt < 2; attempt++) {
        const previous = attempt ? await echo.elementHandle() : null;
        await runButton.press("Enter");
        // Wait for replacement so the first result cannot satisfy the second Run.
        await previous?.waitForElementState("hidden");
        await panel.locator(".repl-out", { hasText: "hello from docs" }).waitFor();
        await panel.locator(".repl-status", { hasText: "REPL ready" }).waitFor();
        assert.equal(await echo.textContent(), facts.examples[2].source);
        assert.equal(await echo.locator(".repl-number").getAttribute("data-number"), "repl#1");
        assert.equal(await panel.locator(".repl-error").count(), 0);
      }
      assert.equal(await examples.last().locator(".run-example").count(), 0);
      assert.ok(
        await examples
          .last()
          .getByRole("button", { name: /^Copy (visible )?code/ })
          .isVisible(),
      );
    } finally {
      await page.close();
      await rm(scratch, { recursive: true, force: true });
    }
  });
  await step("lifecycle notices follow marked names in search and previews", async () => {
    const scratch = await mkdtemp(join(tmpdir(), "hd-doc-marks-"));
    const root = join(scratch, "shop");
    const [hd, ...args] = compilerCommand();
    const page = await browser.newPage();
    try {
      // cost: one hd new and one hd doc for the two-module lifecycle fixture.
      execFileSync(hd!, [...args, "new", "--lib", "--vcs", "none", "shop"], {
        cwd: scratch,
        timeout: 120000,
      });
      await cp(
        join(import.meta.dirname, "../crates/hd_doc/tests/fixtures/lifecycle"),
        join(root, "src"),
        { recursive: true },
      );
      // cost: render this package once, independent of the number of assertions.
      execFileSync(hd!, [...args, "doc", "--out", "site"], { cwd: root, timeout: 120000 });
      await page.route("**/std/pkg.html", (route) =>
        route.fulfill({ path: join(root, "site/pkg.html") }),
      );
      await page.route("**/std/data/pkg.json", (route) =>
        route.fulfill({ path: join(root, "site/data/pkg.json") }),
      );
      await page.route("**/std/data/search/*.json", (route) =>
        route.fulfill({
          path: join(
            root,
            "site/data/search",
            new URL(route.request().url()).pathname.split("/").at(-1)!,
          ),
        }),
      );
      await page.goto(origin + PAGES_BASE + "std/pkg.html");
      await page.locator('a.symbol[data-sym="shop.concat"]').focus();
      await page.locator("#tip .notice code", { hasText: "join" }).waitFor();
      await page.keyboard.press("Escape");
      await page.keyboard.press("/");
      const search = page.getByPlaceholder("Search declarations and methods");
      await search.fill("shop.");
      await page.locator("#results .hit s", { hasText: "shop.concat" }).waitFor();
      const rows = await page.locator("#results .hit").allTextContents();
      assert.ok(rows.some((row) => row.includes("shop.join")));
      assert.ok(
        rows.findIndex((row) => row.includes("shop.join")) <
          rows.findIndex((row) => row.includes("shop.concat")),
      );
      await search.fill("concat");
      await page.locator("#results .hit small", { hasText: "Deprecated" }).waitFor();
      await page.locator(".peek .notice code", { hasText: "join" }).waitFor();
      assert.equal(
        await page.locator(".peek .notice").textContent(),
        "Deprecated call join instead",
      );
      await search.fill("Draft");
      await page.locator("#results .hit small", { hasText: "Experimental" }).first().waitFor();
      await page.locator(".peek .notice", { hasText: "Experimental" }).waitFor();
      await search.fill("Draft.size");
      await page.locator(".peek .notice", { hasText: /^Deprecated$/ }).waitFor();
    } finally {
      await page.close();
      await rm(scratch, { recursive: true, force: true });
    }
  });
  await step("std names share a column and stack above summaries on phones", async () => {
    for (const path of ["std/index.html", "std/crypto.html", "std/prelude.html"]) {
      for (const colorScheme of ["light", "dark"] as const) {
        const { page } = await openPage(path, { width: 1440, colorScheme });
        await page.evaluate(() => document.fonts.ready.then(() => true));
        const rows = page.locator(".directory .symbol");
        assert.ok((await rows.count()) > 1, path);
        const offsets = await rows.evaluateAll((items) =>
          items.map((item) => item.querySelector(":scope > div")!.getBoundingClientRect().left),
        );
        assert.equal(new Set(offsets).size, 1, path);
        const name = rows.first().locator(":scope > span");
        const summary = rows.first().locator(":scope > div");
        assert.ok(offsets[0]! > (await name.boundingBox())!.x);
        await page.setViewportSize({ width: 390, height: 800 });
        const label = (await name.boundingBox())!;
        const description = (await summary.boundingBox())!;
        assert.equal(label.x, description.x, path);
        assert.ok(description.y >= label.y + label.height, path);
        await page.context().close();
      }
    }
  });
  await step("guide and spec share the site's local prose and code faces", async () => {
    for (const path of ["guide/learn-in-10-minutes.html", "spec/08-data-and-enums.html"]) {
      const { page } = await openPage(path);
      for (const [selector, family] of [
        ["body", "Inter"],
        ["h1", "Inter"],
        ["article code", "DM Mono"],
      ] as const) {
        const face = await page
          .locator(selector)
          .first()
          .evaluate((el) => getComputedStyle(el).fontFamily.split(",")[0]?.replaceAll('"', ""));
        assert.equal(face, family, path);
      }
      await page.context().close();
    }
  });
  await step("a large trait folds its methods inside its declaration block", async () => {
    const { page } = await openPage("std/iter/trait.Iterator.html");
    const decl = page.locator(".reading > pre.decl");
    const fold = decl.locator(".fold");
    const toggle = fold.locator("summary");
    assert.match(await toggle.innerText(), /^Show [0-9]+ methods$/);
    assert.doesNotMatch(await fold.innerText(), /fn next\(/);
    await toggle.click();
    assert.match(await toggle.innerText(), /^Hide [0-9]+ methods$/);
    // The methods render once the opening animation starts.
    await page.waitForFunction(() =>
      document
        .querySelector<HTMLElement>(".reading > pre.decl .fold")
        ?.innerText.includes("size_hint"),
    );
    assert.match(
      await fold.innerText(),
      /Required methods[\s\S]*fn next\([\s\S]*Provided methods[\s\S]*fn size_hint\(/,
    );
    await toggle.click();
    assert.equal(await fold.evaluate((node) => (node as HTMLDetailsElement).open), false);
    assert.equal(await decl.isVisible(), true);
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await decl.getByRole("button", { name: "Copy code" }).click();
    await decl.getByRole("button", { name: "Copied" }).waitFor();
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    assert.match(copied, /trait Iterator[\s\S]+fn next\(/);
    assert.doesNotMatch(copied, /(?:Show|Hide) [0-9]+ methods/);
    await page.context().close();
  });
  await step("std methods filter and page search reveal hidden targets", async () => {
    const { page } = await openPage("std/collections/struct.List.html", { width: 1440 });
    const list = page.locator(".reading");
    const rows = list.locator("article[data-name]");
    const count = await rows.count();
    assert.ok(count > 5);
    const loaded = await page.evaluate(async () => {
      await document.fonts.ready;
      const names = [];
      for (const face of document.fonts) {
        if (face.status === "loaded") {
          names.push(face.family.replaceAll('"', ""));
        }
      }
      return names;
    });
    assert.ok(loaded.includes("Inter") && loaded.includes("DM Mono"));
    assert.ok(await list.locator("pre.decl .copy").isVisible());
    assert.equal(await rows.locator(".signature").count(), count);
    assert.ok(await page.locator('.rail a[href="#List.push"]').isVisible());
    const filter = list.getByPlaceholder("Filter methods");
    await filter.fill("PuSH");
    assert.ok(await list.locator('article[data-name="push"]').isVisible());
    assert.ok(!(await list.locator('article[data-name="len"]').isVisible()));
    assert.equal(
      String(
        await list
          .locator("#jumps small")
          .evaluateAll((nodes) => nodes.reduce((sum, node) => sum + Number(node.textContent), 0)),
      ),
      String(await list.locator("article[data-name]:visible").count()),
    );
    await filter.fill("no such method");
    assert.ok(await list.getByRole("status").isVisible());
    await filter.blur();
    await page.keyboard.press("/");
    const search = page.getByPlaceholder("Search declarations and methods");
    assert.ok(await search.evaluate((input) => input === document.activeElement));
    await search.fill("List.len");
    await page.locator("#results a.hit").first().click();
    await page.waitForURL("**/struct.List.html#List.len");
    await list.locator('article[data-name="len"]').waitFor();
    assert.equal(await filter.inputValue(), "");
    assert.equal(
      String(
        await list
          .locator("#jumps small")
          .evaluateAll((nodes) => nodes.reduce((sum, node) => sum + Number(node.textContent), 0)),
      ),
      String(count),
    );
    await page.context().close();
  });
  await step("a jump on a long page glides within 500 ms, and the rail and dock ease", async () => {
    const { page } = await openPage("std/collections/struct.List.html", { ready: ".rail" });
    const jump = await page.evaluate(async () => {
      const links = [...document.querySelectorAll<HTMLAnchorElement>(".rail a[href^='#']")];
      const link = links.findLast((each) =>
        document.getElementById(decodeURIComponent(each.hash.slice(1))),
      )!;
      const start = performance.now();
      link.click();
      let last = scrollY;
      let settled = start;
      for (let calm = 0; calm < 6 && performance.now() - start < 3000;) {
        await new Promise((done) => requestAnimationFrame(done));
        if (Math.abs(scrollY - last) < 0.5) {
          calm++;
        } else {
          calm = 0;
          last = scrollY;
          settled = performance.now();
        }
      }
      return { ms: settled - start, top: scrollY, hash: location.hash, href: link.hash };
    });
    assert.ok(jump.top > 2000, `a long jump: ${jump.top}px`);
    assert.ok(jump.ms <= 550, `the glide took ${Math.round(jump.ms)} ms`);
    assert.equal(jump.hash, jump.href);
    const rail = await page
      .locator(".rail a")
      .first()
      .evaluate((link) => getComputedStyle(link));
    assert.match(rail.transitionProperty, /color/);
    assert.equal(rail.transitionDuration, "0.24s");
    await page.context().close();
    const site = await openPage("guide/learn-in-10-minutes.html", { ready: "#repl-toggle" });
    const dock = await site.page
      .locator("#repl-panel")
      .evaluate((panel) => getComputedStyle(panel).transitionProperty);
    assert.match(dock, /translate/);
    await site.page.context().close();
  });
  await step(
    "a phone's module menu opens and closes, and a linked method is the target",
    async () => {
      const { page } = await openPage("std/collections/struct.List.html", { ready: ".rail" });
      await page.setViewportSize({ width: 390, height: 800 });
      await page.click("header .menu");
      await page.locator("#side").waitFor({ state: "visible" });
      await page.click("#side .close");
      await page.locator("#side").waitFor({ state: "hidden" });
      await page.setViewportSize({ width: 1400, height: 900 });
      await page.locator(".rail a[href='#List.pop']").click();
      assert.equal(await page.evaluate(() => document.querySelector(":target")?.id), "List.pop");
      await page.context().close();
    },
  );
  async function atMethod() {
    const { page } = await openPage("std/collections/struct.List.html", {
      width: 1440,
      ready: "#density",
    });
    const method = page.locator('article[id="List.push"]');
    const top = await method.evaluate(async (article) => {
      await document.fonts.ready;
      const stack = [
        document.querySelector("header")!,
        document.querySelector("#toolbar")!,
        article.closest(".implBlock")!.querySelector(".grouphead")!,
      ];
      const line = stack.reduce((sum, el) => sum + el.getBoundingClientRect().height, 0) + 8;
      scrollBy({ top: article.getBoundingClientRect().top - line, behavior: "instant" });
      return line;
    });
    const checkPosition = async () => {
      const position = await method.evaluate((article) => article.getBoundingClientRect().top);
      assert.ok(Math.abs(position - top) <= 4, `push should be at ${top}, got ${position}`);
    };
    await checkPosition();
    return { page, method, checkPosition, filter: page.getByPlaceholder("Filter methods") };
  }
  await step("switching density keeps the method below the sticky impl heading", async () => {
    const { page, checkPosition } = await atMethod();
    for (const compact of [true, false]) {
      // Playwright's automatic scroll into view shifts this sticky control's
      // document before pointerdown. Click its actual viewport position.
      const button = await page.locator("#density").boundingBox();
      assert.ok(button);
      await page.mouse.click(button.x + button.width / 2, button.y + button.height / 2);
      assert.equal(await page.getAttribute("#density", "aria-pressed"), String(compact));
      await page.evaluate(async () => {
        await Promise.allSettled(document.getAnimations().map((animation) => animation.finished));
      });
      await checkPosition();
    }
    await page.context().close();
  });
  await step("clearing an empty method filter restores the reading position", async () => {
    const { page, method, checkPosition, filter } = await atMethod();
    for (const escape of [true, false]) {
      await filter.fill("zzzzzz");
      await method.waitFor({ state: "hidden" });
      if (escape) {
        await filter.press("Escape");
      } else {
        await page.getByRole("button", { name: "Clear the filter" }).click();
      }
      await method.waitFor();
      await checkPosition();
    }
    await page.context().close();
  });
  await step("a filter survives pending hashchanges from rapid rail clicks", async () => {
    const { page, method, filter } = await atMethod();
    await filter.evaluate(async (field: HTMLInputElement) => {
      // Enter the filter in the click task, before the browser dispatches hashchange.
      const clicks = ["push", "pop", "push", "pop", "push"];
      for (const name of clicks) {
        document.querySelector<HTMLAnchorElement>(`.rail a[href='#List.${name}']`)!.click();
      }
      field.value = "pop";
      field.dispatchEvent(new Event("input", { bubbles: true }));
      // Both directions repeat. Each browser event must consume just one click.
      for (const _click of clicks) {
        await new Promise<void>((done) =>
          window.addEventListener("hashchange", () => done(), { once: true }),
        );
      }
    });
    assert.equal(new URL(page.url()).hash, "#List.push");
    assert.equal(await filter.inputValue(), "pop");
    assert.ok(await method.isHidden());
    await page.locator('article[id="List.pop"]').waitFor();
    await page.context().close();
  });
  await step("search reveals a filtered method even at the current fragment", async () => {
    const { page, method, filter } = await atMethod();
    await page.locator(".rail a[href='#List.push']").click();
    await page.waitForURL("**/struct.List.html#List.push");
    await filter.fill("pop");
    await method.waitFor({ state: "hidden" });
    await page.click("button.search");
    await page.getByRole("combobox").fill("List.push");
    await page.locator("#results a.hit").first().waitFor();
    await page.keyboard.press("Enter");
    await method.waitFor({ timeout: 3000 });
    assert.equal(await filter.inputValue(), "");
    await page.waitForFunction(
      () => {
        const target = document.querySelector(":target");
        return (
          target?.id === "List.push" &&
          target.getBoundingClientRect().top < innerHeight &&
          target.getBoundingClientRect().top > 0
        );
      },
      undefined,
      { timeout: 3000 },
    );
    await page.context().close();
  });
  await step("history and direct fragment changes reveal filtered methods", async () => {
    const { page, method, filter } = await atMethod();
    const pop = page.locator('article[id="List.pop"]');
    await page.locator(".rail a[href='#List.push']").click();
    await page.locator(".rail a[href='#List.pop']").click();
    for (const [query, hidden, navigate] of [
      ["pop", method, () => page.goBack()],
      ["push", pop, () => page.goForward()],
      ["pop", method, () => page.goto(new URL("#List.push", page.url()).href)],
    ] as const) {
      await filter.fill(query);
      assert.ok(await hidden.isHidden());
      await navigate();
      await hidden.waitFor();
      assert.equal(await filter.inputValue(), "");
    }
    await page.context().close();
  });
  await step("directory filtering keeps outline rows and totals in sync", async () => {
    const { page } = await openPage("std/collections.html", { width: 1440 });
    const filter = page.getByPlaceholder("Filter declarations");
    const links = page.locator(".rail details > a:not([hidden])");
    const count = await links.count();
    assert.ok(count > 0);
    for (const query of ["map", "zzzzzzz", ""]) {
      await filter.fill(query);
      const rows = page.locator("a.symbol[data-name]:not([hidden])");
      const urls = (elements: Element[]) => elements.map((link) => link.getAttribute("href"));
      assert.deepEqual(await links.evaluateAll(urls), await rows.evaluateAll(urls));
      const sum = await page
        .locator(".rail details:not([hidden]) summary small")
        .evaluateAll((nodes) => nodes.reduce((sum, el) => sum + Number(el.textContent), 0));
      assert.equal(sum, await rows.count());
      assert.ok(await page.locator('.rail a[href="#doc-ownership"]').isVisible());
    }
    assert.equal(await links.count(), count);
    await page.context().close();
  });
  await step(
    "method filtering hides empty implementation outlines only while filtering",
    async () => {
      const { page } = await openPage("std/collections/struct.List.html", { width: 1440 });
      const empty = page.locator(".rail details:not(:has(> a))").first();
      await empty.waitFor();
      const filter = page.getByPlaceholder("Filter methods");
      await filter.fill("pop");
      assert.ok(await empty.isHidden());
      await filter.fill("");
      assert.ok(await empty.isVisible());
      await page.context().close();
    },
  );
  await step("search clears the active option and announces no matches", async () => {
    const { page } = await openPage("std/index.html");
    await page.click("button.search");
    const box = page.getByRole("combobox");
    await box.fill("push");
    await page.locator("#result-1").waitFor();
    await box.press("ArrowDown");
    assert.equal(await box.getAttribute("aria-activedescendant"), "result-1");
    for (const text of ["", "[[[", "zzzzzzzzzz"]) {
      await box.fill(text);
      await page.locator("#results .hit").first().waitFor({ state: "detached" });
      assert.equal(await box.getAttribute("aria-activedescendant"), null);
      if (text) {
        await page
          .locator("#search [role=status]")
          .filter({ hasText: text === "[[[" ? /Finish/ : /No matching/ })
          .waitFor({ state: "attached" });
      }
    }
    await page.context().close();
  });
  await step("Escape dismisses a hovered preview without stealing focus", async () => {
    const { page } = await openPage("std/meta/struct.FieldRecord.html");
    const trigger = page.locator('pre.decl a[data-sym="std.meta.Member"]').first();
    await trigger.hover();
    await page.locator("#tip").waitFor();
    await page.keyboard.press("Escape");
    await page.locator("#tip").waitFor({ state: "hidden" });
    assert.ok(!(await trigger.evaluate((el) => el === document.activeElement)));
    await page.context().close();
  });
  await step("mobile package link has a name with the wordmark hidden", async () => {
    const { page } = await openPage("std/index.html", { width: 390 });
    assert.ok(
      await page
        .locator("header")
        .getByRole("link", { name: "std index", exact: true })
        .isVisible(),
    );
    await page.context().close();
  });
  await step("search prefers an exact spelling over a case-insensitive match", async () => {
    const { page } = await openPage("std/index.html");
    await page.click("button.search");
    for (const [text, href] of [
      ["List", "struct.List.html"],
      ["Field", "type.Field.html"],
    ] as const) {
      await page.getByRole("combobox").fill(text);
      await page
        .locator("#result-0")
        .filter({ hasText: new RegExp(text, "i") })
        .waitFor();
      assert.ok((await page.getAttribute("#result-0", "href"))?.endsWith(href));
    }
    await page.context().close();
  });
  await step("sleep distinguishes this task's deadline from the earliest wake-up", async () => {
    const { page } = await openPage("std/time/fn.sleep.html");
    assert.match(
      await page.locator(".reading").innerText(),
      /earliest\s+pending deadline.*own\s+deadline/s,
    );
    await page.context().close();
  });
  await step("Iterator explains how flat_map handles empty inputs", async () => {
    const { page } = await openPage("std/iter/trait.Iterator.html");
    const method = page.locator('article[id="Iterator.flat_map"]');
    assert.match(await method.innerText(), /empty iterables/i);
    assert.match(await method.locator(".example").innerText(), /assert_equal/);
    await method.getByRole("button", { name: "Run in REPL" }).press("Enter");
    await page.locator("#repl-panel .repl-echo", { hasText: "flat_map" }).waitFor();
    await page.locator("#repl-panel .repl-status", { hasText: "REPL ready" }).waitFor();
    assert.equal(await page.locator("#repl-panel .repl-error").count(), 0);
    await page.context().close();
  });
  await step("List.insert gives queue advice once", async () => {
    const { page } = await openPage("std/collections/struct.List.html");
    const insert = await page.locator('article[id="List.insert"]').innerText();
    assert.equal(insert.match(/Deque/g)?.length, 1);
    await page.context().close();
  });
  await step("Field shows how to borrow the member", async () => {
    const { page } = await openPage("std/meta/type.Field.html");
    assert.match(await page.locator(".reading").innerText(), /field\.get\(value\)/);
    await page.context().close();
  });
  await docExampleSteps(step, openPage);
  // The reading area cross-fades (owner, 2026-12-22): the old page stays
  // painted while the new one fades in, so no frame shows an empty area.
  await step("soft navigation cross-fades the reading area", async () => {
    const { page } = await openPage("std/collections.html", { width: 1440 });
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const oldLayer = await page.evaluate(async () => {
      const root = document.documentElement;
      const ready = new Promise<string>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("missing page transition")), 4000);
        document.addEventListener("animationstart", (event) => {
          if (event.pseudoElement === "::view-transition-new(page)") {
            clearTimeout(timer);
            resolve(getComputedStyle(root, "::view-transition-old(page)").display);
          }
        });
      });
      document
        .querySelector<HTMLAnchorElement>('a.symbol[href="collections/struct.List.html"]')!
        .click();
      return ready;
    });
    assert.equal(oldLayer, "block");
    await page.waitForURL("**/struct.List.html");
    await page.evaluate(async () => {
      await Promise.allSettled(
        document
          .getAnimations()
          .filter((animation) =>
            (animation.effect as KeyframeEffect)?.pseudoElement?.startsWith("::view-transition"),
          )
          .map((animation) => animation.finished),
      );
    });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goBack();
    await page.locator('a.symbol[href="collections/struct.List.html"]').waitFor();
    assert.equal(
      await page.evaluate(() =>
        document
          .getAnimations()
          .some((animation) =>
            (animation.effect as KeyframeEffect)?.pseudoElement?.startsWith("::view-transition"),
          ),
      ),
      false,
    );
    await page.context().close();
  });
  await step(
    "an item page has one heavy element, its title, and highlighted inline code",
    async () => {
      const { page } = await openPage("std/ops/fn.num_suffix.html", { ready: ".reading h1" });
      const scale = await page.evaluate(() => {
        const at = (selector: string): string => {
          const style = getComputedStyle(document.querySelector(selector)!);
          return `${style.fontSize} ${style.fontWeight}`;
        };
        return {
          title: at(".reading h1"),
          prefix: at(".reading h1 .ns"),
          summary: at(".reading h1 + p"),
          body: at(".reading > p:last-of-type"),
          code: at(".reading li code"),
          signature: at("pre.decl.signature"),
          lineHeight: getComputedStyle(document.querySelector(".reading")!).lineHeight,
        };
      });
      assert.deepEqual(scale, {
        title: "32px 650",
        prefix: "32px 400",
        summary: "17.2px 400",
        body: "16px 400",
        code: "14.4px 450",
        signature: "15.2px 400",
        lineHeight: "28px",
      });
      assert.ok((await page.locator(".reading p code .tok.ty").count()) > 0);
      await page.context().close();
    },
  );
  await step("an old module anchor opens the item's page", async () => {
    const { page } = await openPage("std/collections.html#List.push");
    await page.waitForURL("**/collections/struct.List.html#List.push");
    await page.context().close();
  });
  await step("site and std docs share the selected theme in both directions", async () => {
    const { page } = await openPage("", { colorScheme: "light", width: 1280 });
    await page.click(".theme-toggle");
    // The themes cross-fade, so the new one applies a frame after the click.
    await page.locator('html[data-theme="dark"]').waitFor({ state: "attached" });
    const dark = await assertBackgroundToken(page.locator("body"), "--bg", "dark");
    await page.goto(`${origin}${PAGES_BASE}std/path.html`);
    assert.equal(await assertBackgroundToken(page.locator("body"), "--bg", "dark"), dark);
    await page.getByRole("button", { name: "Switch to the light theme" }).click();
    await page.locator('html[data-theme="light"]').waitFor({ state: "attached" });
    const light = await assertBackgroundToken(page.locator("body"), "--bg", "light");
    await page.goto(`${origin}${PAGES_BASE}`);
    assert.equal(await page.locator("html").getAttribute("data-theme"), "light");
    assert.equal(await assertBackgroundToken(page.locator("body"), "--bg", "light"), light);
    await page.context().close();
  });

  await step("std module pages fit both themes and phones", async () => {
    for (const colorScheme of ["light", "dark"] as const) {
      const { page } = await openPage("std/path.html", { colorScheme, width: 1440 });
      for (const name of ["path", "archive", "collections"]) {
        await page.goto(`${origin}${PAGES_BASE}std/${name}.html`);
        assert.equal(await page.locator("main h1").textContent(), "std." + name);
        assert.ok(await page.locator(".rail").isVisible());
        assert.equal(await page.locator(".side a.active").textContent(), name);
        await page.setViewportSize({ width: 390, height: 800 });
        assert.ok(!(await page.locator(".rail").isVisible()));
        assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
        await page.setViewportSize({ width: 1440, height: 800 });
      }
      await page.context().close();
    }
  });
  await step("std remains navigable without scripting", async () => {
    const context = await browser.newContext({
      javaScriptEnabled: false,
      viewport: { width: 1440, height: 800 },
    });
    const page = await context.newPage();
    await page.goto(`${origin}${PAGES_BASE}std/collections.html`);
    await page.locator("a.symbol#List").click();
    await page.waitForURL("**/collections/struct.List.html");
    await page.locator('.rail a[href="#List.push"]').click();
    await page.locator("article:target").waitFor();
    assert.equal(await page.locator(".filter input:visible").count(), 0);
    await context.close();
  });
  await step("the module tree opens the current branch and keeps the parent link", async () => {
    const { page } = await openPage("std/index.html");
    const side = page.locator("aside.side");
    const archive = side.locator("details", {
      has: page.locator(":scope > summary > a", { hasText: /^archive$/ }),
    });
    const summary = archive.locator(":scope > summary");
    assert.equal(await archive.getAttribute("open"), null);
    const box = (await summary.boundingBox())!;
    await summary.click({ position: { x: box.width - 8, y: box.height / 2 } });
    await archive.getByRole("link", { name: "tar", exact: true }).click();
    await page.waitForURL(`${origin}${PAGES_BASE}std/archive/tar.html`);
    assert.equal(await archive.evaluate((element) => element.hasAttribute("open")), true);
    assert.equal(await archive.locator('[aria-current="page"]').textContent(), "tar");
    assert.equal(await side.locator('a[href*="_internal"]').count(), 0);
    await summary.getByRole("link").click();
    await page.waitForURL(`${origin}${PAGES_BASE}std/archive.html`);
    await page.context().close();
  });
  await step("whole programs link to the playground, snippets get Try in REPL", async () => {
    const { page, workers } = await openPage("guide/learn-in-10-minutes.html");
    const snippet = page.locator(".code-block", { hasText: "fn greet(name: string)" }).first();
    await snippet.hover();
    assert.equal(await snippet.locator(".try-repl").isVisible(), true);
    assert.equal(await page.locator("#repl-toggle").isVisible(), true);
    const program = page.locator(".code-block", { hasText: "pub fn main!()" }).first();
    const link = program.locator("a.try-playground");
    assert.equal(await link.textContent(), "Open in playground");
    assert.match((await link.getAttribute("href")) ?? "", /playground\.html#code=/);
    assert.deepEqual(workers, [], "the REPL's worker loads only when the panel opens");
    await page.context().close();
  });
  await step("spec rule IDs, callouts, and error examples fit light, dark, and phone", async () => {
    const views = [
      ["light", 1280],
      ["dark", 1280],
      ["light", 375],
      ["dark", 375],
    ] as const;
    for (const [colorScheme, width] of views) {
      const { page } = await openPage("spec/08-data-and-enums.html#r-data.embed.width", {
        colorScheme,
        width,
      });
      const view = `${colorScheme} at ${width}px`;
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      assert.equal(overflow, 0, `${view}: no horizontal page scroll`);
      const target = page.locator("#r-data\\.embed\\.width");
      assert.ok(await target.evaluate((node) => node.matches(":target")), `${view}: rule anchor`);
      assert.equal(await target.textContent(), "data.embed.width");
      // A rule ID never covers its rule's text.
      const item = page.locator("li", { has: page.locator("#r-data\\.field\\.unique") });
      const [chip, text] = await item.evaluate((node) => {
        const anchor = node.querySelector(".rule-id")!.getBoundingClientRect();
        const range = document.createRange();
        range.setStart(node.lastChild!, 0);
        range.setEnd(node.lastChild!, 1);
        return [anchor.toJSON(), range.getBoundingClientRect().toJSON()];
      });
      assert.ok(
        chip.right <= text.left || chip.left >= text.right || chip.bottom <= text.top,
        `${view}: the rule ID does not overlap the rule`,
      );
      const tint = await page
        .locator(".line-error")
        .first()
        .evaluate((node) => getComputedStyle(node).backgroundColor);
      assert.notEqual(tint, "rgba(0, 0, 0, 0)", `${view}: error lines are tinted`);
      const label = page.locator(".error-example .example-label").first();
      assert.equal(await label.textContent(), "Error example");
      const why = page.locator("blockquote.callout-why").first();
      const [border, text2] = await why.evaluate((node) => [
        getComputedStyle(node).borderLeftColor,
        getComputedStyle(node).color,
      ]);
      assert.notEqual(border, text2, `${view}: the Why callout has an accent border`);
      if (SCREENSHOTS) {
        const name = `spec-rules-${colorScheme}-${width}`;
        await page.screenshot({ path: join(SCREENSHOTS, `${name}-limits.png`) });
        await page.locator("#fields").scrollIntoViewIfNeeded();
        await page.evaluate(() => window.scrollBy(0, -70));
        await page.screenshot({ path: join(SCREENSHOTS, `${name}-fields.png`) });
      }
      // A footnote reference is small, and the notes at the page end are muted.
      const ref = page.locator(".callout-note sup.footnote-ref a").first();
      const [refSize, textSize] = await ref.evaluate((node) => [
        Number.parseFloat(getComputedStyle(node).fontSize),
        Number.parseFloat(getComputedStyle(node.closest("p")!).fontSize),
      ]);
      assert.ok(refSize < textSize, `${view}: the footnote reference is smaller than its text`);
      const [noteColor, bodyColor] = await page
        .locator("section.footnotes")
        .evaluate((node) => [getComputedStyle(node).color, getComputedStyle(document.body).color]);
      assert.notEqual(noteColor, bodyColor, `${view}: the footnotes are muted`);
      await ref.click();
      const note = page.locator("#fn-miku");
      assert.ok(await note.evaluate((node) => node.matches(":target")), `${view}: note target`);
      if (SCREENSHOTS) {
        await page.screenshot({
          path: join(SCREENSHOTS, `spec-rules-${colorScheme}-${width}-footnotes.png`),
        });
      }
      await note.locator(".footnote-backref").click();
      assert.ok(await ref.evaluate((node) => node.matches(":target")), `${view}: back-link target`);
      await page.context().close();
    }
  });
  await step("the landing page fits a phone, and its menu and theme toggle work", async () => {
    const { page } = await openPage("index.html", { width: 375 });
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    assert.equal(overflow, 0, "no horizontal page scroll");
    assert.equal(await page.locator(".topnav").isVisible(), false);
    await page.click(".menu-button");
    const sidebar = page.locator("#sidebar");
    const spec = sidebar.locator("details.nav-section", {
      has: page.locator(":scope > summary", { hasText: /^Spec$/ }),
    });
    const overview = spec.locator(":scope > ul > li > a", { hasText: /^Overview$/ });
    await spec.locator(":scope > summary").click();
    await overview.waitFor({ state: "visible" });
    assert.equal(await overview.getAttribute("href"), `${PAGES_BASE}spec/`);
    await page.keyboard.press("Escape");
    const body = page.locator("body");
    const light = await assertBackgroundToken(body, "--bg", "light");
    await page.click(".theme-toggle");
    await page.locator('html[data-theme="dark"]').waitFor({ state: "attached" });
    const dark = await assertBackgroundToken(body, "--bg", "dark");
    assert.notEqual(light, dark, "the toggle changes the background");
    assert.equal(await page.evaluate(() => localStorage.getItem("hd-theme")), "dark");
    await page.reload();
    assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    assert.equal(await assertBackgroundToken(body, "--bg", "dark"), dark, "the choice persists");
    if (SCREENSHOTS) {
      await page.screenshot({ path: join(SCREENSHOTS, "home-phone-dark.png") });
    }
    await page.context().close();
  });

  await step("the tour runs a page, keeps edits, resets, and moves between pages", async () => {
    const home = await openPage("index.html");
    await home.page.locator(".hero-actions a", { hasText: "Take the tour" }).click();
    await home.page.waitForURL(`${origin}${PAGES_BASE}tour/`);
    await home.page.locator(".topnav a[aria-current=page]", { hasText: "Tour" }).waitFor();
    await home.page.locator(".tour-index a").first().click();
    await home.page.waitForURL(`${origin}${PAGES_BASE}tour/1-hello/`);
    await home.page.context().close();

    const { page, workers } = await openPage("tour/1-hello/", { ready: "#tour-editor .cm-editor" });
    const output = page.locator("#tour-output");
    await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
    assert.deepEqual(workers, [`${origin}${PAGES_BASE}${PLAYGROUND_APP_DIR}/assets/worker.js`]);
    await page.click("#tour-run");
    await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
    assert.equal(await output.locator(".stdout").textContent(), "A day has 1440 minutes\n");
    assert.equal(
      await page.locator("#sidebar .tour-contents a[aria-current=page]").textContent(),
      "1Hello",
      "the contents mark the current page",
    );

    await page.locator(".tour-pager a[rel=next]").click();
    await page.waitForURL(`${origin}${PAGES_BASE}tour/2-values-and-bindings/`);
    await page.locator("#tour-editor .cm-editor").waitFor();
    // Increase the number of boxes from three to five, as a reader would.
    await page.locator(".cm-line", { hasText: "box_count := 3" }).click();
    await page.keyboard.press("End");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("5");
    await page.keyboard.press("Control+Enter");
    await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
    assert.equal(await output.locator(".stdout").textContent(), "5 items cost 6000 cents\n");

    // The edit survives a reload; Reset brings back the original.
    await page.reload();
    await page.locator(".cm-line", { hasText: "box_count := 5" }).waitFor();
    const savedEdit = await page.evaluate(() => {
      const key = `hd-tour:${document.getElementById("tour-editor")!.dataset.tourKey!}`;
      return { key, value: localStorage.getItem(key)! };
    });
    const parsedEdit = JSON.parse(savedEdit.value) as Record<string, unknown>;
    assert.equal(typeof parsedEdit.originalHash, "string");
    assert.match(parsedEdit.code as string, /box_count := 5/);
    await page.click("#tour-reset");
    await page.locator(".cm-line", { hasText: "box_count := 3" }).waitFor();
    await page.evaluate(({ key, value }) => {
      const stale = JSON.parse(value) as { originalHash: string };
      stale.originalHash = "an-older-lesson";
      localStorage.setItem(key, JSON.stringify(stale));
    }, savedEdit);
    await page.reload();
    await page.locator(".cm-line", { hasText: "box_count := 3" }).waitFor();
    assert.equal(
      await page.evaluate((key) => localStorage.getItem(key), savedEdit.key),
      null,
      "an edit from an older lesson version is dropped",
    );
    await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
    await page.click("#tour-run");
    await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
    assert.equal(await output.locator(".stdout").textContent(), "3 items cost 3600 cents\n");
    await page.reload();
    await page.locator(".cm-line", { hasText: "box_count := 3" }).waitFor();

    // The page's edit turns the reassignable binding into a fixed one.
    await page.locator(".cm-line", { hasText: "let quantity = +0" }).click();
    await page.keyboard.press("Home");
    await page.keyboard.press("Shift+End");
    await page.keyboard.type("quantity := +0");
    await page.click("#tour-run");
    await output.locator(".outcome.failed").waitFor({ timeout: FIRST_REPLY_MS });
    assert.equal(
      await output.locator(".diagnostic .code").textContent(),
      "non-reassignable-binding",
    );
    await page.click("#tour-reset");

    // Alt+Left goes back a page when the focus is outside the editor.
    await page.locator("h1").click();
    await page.keyboard.press("Alt+ArrowLeft");
    await page.waitForURL(`${origin}${PAGES_BASE}tour/1-hello/`);
    await page.keyboard.press("Alt+ArrowRight");
    await page.waitForURL(`${origin}${PAGES_BASE}tour/2-values-and-bindings/`);
    if (SCREENSHOTS) {
      await page.screenshot({ path: join(SCREENSHOTS, "tour-desktop.png") });
    }
    await page.context().close();
  });

  await step("a tour page fits a phone in light and dark", async () => {
    for (const colorScheme of ["light", "dark"] as const) {
      const { page } = await openPage("tour/1-hello/", {
        colorScheme,
        width: 375,
        ready: "#tour-editor .cm-editor",
      });
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      assert.equal(overflow, 0, `${colorScheme}: no horizontal page scroll`);
      const editor = await page.locator(".split-aside").boundingBox();
      assert.ok(
        editor && editor.width <= 375 && editor.height >= 300,
        `${colorScheme}: editor box`,
      );
      await assertBackgroundToken(page.locator(".tour-code .cm-editor"), "--bg-code", colorScheme);
      await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
      await page.click("#tour-run");
      await page.locator("#tour-output .outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
      if (SCREENSHOTS) {
        await page.locator(".split-aside").scrollIntoViewIfNeeded();
        await page.screenshot({ path: join(SCREENSHOTS, `tour-phone-${colorScheme}.png`) });
      }
      await page.context().close();
    }
  });

  await step("a tour page's long code lines scroll inside their block on a phone", async () => {
    const { page } = await openPage("tour/11-typed-errors/", { width: 375 });
    const fit = await page.evaluate(() => ({
      overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      prose: document.querySelector(".split-prose")!.getBoundingClientRect().right,
      longest: Math.max(
        ...[...document.querySelectorAll(".split-prose pre")].map((pre) => pre.scrollWidth),
      ),
    }));
    assert.ok(fit.longest > 375, "the page has a code line wider than a phone");
    assert.equal(fit.overflow, 0, "no horizontal page scroll");
    assert.ok(fit.prose <= 375, "the prose stays inside the viewport");
    await page.context().close();
  });

  await step("a tour page with tests has a Test button, and wrapped lines hang", async () => {
    const { page } = await openPage("tour/15-requirements/", {
      width: 375,
      ready: "#tour-editor .cm-editor",
    });
    const output = page.locator("#tour-output");
    await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
    await page.click("#tour-test");
    await output.locator(".outcome.passed", { hasText: "1 test passed" }).waitFor({
      timeout: FIRST_REPLY_MS,
    });
    await page.click("#tour-run");
    await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
    assert.equal(await output.locator(".stdout").textContent(), "Hello, Ada\n");

    // A wrapped line hangs one step under its own indentation: 8 spaces + 4.
    const hang = await page
      .locator(".cm-line", { hasText: "assert_equal(console.output()" })
      .evaluate((line) => {
        const style = getComputedStyle(line);
        const rows = Math.round(line.getBoundingClientRect().height / parseFloat(style.lineHeight));
        return {
          padding: parseFloat(style.paddingLeft),
          indent: parseFloat(style.textIndent),
          rows,
        };
      });
    assert.ok(hang.rows > 1, "the long assertion line wraps in the editor column");
    assert.ok(hang.indent < 0 && Math.abs(hang.padding + hang.indent - 6) < 0.5, "hang");
    await page.context().close();

    // A page with only tests has no Run button, and Ctrl+Enter tests.
    const tests = await openPage("tour/13-tests/", { ready: "#tour-editor .cm-editor" });
    assert.equal(await tests.page.locator("#tour-run").count(), 0, "no Run button");
    await tests.page.locator("#tour-status", { hasText: "Ready" }).waitFor({
      timeout: FIRST_REPLY_MS,
    });
    await tests.page.locator("h1").click();
    await tests.page.keyboard.press("Control+Enter");
    await tests.page
      .locator("#tour-output .outcome.passed", { hasText: "4 tests passed" })
      .waitFor({ timeout: FIRST_REPLY_MS });
    await tests.page.context().close();
  });

  await step(
    "a tour page with several files shows a tab per file and runs them together",
    async () => {
      const { page } = await openPage("tour/14-modules/", { ready: "#tour-editor .cm-editor" });
      const output = page.locator("#tour-output");
      const tab = (name: string) => page.locator(".tour-tab", { hasText: name });
      assert.equal(await tab("main.hd").getAttribute("aria-selected"), "true");
      await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
      await page.click("#tour-run");
      await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
      assert.equal(await output.locator(".stdout").textContent(), "total: 4149 cents\n");

      // Break pricing.hd: its fee becomes a string.
      await tab("pricing.hd").click();
      assert.equal(await tab("pricing.hd").getAttribute("aria-selected"), "true");
      await page.locator(".cm-line", { hasText: "if subtotal >= 5000: 0 else: 499" }).click();
      await page.keyboard.press("End");
      for (let index = 0; index < 3; index += 1) {
        await page.keyboard.press("Backspace");
      }
      await page.keyboard.type('"free"');
      await tab("main.hd").click();
      await page.locator(".cm-line", { hasText: "use pkg.pricing.{Line, total}" }).waitFor();
      await page.click("#tour-run");
      await output.locator(".outcome.failed").waitFor({ timeout: FIRST_REPLY_MS });
      const location = await output.locator(".diagnostic .location").first().textContent();
      assert.match(location ?? "", /^src\/pricing\.hd:/);
      // The diagnostic's jump opens the file it is in.
      await output.locator(".diagnostic .jump").first().click();
      assert.equal(await tab("pricing.hd").getAttribute("aria-selected"), "true");

      // Each file's edit survives a reload; Reset restores every file.
      await page.reload();
      await page.locator("#tour-editor .cm-editor").waitFor();
      await tab("pricing.hd").click();
      await page.locator(".cm-line", { hasText: 'else: "free"' }).waitFor();
      await page.click("#tour-reset");
      assert.equal(await tab("main.hd").getAttribute("aria-selected"), "true");
      await tab("pricing.hd").click();
      await page.locator(".cm-line", { hasText: "else: 499" }).waitFor();
      await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
      await page.click("#tour-run");
      await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
      await page.context().close();
    },
  );

  await step("the Playground link opens the playground with the code it carries", async () => {
    const home = await openPage("index.html");
    await home.page.locator(".topnav a", { hasText: "Playground" }).click();
    await home.page.waitForURL(`${origin}${PAGES_BASE}${PLAYGROUND_PAGE}`);
    await home.page.context().close();
    const source = 'pub fn main() -> void $ Console:\n    println("from the site")\n';
    const hash = `#code=${encodeBase64Url(source)}`;
    const { page } = await openPage(`${PLAYGROUND_PAGE}${hash}`);
    const frame = page.frameLocator("#playground-frame");
    await frame.getByText("Compiler ready").waitFor({ timeout: FIRST_REPLY_MS });
    const app = `${PAGES_BASE}${PLAYGROUND_APP_DIR}/${hash}`;
    // The page has no title bar; the framed app's Full screen link carries the code.
    assert.equal(await page.locator(".sidebar").isVisible(), false);
    assert.equal(await frame.locator("#fullscreen").getAttribute("href"), `${origin}${app}`);
    await frame.locator("#run").click();
    await frame.locator(".outcome.passed").waitFor();
    assert.equal(await frame.locator(".stdout").textContent(), "from the site\n");
    await page.context().close();
  });

  await playgroundSteps({
    browser,
    origin,
    base: `${PAGES_BASE}${PLAYGROUND_APP_DIR}/`,
    step,
    screenshots: SCREENSHOTS,
  });
  await replSteps({
    browser,
    origin,
    siteBase: PAGES_BASE,
    base: `${PAGES_BASE}${PLAYGROUND_APP_DIR}/`,
    step,
  });
  console.log(`${passed} passed`);
} finally {
  await browser.close();
  server.close();
}
