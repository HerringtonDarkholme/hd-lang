import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { checkDocExamples } from "./doc-examples.ts";
import { PLAYGROUND_APP_DIR } from "./pages.ts";
import { compilerCommand } from "./learn-check.ts";
import type { PageSource } from "./pages.ts";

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

/**
 * Writes the std API pages into `outDir/std` straight from
 * `hd doc --std --out`, with the site's top bar links through
 * `--site-nav` (spec/cli/command-line.md `cli.doc.site-nav`), and returns
 * the modules for the site's sidebar: one build, one renderer and one
 * stylesheet for package docs, `hd doc --std` and the site.
 */
export async function stdPages(base: string, outDir: string, nav: string): Promise<PageSource[]> {
  const dir = await mkdtemp(join(tmpdir(), "hd-std-doc-"));
  try {
    const navFile = join(dir, "site-nav.html");
    await writeFile(navFile, nav);
    const [binary, ...args] = compilerCommand();
    const out = join(outDir, "std");
    // cost: one compiler process and one std analysis per website build.
    execFileSync(binary!, [...args, "doc", "--std", "--site-nav", navFile, "--out", out], {
      timeout: 120000,
    });
    await checkDocExamples(join(out, "data"), join(outDir, PLAYGROUND_APP_DIR, "assets"));
    // cost: use the compiler's own module index once.
    const index = await readFile(join(out, "llms.txt"), "utf8");
    const modules = [...index.matchAll(/^- std\.([^:\s]+):/gm)].map((match) => {
      const name = match[1]!;
      const stem = name === "index" ? "index/index" : name.replaceAll(".", "/");
      return [name, stem];
    });
    if (!modules.length) {
      throw new Error("empty hd doc std index");
    }
    return [["Overview", "index"], ...modules].map(([name, stem]) => ({
      source: "",
      navTitle: name!,
      section: "Std",
      output: "std/" + stem + ".html",
    }));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}
