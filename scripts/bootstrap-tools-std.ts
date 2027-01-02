// Bootstrap the commit's compiler before it can run `hd std-assets` itself.
// Follow std_assets.build_output: select the one hd_program Cargo event.
// Cost: one JSONL pass and one copy of the repository's std tree.
import { cpSync, writeFileSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

if (process.argv.length !== 3) {
  throw new Error("usage: node scripts/bootstrap-tools-std.ts CARGO_JSONL");
}
const driver = /(?:\/|#)hd_program(?:@[^#]+)?(?:#[^#]+)?$/;
let output;
for (const line of readFileSync(process.argv[2], "utf8").split("\n")) {
  if (!line.trim()) {
    continue;
  }
  const event = JSON.parse(line);
  if (event.reason !== "build-script-executed" || !driver.test(event.package_id)) {
    continue;
  }
  if (output !== undefined || typeof event.out_dir !== "string") {
    throw new Error("Cargo must report exactly one hd_program std output");
  }
  output = event.out_dir;
}
if (output === undefined) {
  throw new Error("Cargo did not report the hd_program std output");
}
const manifest = readFileSync(join(output, "hd-std.manifest"));
const destination = resolve("target/tools-bootstrap/lib/std");
rmSync(destination, { recursive: true, force: true });
mkdirSync(destination, { recursive: true });
cpSync("lib/std", destination, { recursive: true });
// Keep the exact build's manifest; never infer it from directory timestamps.
writeFileSync(join(destination, "hd-std.manifest"), manifest);
