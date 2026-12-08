// The V8 counter adapter. Tool selection, caching and comparisons live in hd.
// Each invocation owns one guest instance; the hd driver enforces its deadline.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createHost } from "./node.ts";

export interface Entry {
  program: string;
  retained: string;
  released: string;
  uniques: string;
  total: string;
  // Count calls on an address with no count: paid for, changing nothing. Not in `total`.
  noOps: string;
  // Count calls a call-site test skipped: the test is all they cost.
  skipped: string;
}

export function countEntry(
  program: string,
  values: readonly bigint[],
  noOps = 0n,
  skipped = 0n,
): Entry {
  const [retained, released, uniques] = values.map((value) => BigInt.asUintN(64, value));
  if (values.length !== 3) {
    throw new Error("expected retain/release/uniqueness counters");
  }
  return {
    program,
    retained: String(retained),
    released: String(released),
    uniques: String(uniques),
    total: String(retained + released + uniques),
    noOps: String(BigInt.asUintN(64, noOps)),
    skipped: String(BigInt.asUintN(64, skipped)),
  };
}

interface RunInput {
  args?: string[];
  program?: string;
  read?: string[];
}

// The same runtime argv and exact file scope as the benchmark activator.
export function counterHost(
  module: WebAssembly.Module,
  program: string,
  input?: RunInput,
  errors: string[] = [],
): ReturnType<typeof createHost> {
  return createHost(
    {
      out() {},
      err(text) {
        errors.push(text);
      },
    },
    {
      module,
      program: input?.program ?? program,
      ...(input ? { args: input.args ?? [], grants: { FsRead: input.read ?? [] } } : {}),
      seed: 0,
    },
  );
}

async function main(): Promise<void> {
  const [program, path, context] = process.argv.slice(2);
  const module = await WebAssembly.compile(readFileSync(path));
  const input: RunInput | undefined = context ? JSON.parse(context) : undefined;
  const errors: string[] = [];
  const host = counterHost(module, program, input, errors);
  try {
    const instance = await WebAssembly.instantiate(module, host.imports);
    const result = await host.run(instance, "hd.init", "hd.poll");
    if (result.status !== 0) {
      throw new Error(`${program}: ${errors.join("")}`);
    }
    const values = ["hd.retained", "hd.released", "hd.uniques"].map((name) => {
      const counter = instance.exports[name];
      if (typeof counter !== "function") {
        throw new Error(`${program}: missing ${name}`);
      }
      const value = counter();
      if (typeof value !== "bigint") {
        throw new Error(`${program}: invalid ${name}`);
      }
      return value;
    });
    const noOps = instance.exports["hd.no_ops"];
    const skipped = instance.exports["hd.skipped"];
    if (typeof noOps !== "function" || typeof skipped !== "function") {
      throw new Error(`${program}: missing hd.no_ops or hd.skipped`);
    }
    console.log(JSON.stringify(countEntry(program, values, noOps(), skipped())));
  } finally {
    host.close();
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main();
}
