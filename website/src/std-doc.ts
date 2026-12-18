import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, posix } from "node:path";

import { moduleContent } from "./std-module.ts";
import { compilerCommand } from "./learn-check.ts";
import type { PageSource } from "./pages.ts";

export interface StdPage extends PageSource {
  body: string;
  outline: string;
}

// Item links in guides name the relevant API. Chapter topics without a
// corresponding declaration stay with the reference.
const items = new Map([
  ["sync#asyncmutex", "AsyncMutex"],
  ["task#fallback", "fallback"],
  ["regex#replacers", "Replacer"],
  ["testing#temporary-directories", "temp_dir"],
  ["testing#snapshot-files", "snapshot_file"],
  ["testing#running-executables", "hd_run"],
  ["iter#double-ended-cursors", "DoubleEndedIterator"],
]);

export function apiLink(
  target: string,
  fragment: string,
  modules: ReadonlySet<string>,
): string | undefined {
  const name = /^spec\/std\/([^/]+)\.md$/.exec(target)?.[1];
  if (!name || !modules.has(name)) {
    return undefined;
  }
  const item = items.get(name + fragment);
  if (fragment && !item) {
    return undefined;
  }
  return "std/" + name + ".html" + (item ? "#" + item : "");
}

// Keep hd doc's linked signatures, examples and grouped outline. Only
// replace the standalone shell and rebase URLs under the site's base.
function content(html: string, output: string, base: string) {
  const body = html.split('<main class="doc">\n')[1]?.split("</main>")[0];
  if (!body) {
    throw new Error("missing hd doc main in " + output);
  }
  const outline = html.match(/<aside class="outline"[^>]*>[\s\S]*?<\/aside>/)?.[0] ?? "";
  const links = body.replace(/href="([^"]+)"/g, (original, href: string) => {
    const published = "https://herringtondarkholme.github.io/hd-lang/";
    if (href.startsWith(published)) {
      return 'href="' + base + href.slice(published.length) + '"';
    }
    if (/^(?:[a-z]+:|#|\/\/)/i.test(href)) {
      return original;
    }
    const local = posix.join(posix.dirname(output), href);
    return 'href="' + base + local + '"';
  });
  const page = moduleContent(links, outline);
  return {
    body: '<div class="std-doc">' + page.body + "</div>",
    outline: page.outline.replace('class="outline"', 'class="toc std-outline"'),
  };
}

export async function stdPages(base: string): Promise<StdPage[]> {
  const dir = await mkdtemp(join(tmpdir(), "hd-std-doc-"));
  try {
    const [binary, ...args] = compilerCommand();
    // cost: one compiler process and one std analysis per website build.
    execFileSync(binary!, [...args, "doc", "--std", "--out", dir], { timeout: 120000 });
    // cost: use the compiler's own module index and read each HTML page once.
    const index = await readFile(join(dir, "llms.txt"), "utf8");
    const modules = [...index.matchAll(/^- \[([^\]]+)\]\(([^)]+)\.md\)/gm)];
    if (!modules.length) {
      throw new Error("empty hd doc std index");
    }
    const pages: StdPage[] = [];
    for (const [name, stem] of [
      ["Overview", "index"],
      ...modules.map((match) => [match[1]!, match[2]!]),
    ]) {
      const output = "std/" + stem + ".html";
      const html = await readFile(join(dir, stem + ".html"), "utf8");
      pages.push({
        source: "",
        navTitle: name!,
        section: "Std",
        output,
        ...content(html, output, base),
      });
    }
    return pages;
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}
