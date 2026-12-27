// Compiled programs that run on the runtime functions hd wrote: each one's
// `rt:` functions, but those made for a type, are replaced (`link.ts`).
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Linking, parse, write } from "./link.ts";
import type { Module } from "./link.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PAGE = 65536;
/** The pages that a program gets for the static data of hd's functions. */
const ROOM = 2;

/** The modules of `rt-link` made so far, by its arguments. */
const made = new Map<string, Buffer>();

function runtime(args: string[]): Buffer {
  const key = args.join(" ");
  let bytes = made.get(key);
  if (!bytes) {
    const line = execFileSync(process.env.HD ?? "hd", ["run", "rt-link", "--", ...args], {
      cwd: root,
      encoding: "utf8",
      maxBuffer: 1 << 28,
      timeout: 300_000,
    });
    bytes = Buffer.from(line.trim().split(" ")[1], "hex");
    made.set(key, bytes);
  }
  return bytes;
}

/** std's function behind each import of `rt-link`'s, with the collector. */
const STD: Record<string, string> = {
  raw_free: "rt.alloc/free_block",
  collect: "rt.cycle/collect",
  adopt_deferred: "rt.cycle/adopt_deferred",
  due: "rt.cycle/due",
  opaque: "rt.cycle/opaque",
  visit: "rt.cycle/visit",
  cycle_release: "rt.cycle/release",
  small_metadata: "rt.alloc/metadata",
  small_alloc: "rt.alloc/alloc_class",
  text_after: "rt.tail/text_after",
};
/** And in a program without it. */
const ACYCLIC: Record<string, string> = {
  free: "rt.alloc/free_block",
  release: "rt.alloc/release_acyclic",
  release_known: "rt.alloc/release_known_acyclic",
};

interface Grafted {
  wasm: Buffer<ArrayBuffer>;
  /** The names of the program's functions that hd's took the place of. */
  taken: Module["names"];
  /** And of its `rt:` ones that stay. */
  left: Module["names"];
}

/** A name as `rt-link` exports it, without the number of an equal one. */
const plain = (name: string | undefined): string => (name ?? "").replace(/#\d+$/, "");

/**
 * `bytes`, a program that `hd build` wrote, on hd's functions, with the
 * names of those it now runs, and its other `rt:` ones. `same` only gives it
 * the room that the functions would take, so that its heap is where the
 * other's is.
 */
export function graft(bytes: Uint8Array, { same = false } = {}): Grafted {
  const into = parse(bytes);
  // The sections that say where code lies are of the bytes before.
  into.custom = into.custom.filter((item) => item.name === "hd.build");
  const { names, imports, functions, memories, table } = into;
  const memory = memories[0];
  const statics = memory.min * PAGE;
  const slot = table.min;
  memory.min += ROOM;
  if (same) {
    return { wasm: write(into), taken: [], left: [] };
  }
  const own = [...functions.keys()].map((at) => at + imports.length);
  const has = (test: RegExp): boolean => own.some((at) => test.test(names[at] ?? ""));
  const acyclic = !has(/^rt:collect$/);
  const flags: [string, boolean][] = [
    ["acyclic", acyclic],
    ["fixed", has(/^rt:(alloc_class|free_class)/)],
    ["wakers", has(/^rt:waker_new$/)],
    ["cancellable", has(/^rt:(waker_new|race_cold|cleanup_cold|entry_cancel)$/)],
    ["idle", has(/^rt:idle_hook$/)],
  ];
  const on = flags.filter(([, set]) => set).map(([flag]) => flag);
  const from = parse(runtime([String(statics), String(slot), ...on]));
  const linking = new Linking(into, from);
  const std = (module: string, name: string): number | undefined => {
    const path = (acyclic && ACYCLIC[name]) || STD[name] || `rt.alloc/${name}`;
    const at = names.indexOf(`std/${path}#0`);
    return module === "std" && at >= 0 ? at : undefined;
  };
  linking.bind(std);
  // std's `metadata` only reads a global, and a link puts that read in the
  // place of the calls.
  const reads = names.indexOf("rt:free_class_loaded");
  if (reads >= 0 && std("std", "small_metadata") === undefined) {
    linking.read("small_metadata", reads);
  }
  // The compiler names both releases of a reference alike, and may put the
  // one of std's that tells them apart in its caller.
  const known = new Set([std("std", "release_known")]);
  const any = new Set([std("std", "release")]);
  const exported = (at: number): string | undefined => {
    const name = plain(names[at]);
    if (name !== "rt:release_ref") {
      return name;
    }
    if (linking.calls(at, known)) {
      return "rt:release_known";
    }
    return linking.calls(at, any) ? name : undefined;
  };
  const pairs: [number, number][] = [];
  for (const at of own.filter((index) => (names[index] ?? "").startsWith("rt:"))) {
    const name = exported(at);
    const mine = from.exports.find((item) => item.kind === 0 && item.name === name);
    if (mine) {
      linking.learn(mine.index, at);
      pairs.push([mine.index, at]);
    }
  }
  // A function that calls what the program does not have is left.
  const taken = pairs.filter(([mine]) => linking.fits(mine));
  linking.replace(taken, slot);
  const now = new Set(taken.map(([, at]) => at));
  const kept = own.filter((at) => (names[at] ?? "").startsWith("rt:") && !now.has(at));
  return {
    wasm: write(into),
    taken: taken.map(([, at]) => names[at]),
    left: kept.map((at) => names[at]),
  };
}
