// Writes the Node host that `hd` embeds: plain JavaScript in one file, so no
// `hd run` or `hd test` pays Node's type stripping (#1697), or looks up,
// reads and links a file for each module. hd_command's build script runs it
// once per change to the host.
//
// It walks the module graph from the entry points `hd` starts. Each module
// is emitted by `emitHostJavaScript`, which erases types in place, and
// becomes a function in `host.js` that runs at the module's first use. The
// body keeps its lines, so a position in a host stack trace is the source's
// plus the start of the module, which the line `// host/NAME.ts` before it
// shows. A reference that only a type uses is erased with it, so the file
// holds exactly the modules a run can load. Node starts a module by a small
// file of its name, which is `start.ts` with that name in it: `hd` has those
// of the programs, and the host writes one for a thread as it starts that.
//
// Prior art: the function per module of webpack and of Node's own builtins.
// Scope hoisting, as Rollup has it, needs a parser to rename what clashes.
//
// Usage: node scripts/ship-host.ts OUT
// Writes OUT/host.js and OUT/<entry>.cjs for each program `hd` starts, and
// prints each written path relative to OUT, then each source read relative to
// the repository, as `out PATH` and `src PATH` lines, a hash of what it
// wrote, as `hash HEX`, and the oldest Node `hd test` runs on, the repository
// package.json's `engines.node`, as `node VERSION`.
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Script } from "node:vm";
import { emitHostJavaScript } from "./host-emission.ts";

const repository = fileURLToPath(new URL("../", import.meta.url));
const host = join(repository, "host");

/** The modules `hd` starts: `hd run`, `hd test`, the REPL's session, and a ported stage. */
const entries = ["run.js", "test.js", "node.js"];

/**
 * Modules a run can name but `hd` never loads, with the reason. A reference
 * to any other missing module fails the build.
 */
const notShipped: Record<string, string> = {
  // `run.ts` imports it only for a configuration's `profile`, which only
  // the conformance runner writes.
  "profiles.js": "conformance runtime profiles",
};

/** A relative reference to an emitted module: `"./x.js"`, `'../x.js?q'`. */
const emittedReference = /(["'])(\.\.?\/[^"'\r\n]*?\.js)(?:[?#][^"'\r\n]*)?\1/g;

interface Shipped {
  /** The body of the module's function. */
  body: string;
  /** The modules it needs before it runs. */
  needs: string[];
}

const source = (name: string): string => name.replace(/\.js$/, ".ts");

/** The name of the module that `from` refers to as `reference`, or null for one not shipped. */
function named(from: string, reference: string): string | null {
  const name = relative(host, resolve(host, dirname(from), reference)).replaceAll("\\", "/");
  if (name.startsWith("../")) {
    throw new Error(`host/${source(from)} names ${reference}, outside host/`);
  }
  if (name in notShipped) {
    return null;
  }
  if (!existsSync(join(host, source(name)))) {
    throw new Error(
      `host/${source(from)} names ${reference}, but host/${source(name)} does not exist`,
    );
  }
  return name;
}

/** `{ a, b as c }` as the pattern or the object `{ a, b: c }`. */
const renamed = (list: string): string => list.replace(/(\w+)\s+as\s+(\w+)/g, "$1: $2");

/**
 * The module as the body of a function that returns its exports. Its `import`
 * and `export` begin a line and have the few forms that the host uses; any
 * other fails the build.
 */
function functionBody(name: string, javascript: string, use: (module: string) => string): Shipped {
  const needs: string[] = [];
  const exported: string[] = [];
  const found = (from: string): string => {
    if (from.startsWith("node:")) {
      return `require("${from}")`;
    }
    const target = named(name, from);
    if (target === null) {
      throw new Error(`host/${source(name)} needs ${from}, which is not shipped`);
    }
    needs.push(target);
    return use(target);
  };
  const body = javascript
    // A comment of a whole line: its line stays.
    .replace(/^[ \t]*\/\/.*$/gm, "")
    // What erased types left at the end of a line.
    .replace(/[ \t]+$/gm, "")
    .replace(/^import ["']([^"'\n]+)["'];$/gm, (_, from: string) => `${found(from)};`)
    .replace(
      /^import (?:\{([^}]*)\}|(?:\* as )?(\w+)) from ["']([^"'\n]+)["'];$/gm,
      (_, list: string | undefined, whole: string, from: string) =>
        `const ${list === undefined ? whole : `{${renamed(list)}}`} = ${found(from)};`,
    )
    .replace(
      /^export \{([^}]*)\}(?: from ["']([^"'\n]+)["'])?;$/gm,
      (_, list: string, from: string | undefined) => {
        const of = from === undefined ? "" : `from${exported.length}`;
        for (const item of list.split(",").map((part) => part.trim())) {
          if (item !== "") {
            const [theirs, ours = theirs] = item.split(/\s+as\s+/);
            exported.push(`${ours}: ${of}${of && "."}${theirs}`);
          }
        }
        const kept = "\n".repeat(list.split("\n").length - 1);
        return from === undefined ? kept : `const ${of} = ${found(from)};${kept}`;
      },
    )
    .replace(
      /^export (?=(?:async )?(?:const|class|function\*?)[ ]+(\w+))/gm,
      (_, declared: string) => {
        exported.push(declared);
        return "";
      },
    )
    .replace(/\bimport\((["'])(\.[^"']*\.js)\1\)/g, (text, _, reference: string) => {
      const target = named(name, reference);
      // After the module that asks has run, which the target may need.
      return target === null ? text : `Promise.resolve().then(() => ${use(target)})`;
    })
    // Of a package host's modules, or one that is not shipped (`host/start.ts`).
    .replace(/\bimport\(/g, name === "start.js" ? "import(" : "load(")
    .replace(
      /\bnew URL\(\s*(["'])(\.\/[^"']*\.js)\1,\s*import\.meta\.url,?\s*\)/g,
      (_, _quote, reference: string) =>
        `new URL(fileOf(${JSON.stringify(named(name, reference))}))`,
    )
    .replaceAll("import.meta.url", `fileOf(${JSON.stringify(name)})`);
  const left = /^(?:import|export)\b.*|\bimport\.meta\b.*/m.exec(body);
  if (left !== null) {
    throw new Error(`ship-host.ts does not know this form in host/${source(name)}: ${left[0]}`);
  }
  return { body: `${body}\nreturn { ${exported.join(", ")} };`, needs };
}

/** Why `code` is no script, or null. */
const refused = (code: string): unknown => {
  try {
    new Script(code);
    return null;
  } catch (error) {
    return error;
  }
};

const out = process.argv[2];
if (!out) {
  throw new Error("usage: node scripts/ship-host.ts OUT");
}
const emitted = async (name: string): Promise<string> =>
  emitHostJavaScript(
    (await readFile(join(host, source(name)), "utf8")).replaceAll("\r\n", "\n"),
    source(name),
  );
const shipped = new Map<string, Shipped>();
const pending = [...entries];
while (pending.length > 0) {
  const name = pending.pop()!;
  if (shipped.has(name)) {
    continue;
  }
  const javascript = await emitted(name);
  const module = functionBody(name, javascript, (target) => `use(${JSON.stringify(target)})`);
  shipped.set(name, module);
  for (const [, , reference] of javascript.matchAll(emittedReference)) {
    const target = named(name, reference);
    if (target !== null) {
      pending.push(target);
    }
  }
}

/** Throws for modules that need each other: a function gives its exports when it ends. */
function inOrder(name: string, above: string[] = []): void {
  if (above.includes(name)) {
    throw new Error(`host modules need each other: ${[...above, name].join(" -> ")}`);
  }
  for (const need of shipped.get(name)!.needs) {
    inOrder(need, [...above, name]);
  }
}

const needed = new Set([...shipped.values()].flatMap((module) => module.needs));
const names = [...shipped.keys()].sort();
const parts = names.map((name) => {
  inOrder(name);
  const { body } = shipped.get(name)!;
  // One that waits at its top level is an async function, which nothing can need.
  const wrapped = (kind: string) => `${kind}() => {// host/${source(name)}\n${body}\n}`;
  const kind = refused(`(${wrapped("")})`) === null ? "" : "async ";
  const cause = kind === "" ? null : refused(`(${wrapped(kind)})`);
  if (cause !== null || (kind !== "" && needed.has(name))) {
    throw new Error(`host/${source(name)} is no function body`, { cause });
  }
  return `${JSON.stringify(name)}: ${wrapped(kind)}`;
});
const bundle = `"use strict";
const made = new Map();
const use = (name) => {
  let exported = made.get(name);
  if (exported === undefined) {
    made.set(name, null);
    made.set(name, (exported = parts[name]()));
  } else if (exported === null) {
    throw new Error(\`\${name} is needed while it starts\`);
  }
  return exported;
};
module.exports = use;
const parts = {
${parts.join(",\n")}
};
`;
for (const [name, { body }] of shipped) {
  if (/[^\0-\x7f]/.test(body)) {
    throw new Error(`host/${source(name)} is not ASCII, which V8 reads from one file fastest`);
  }
}
const start = functionBody("start.js", await emitted("start.js"), () => "")
  .body.replace(/\nreturn \{ {2}\};$/, "")
  .replace(/^\s*$\n/gm, "");
const files = new Map([["host.js", bundle]]);
for (const name of entries) {
  // `fileOf` of `start.ts` writes this line for a thread.
  const told = `const __module = ${JSON.stringify(name)}, __thread = false;`;
  files.set(name.replace(/\.js$/, ".cjs"), `"use strict";\n${told}\n${start}`);
}
const listing: string[] = [];
for (const [name, text] of [...files].sort(([left], [right]) => (left < right ? -1 : 1))) {
  const path = join(out, name);
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, text);
  listing.push(`out ${name}`);
}
listing.push(...[...names, "start.js"].map((name) => `src host/${source(name)}`));
const engines = JSON.parse(await readFile(join(repository, "package.json"), "utf8")).engines;
listing.push(`node ${engines.node}`);
const hash = createHash("sha256")
  .update(JSON.stringify([...files]))
  .digest("hex");
listing.push(`hash ${hash.slice(0, 32)}`);
for (const helper of [
  "package.json",
  "scripts/ship-host.ts",
  "scripts/host-emission.ts",
  "scripts/typescript-emission.ts",
]) {
  listing.push(`src ${helper}`);
}
process.stdout.write(listing.join("\n") + "\n");
