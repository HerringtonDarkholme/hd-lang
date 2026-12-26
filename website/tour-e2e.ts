// The tour's end-to-end steps, which `pnpm run website:e2e` (website/e2e.ts)
// runs after the site's: a page's editor runs, keeps and resets its code,
// alone and in a package, on a desktop and on a phone, and the site's
// Playground link carries its code.

import assert from "node:assert/strict";
import { join } from "node:path";

import type { Page } from "playwright-core";

import { encodeBase64Url } from "./playground/src/share.ts";
import { assertBackgroundToken } from "./playground/test/theme.ts";
import { PLAYGROUND_APP_DIR, PLAYGROUND_PAGE } from "./src/pages.ts";

/** How long the first run may take: it waits for the worker to load the compiler. */
const FIRST_REPLY_MS = 60_000;

interface Opened {
  readonly page: Page;
  /** URLs of the worker scripts the page has requested so far. */
  readonly workers: string[];
}

/** Opens a page of the site at its path below the site's base. */
export type OpenPage = (
  path: string,
  options?: {
    readonly colorScheme?: "light" | "dark";
    readonly width?: number;
    /** The selector that appears once the page is ready. */
    readonly ready?: string;
  },
) => Promise<Opened>;

interface TourE2e {
  readonly openPage: OpenPage;
  /** The origin serving the site, such as `http://127.0.0.1:4173`. */
  readonly origin: string;
  /** The site's base path, such as `/hd-lang/`. */
  readonly siteBase: string;
  readonly step: (name: string, body: () => Promise<void>) => Promise<void>;
  /** A directory for screenshots, when set. */
  readonly screenshots?: string;
}

export async function tourSteps(options: TourE2e): Promise<void> {
  const { openPage, origin, siteBase, step, screenshots } = options;

  await step("the tour runs a page, keeps edits, resets, and moves between pages", async () => {
    const home = await openPage("index.html");
    await home.page.locator(".hero-actions a", { hasText: "Take the tour" }).click();
    await home.page.waitForURL(`${origin}${siteBase}tour/`);
    await home.page.locator(".topnav a[aria-current=page]", { hasText: "Tour" }).waitFor();
    await home.page.locator(".tour-index a").first().click();
    await home.page.waitForURL(`${origin}${siteBase}tour/1-hello/`);
    await home.page.context().close();

    const { page, workers } = await openPage("tour/1-hello/", { ready: "#tour-editor .cm-editor" });
    const output = page.locator("#tour-output");
    await page.locator("#tour-status", { hasText: "Ready" }).waitFor({ timeout: FIRST_REPLY_MS });
    assert.deepEqual(workers, [`${origin}${siteBase}${PLAYGROUND_APP_DIR}/assets/worker.js`]);
    await page.click("#tour-run");
    await output.locator(".outcome.passed").waitFor({ timeout: FIRST_REPLY_MS });
    assert.equal(await output.locator(".stdout").textContent(), "A day has 1440 minutes\n");
    assert.equal(
      await page.locator("#sidebar .tour-contents a[aria-current=page]").textContent(),
      "1Hello",
      "the contents mark the current page",
    );

    await page.locator(".tour-pager a[rel=next]").click();
    await page.waitForURL(`${origin}${siteBase}tour/2-values-and-bindings/`);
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
    await page.waitForURL(`${origin}${siteBase}tour/1-hello/`);
    await page.keyboard.press("Alt+ArrowRight");
    await page.waitForURL(`${origin}${siteBase}tour/2-values-and-bindings/`);
    if (screenshots) {
      await page.screenshot({ path: join(screenshots, "tour-desktop.png") });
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
      if (screenshots) {
        await page.locator(".split-aside").scrollIntoViewIfNeeded();
        await page.screenshot({ path: join(screenshots, `tour-phone-${colorScheme}.png`) });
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
    await home.page.waitForURL(`${origin}${siteBase}${PLAYGROUND_PAGE}`);
    await home.page.context().close();
    const source = 'pub fn main() -> void $ Console:\n    println("from the site")\n';
    const hash = `#code=${encodeBase64Url(source)}`;
    const { page } = await openPage(`${PLAYGROUND_PAGE}${hash}`);
    const frame = page.frameLocator("#playground-frame");
    await frame.getByText("Compiler ready").waitFor({ timeout: FIRST_REPLY_MS });
    const app = `${siteBase}${PLAYGROUND_APP_DIR}/${hash}`;
    // The page has no title bar; the framed app's Full screen link carries the code.
    assert.equal(await page.locator(".sidebar").isVisible(), false);
    assert.equal(await frame.locator("#fullscreen").getAttribute("href"), `${origin}${app}`);
    await frame.locator("#run").click();
    await frame.locator(".outcome.passed").waitFor();
    assert.equal(await frame.locator(".stdout").textContent(), "from the site\n");
    await page.context().close();
  });
}
