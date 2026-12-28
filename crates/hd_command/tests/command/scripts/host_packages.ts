// Drives the bindings that `hd build` wrote beside a module, for
// `tests/host_packages.hd`: `node host_packages.ts CASE HOST_CORE_TS NAME`, where
// `NAME.wasm` and `NAME.host.mjs` are the program CASE.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [which, core, name] = process.argv.slice(2) as [string, string, string];
const url = pathToFileURL(core);
const { createCoreHost: createBaseHost } = await import(url.href);
const { createPackageRuntime, readPackageContract } = await import(
  new URL("package-providers.ts", url).href
);
const glue = await import(pathToFileURL(`${name}.host.mjs`).href);
const module = new WebAssembly.Module(readFileSync(`${name}.wasm`));
const output: string[] = [];
const errors: string[] = [];
const sink = {
  out: (text: string) => void output.push(text),
  err: (text: string) => void errors.push(text),
};
const root = glue.interfaces.find((one: { handle: boolean }) => !one.handle);

// A host whose one package trait has `implementation`.
function hosted(implementation: object, grants?: object, bound?: (runtime: unknown) => void) {
  const packageBindings = (runtime: unknown) => {
    bound?.(runtime);
    return glue.bind(runtime, new Map([[root.module, implementation]]));
  };
  const env = { module, grants, packageBindings, createPackageRuntime, readPackageContract };
  return createBaseHost(sink, env);
}

async function runs(host: ReturnType<typeof hosted>, prints: string) {
  try {
    const instance = new WebAssembly.Instance(module, host.imports);
    const { status } = await host.run(instance, "hd.init", "hd.poll");
    assert.equal(status, 0, errors.join(""));
    assert.equal(output.join(""), prints);
    assert.equal(errors.join(""), "");
  } finally {
    host.close();
  }
}

interface Secret {
  large: bigint;
  signed: bigint;
  ratio: number;
  zero: number;
  children: string[];
}

interface Waiting {
  signal: AbortSignal;
}

async function values() {
  assert.throws(
    () => createBaseHost(sink, { module, createPackageRuntime, readPackageContract }),
    /missing package host provider.*values.Server/,
  );
  const implementation = {
    ready: (message: { text: string; count: bigint }) => ({
      text: message.text.toUpperCase(),
      count: message.count + 1n,
    }),
    secret(value: Secret) {
      assert.equal(value.large, 18446744073709551615n);
      assert.equal(value.signed, -9223372036854775808n);
      assert.equal(value.ratio, 1);
      assert.equal(typeof value.ratio, "number");
      assert.ok(Object.is(value.zero, -0));
      assert.deepEqual(value.children, ["nested"]);
      return { ...value, large: value.large - 1n, signed: value.signed + 1n };
    },
    custom(value: string) {
      assert.equal(value, "custom:private");
      return "custom reply";
    },
    async wait(context: Waiting) {
      assert.equal(context.signal.aborted, false);
      await new Promise((resolve) => setImmediate(resolve));
      return { ok: true, value: "from async" };
    },
  };
  assert.throws(
    () => hosted(implementation, { Console: true, "pkg.values.Server": false }),
    /capability denied/,
  );
  assert.throws(() => hosted(Object.create(implementation)), /plain object/);
  const secret = "18446744073709551614 -9223372036854775807 4607182418800017408";
  await runs(
    hosted(implementation),
    `HELLO 8\n${secret} 9223372036854775808 nested\ncustom reply\nfrom async\n`,
  );
  // The protocol of a pending call, with no turn of the guest after its abort. A
  // Promise that comes late does not bring back the number that was used.
  const waits: { signal: AbortSignal; deliver: (value: object) => void }[] = [];
  const waiting = {
    ...implementation,
    wait: (context: Waiting) =>
      new Promise((deliver) => {
        waits.push({ signal: context.signal, deliver });
      }),
  };
  const cancelled = hosted(waiting);
  const { ops } = cancelled.core.st;
  try {
    cancelled.prime(new WebAssembly.Instance(module, cancelled.imports));
    const target = cancelled.imports[root.module];
    const [state, id] = target["wait.start"]();
    assert.equal(state, 1);
    assert.throws(() => target["wait.finish"](id), /not pending/);
    cancelled.imports["hd:rt"].abort(id);
    assert.equal(waits[0]?.signal.aborted, true);
    waits[0]?.deliver({ ok: true, value: "late" });
    await Promise.resolve();
    assert.equal(ops.size, 0);
    assert.throws(() => target["wait.finish"](id), /not pending/);
    const [, next] = target["wait.start"]();
    assert.notEqual(next, id);
    waits[1]?.deliver({ ok: true, value: "delivered" });
    await Promise.resolve();
    assert.equal(cancelled.imports["hd:rt"].block(), 1);
    assert.ok(target["wait.finish"](next) > 0);
    assert.throws(() => target["wait.finish"](next), /not pending/);
    target["wait.start"]();
  } finally {
    cancelled.close();
  }
  assert.equal(waits[2]?.signal.aborted, true);
  assert.equal(ops.size, 0);
}

async function handles() {
  let disposed = 0;
  let runtime: { handleCount(): number } | undefined;
  const events = {
    next: async () => ({ ok: true, value: "event" }),
    dispose: async () => {
      disposed += 1;
    },
  };
  const provider = { echo: (text: string) => text, open: async () => events };
  const imports = WebAssembly.Module.imports(module);
  assert.ok(imports.some((one) => one.name === "$release"));
  const host = hosted(provider, undefined, (made) => {
    runtime = made as typeof runtime;
  });
  await runs(host, "inherited\nevent\n");
  assert.equal(disposed, 1);
  assert.equal(runtime?.handleCount(), 0, "the last reference of hd drops the binding");
}

await (which === "values" ? values() : handles());
process.stdout.write(`drove ${which}\n`);
