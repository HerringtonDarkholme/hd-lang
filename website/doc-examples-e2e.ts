// Browser checks for generated examples and their actions.
import assert from "node:assert/strict";
import type { Page } from "playwright-core";

export async function docExampleSteps(
  step: (name: string, body: () => Promise<void>) => Promise<void>,
  openPage: (
    path: string,
    options?: { width?: number; colorScheme?: "dark" | "light" },
  ) => Promise<{ page: Page }>,
): Promise<void> {
  await step(
    "wrapped example lines hang without splitting operators or changing copied source",
    async () => {
      for (const path of ["task/fn.retry", "archive/zip"]) {
        const { page } = await openPage("std/" + path + ".html", { width: 390 });
        await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
        await page.evaluate(() => document.fonts.ready);
        const example = page.locator(".reading .example").first();
        const code = example.locator("pre code");
        const original = await page.evaluate(async (name) => {
          const response = await fetch("../data/" + name + ".json");
          return (await response.json()).examples[0].source as string;
        }, path);
        const check = async () =>
          code.evaluate((block) => {
            let arrows = 0;
            let wraps = 0;
            const range = document.createRange();
            for (const op of block.querySelectorAll(".tok")) {
              if (op.textContent !== "->" || !op.getClientRects().length) {
                continue;
              }
              arrows++;
              const text = op.firstChild!;
              range.setStart(text, 0);
              range.setEnd(text, 1);
              const top = range.getBoundingClientRect().top;
              range.setStart(text, 1);
              range.setEnd(text, 2);
              if (range.getBoundingClientRect().top !== top) {
                throw new Error("split arrow");
              }
            }
            for (const line of block.querySelectorAll(".line")) {
              const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
              const rows = new Map<number, number>();
              for (let node = walker.nextNode(); node; node = walker.nextNode()) {
                range.selectNodeContents(node);
                for (const rect of range.getClientRects()) {
                  if (rect.width > 0 && !rows.has(rect.top)) {
                    rows.set(rect.top, rect.left);
                  }
                }
              }
              const [first, ...rest] = rows.values();
              for (const start of rest) {
                if (start <= first!) {
                  throw new Error("missing hanging indent");
                }
                wraps++;
              }
            }
            return { arrows, wraps };
          });
        const metrics = await check();
        if (path.includes("retry")) {
          assert.ok(metrics.arrows > 0);
        }
        assert.ok(metrics.wraps > 0, path);
        const toggle = example.getByRole("checkbox");
        if (await toggle.count()) {
          await toggle.press("Space");
          await example.locator(".allcode input:checked").waitFor({ state: "attached" });
          await example.evaluate(async (node) => {
            await Promise.allSettled(
              node.getAnimations({ subtree: true }).map((animation) => animation.finished),
            );
          });
          await check();
        }
        await example.locator("button.copy").press("Enter");
        await example.locator('.copy[data-state="done"]').waitFor();
        assert.equal(await page.evaluate(() => navigator.clipboard.readText()), original);
        await page.context().close();
      }
      const { page } = await openPage("std/iter/trait.Iterator.html", { width: 1440 });
      await page.locator("pre.decl summary").click();
      const signature = page.locator("pre.decl code").filter({ hasText: "filter_map" }).first();
      await signature.waitFor();
      assert.ok(await signature.evaluate((node) => node.scrollWidth <= node.clientWidth));
      await page.context().close();
    },
  );
  await step("phone example actions leave the whole reading width for code", async () => {
    const { page } = await openPage("std/archive/zip.html", { width: 390, colorScheme: "dark" });
    const example = page.locator(".reading .example").first();
    await example.locator(".run-example").waitFor();
    await page.evaluate(() => document.fonts.ready);
    const layout = await example.locator("pre").evaluate((pre) => {
      const code = pre.querySelector("code")!.getBoundingClientRect();
      const tools = pre.querySelector(".tools")!.getBoundingClientRect();
      return {
        clear: code.top >= tools.bottom,
        overflow: pre.scrollWidth > pre.clientWidth,
        broken: [...pre.querySelectorAll(".tok.ty, .tok.call")]
          .filter((token) => token.getClientRects().length > 1)
          .map((token) => token.textContent),
      };
    });
    assert.deepEqual(layout, { clear: true, overflow: false, broken: [] });
    await page.context().close();
  });
  await step("copy labels distinguish visible code from full setup", async () => {
    const { page } = await openPage("std/archive/zip.html");
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    const example = page.locator(".example").first();
    const toggle = example.getByRole("checkbox");
    for (const expanded of [false, true, false]) {
      if ((await toggle.isChecked()) !== expanded) {
        await toggle.press("Space");
      }
      const label = expanded ? "Copy code with setup" : "Copy visible code";
      const button = example.getByRole("button", { name: label, exact: true });
      await button.waitFor();
      assert.equal(await button.getAttribute("title"), label);
      assert.equal(
        await example.locator(".allcode").getAttribute("title"),
        expanded ? "Hide setup" : "Show all code",
      );
      await button.press("Enter");
      await example.locator('.copy[data-state="done"]').waitFor();
      const copied = await page.evaluate(() => navigator.clipboard.readText());
      assert.equal(copied.startsWith("use std.archive.zip"), expanded);
    }
    await page.context().close();
  });
  await step("an unavailable example explains a known browser requirement", async () => {
    const { page } = await openPage("std/testing/fn.skip.html", { width: 390 });
    const example = page.locator(".reading .example").first();
    const reason = example.locator("details");
    await reason.locator("summary").press("Enter");
    await reason.locator("div").waitFor();
    assert.match(await reason.innerText(), /std\.testing\.TestRunner/);
    assert.equal(await example.locator(".run-example").count(), 0);
    assert.equal(await page.locator("#repl-panel").count(), 0);
    assert.equal(page.workers().length, 0);
    await page.context().close();
  });
  await step("a failed browser compilation reports the confirmed diagnostic", async () => {
    const { page } = await openPage("std/task/fn.retry.html", { width: 390 });
    const example = page.locator(".reading .example").first();
    const data = await page.evaluate(
      async () =>
        (await (await fetch("../data/task/fn.retry.json")).json()).examples[0] as {
          linked?: boolean;
          diagnostic?: string;
        },
    );
    // Once the REPL accepts the unmodified doc test it should offer Run.
    if (data.linked) {
      await example.getByRole("button", { name: "Run in REPL" }).waitFor();
      assert.equal(await example.locator(".run-reason").count(), 0);
    } else {
      assert.ok(data.diagnostic);
      const reason = example.locator(".run-reason");
      await reason.locator("summary").press("Enter");
      await reason.locator("div").waitFor();
      assert.ok((await reason.innerText()).includes(data.diagnostic));
      assert.equal(await example.locator(".run-example").count(), 0);
    }
    await page.context().close();
  });
}
