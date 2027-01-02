// Runs a checked module that reports its counts and prints a line of JSON for each
// report: the program and its count sites (`selfhost/src/suites/counts.hd`).
import { readFileSync } from "node:fs";
import { createHost } from "../../../host/node.ts";

const [path, program, context] = process.argv.slice(2);
// What the program's full run takes, for a benchmark of the catalogue.
const input: { args: string[]; read: string[] } | null = JSON.parse(context);
const module = await WebAssembly.compile(readFileSync(path));
const errors: string[] = [];
const host = createHost(
  {
    out() {},
    err(text: string) {
      errors.push(text);
    },
  },
  {
    module,
    program,
    ...(input ? { args: input.args, grants: { FsRead: input.read } } : {}),
    countAudit(sites) {
      console.log(JSON.stringify({ program, sites }));
    },
  },
);
try {
  const instance = await WebAssembly.instantiate(module, host.imports);
  const result = await host.run(instance, "hd.init", "hd.poll");
  if (result.status !== 0) {
    throw new Error(errors.join(""));
  }
} finally {
  host.close();
}
