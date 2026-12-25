// Bundles the interactive layer (src/main.ts) into assets/doc.js: one
// prebuilt script the pages load with `defer`. `hd doc` ships the built
// file, so it needs no Node.
//
//   node --experimental-strip-types crates/hd_command/doc-ui/build.ts

import { build, type BuildOptions } from "esbuild";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const UI_DIR = dirname(fileURLToPath(import.meta.url));
export const BUNDLE = join(UI_DIR, "assets", "doc.js");
/** The gzipped size the bundle must stay under (#3317). */
export const BUDGET_GZIP_BYTES = 30 * 1024;

export const OPTIONS: BuildOptions = {
  entryPoints: [join(UI_DIR, "src", "main.ts")],
  bundle: true,
  format: "iife",
  minify: true,
  target: "es2023",
  legalComments: "none",
  // The kind icons come from the page templates (src/icons.ts).
  loader: { ".html": "text" },
  outfile: BUNDLE,
};

/** The bundle's text, built in memory. */
export async function bundleText(): Promise<string> {
  const result = await build({ ...OPTIONS, write: false });
  return result.outputFiles[0]?.text ?? "";
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await build(OPTIONS);
  console.log(`wrote ${BUNDLE}`);
}
