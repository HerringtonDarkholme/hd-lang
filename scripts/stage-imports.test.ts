// What the stage that writes a function's code imports. It asks what the
// ownership passes decided and runs none of them, so an edit of a pass leaves
// `code` alone, and `build-stages.sh` builds `opt` only.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";

const SRC = path.join(import.meta.dirname, "..", "selfhost", "src");

/** The drivers of the passes: each imports the passes that it runs. */
const DRIVERS = ["own/run.hd", "own/elaborate.hd", "inline/driver.hd", "opt/cleanup.hd"];

/** The files that `file` imports for its own code: a `use` in `tests:` is indented. */
function imports(file: string): string[] {
  const text = readFileSync(path.join(SRC, file), "utf8");
  const found: string[] = [];
  for (const [, at, names] of text.matchAll(/^use pkg\.([\w.]+?)(?:\.\{([^}]*)\})?$/gm)) {
    const paths =
      names === undefined ? [at] : names.split(",").map((name) => `${at}.${name.trim()}`);
    for (const one of paths) {
      // A path ends in a module, or in a name of one.
      const parts = one.split(/[.\s]/);
      const files = [parts, parts.slice(0, -1)].map((way) => `${way.join("/")}.hd`);
      const module = files.find((name) => existsSync(path.join(SRC, name)));
      if (module !== undefined) {
        found.push(module);
      }
    }
  }
  return found;
}

test("the stage that writes code imports no driver of a pass", () => {
  // By file, the file whose import reached it first.
  const by = new Map<string, string | undefined>([["bin/code_stage.hd", undefined]]);
  for (const file of by.keys()) {
    for (const next of imports(file)) {
      if (!by.has(next)) {
        by.set(next, file);
      }
    }
  }
  assert(by.has("own/cx.hd"), "the walk finds what the passes ask");
  for (const driver of DRIVERS) {
    assert(existsSync(path.join(SRC, driver)), `${driver} moved: name its new file here`);
    const way: string[] = [];
    for (let at = by.has(driver) ? driver : undefined; at !== undefined; at = by.get(at)) {
      way.unshift(at);
    }
    assert.deepEqual(way, [], "an edit of a pass builds the stage again");
  }
});
