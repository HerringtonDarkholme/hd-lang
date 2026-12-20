// Structural goldens from the eleven approved #3316 pages. Keep the
// ordered sections and landmark paths, independent of URLs, SVG paths,
// changing declaration counts, whitespace and optional compiler metadata.
import assert from "node:assert/strict";
import type { Browser } from "playwright-core";

const pages: Record<string, string> = {
  index: "modules",
  cmp: "structs enums traits functions",
  "cmp/trait.Ord": "required implementors",
  "cmp/enum.Ordering": "inherent traits",
  "cmp/fn.min": "",
  collections: "structs functions",
  "collections/struct.List": "inherent traits",
  iter: "structs traits functions",
  "iter/trait.Iterator": "required provided implementors",
  meta: "structs enums traits type-aliases functions",
  "meta/type.Field": "",
};

export async function docGolden(browser: Browser, base: string): Promise<void> {
  const context = await browser.newContext({ javaScriptEnabled: false });
  try {
    const page = await context.newPage();
    for (const [path, sections] of Object.entries(pages)) {
      await page.goto(base + path + ".html");
      await page.evaluate(() => document.fonts.ready.then(() => true));
      const shape = await page.evaluate(() => {
        const reading = document.querySelector("#main .reading-slot > .reading")!;
        const exists = (selector: string) => Boolean(document.querySelector(selector));
        return {
          shell: exists("body#top > header + .layout > aside#side.side + main#main"),
          crumb: reading.firstElementChild?.className,
          title: reading.querySelector("h1")?.textContent,
          rail: exists(".split > .detail + aside.rail#rail"),
          intro: exists(".docIntro > h1"),
          declaration: exists(".label + h1 + p + pre.decl > code"),
          example: exists(".example > pre:first-child > code"),
          sections: [
            ...reading.querySelectorAll(
              ":scope > section.directory, #bodyMethods > section.methodgroup",
            ),
          ]
            .map((row) => row.id)
            .join(" "),
          toolbar: exists("#toolbar.methods > #jumps"),
          rows: [...reading.querySelectorAll("article")].every(
            (row) =>
              row.matches("[id][data-name]") &&
              row.querySelector(
                ":scope > .bar.signature > code + .ref, :scope > .bar.signature > code + .tag + .ref",
              ),
          ),
          blocks: [...reading.querySelectorAll(".implBlock")].every(
            (row) =>
              row.matches("details[open][id]") &&
              row.querySelector(":scope > summary.grouphead > code"),
          ),
          directory: [...reading.querySelectorAll(".directory")].every(
            (row) =>
              row.querySelector("h2 small") && row.querySelector(".symbol[data-name] > span + div"),
          ),
        };
      });
      const item = path.includes("/");
      const name = path === "index" ? "std" : "std." + path.replace(/\/\w+\./, ".");
      assert.deepEqual(
        shape,
        {
          shell: true,
          crumb: "crumb",
          title: name,
          rail: path !== "index" && path !== "meta/type.Field",
          intro: !item,
          declaration: item,
          example: path !== "index" && path !== "meta/type.Field",
          sections,
          toolbar: item && Boolean(sections),
          rows: true,
          blocks: true,
          directory: true,
        },
        path,
      );
      for (const width of [390, 960, 1280, 1600, 1920]) {
        await page.setViewportSize({ width, height: 900 });
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - innerWidth,
        );
        assert.ok(overflow <= 0, `${path}: overflows by ${overflow}px at ${width}px`);
      }
    }
  } finally {
    await context.close();
  }
}
