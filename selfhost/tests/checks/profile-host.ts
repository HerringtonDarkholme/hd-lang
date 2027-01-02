// Runs a program that needs the host trait `Child` of a runtime profile, with the
// providers `supertraits` or `drops` (`selfhost/src/checks/hosts.hd`).
import { readFileSync } from "node:fs";
import { createCoreHost } from "../../../host/core.ts";
import { Dec } from "../../../host/wire.ts";

type Options = NonNullable<Parameters<typeof createCoreHost>[1]>;
type Providers = NonNullable<Options["providers"]>;

const [path, which] = process.argv.slice(2);
let calls = 0;
let finishes = 0;
let inspections = 0;

// The trait has the methods of its supertrait and its own, each ready at once.
const supertraits: Providers = ({ put, Enc }) => ({
  "hd:Child": {
    "parent.start": () => [0, put(new Enc().leb(35))],
    "parent.finish": () => put(new Enc().leb(35)),
    "child.start": () => [0, put(new Enc().leb(7))],
    "child.finish": () => put(new Enc().leb(7)),
  },
});

// A call takes a list that the program moved into it, which has to be whole when
// the call is ready at once, later, or dropped.
const drops: Providers = ({ put, Enc, pending, finish }) => {
  const values = new Map<number, string>();
  const argument = (length: number): string => {
    const memory = instance.exports["hd.x"] as WebAssembly.Memory;
    return new Dec(new Uint8Array(memory.buffer, 0, length)).str();
  };
  const names = (value: string | undefined): string => JSON.parse(value ?? "[]").join(",");
  return {
    "hd:Child": {
      inspect: (length: number) => {
        if (names(argument(length)) !== "one") {
          throw new Error("synchronous argument changed");
        }
        inspections += 1;
        return put(new Enc().leb(7));
      },
      "child.start": (length: number) => {
        const value = argument(length);
        const seen = names(value);
        if (seen !== "one" && seen !== "ready") {
          throw new Error("cold argument changed");
        }
        calls += 1;
        if (seen === "ready") {
          return [0, put(new Enc().leb(7))];
        }
        const state = pending({ at: performance.now() + 1, done: null });
        values.set(state[1], value);
        return state;
      },
      "child.finish": (handle: number) => {
        finish(handle);
        const value = values.get(handle);
        values.delete(handle);
        if (names(value) !== "one") {
          throw new Error("pending argument changed");
        }
        finishes += 1;
        return put(new Enc().leb(7));
      },
    },
  };
};

const host = createCoreHost(
  {
    out() {},
    err(text: string) {
      process.stderr.write(text);
    },
  },
  { providers: which === "drops" ? drops : supertraits },
);
const instance = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(path)), host.imports);
try {
  const result = await host.run(instance, "hd.init", "hd.poll");
  if (result.trapped || result.status !== 0) {
    throw new Error(JSON.stringify(result));
  }
  if (which === "drops" && (calls !== 6 || finishes !== 2 || inspections !== 1)) {
    throw new Error("wrong host call totals");
  }
} finally {
  host.close();
}
