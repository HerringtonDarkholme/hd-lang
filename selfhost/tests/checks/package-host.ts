// Runs a program whose package has a host trait, with the JavaScript that `hd`
// writes for it and a provider, as an embedder starts it (`host/core.ts`)
// (`selfhost/src/checks/hosts.hd`).
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { cycleReport } from "../../../host/checked-report.ts";
import { createCoreHost } from "../../../host/core.ts";
import { createPackageRuntime } from "../../../host/package-providers.ts";

const [folder, provided, name, jspi] = process.argv.slice(2);
const load = (path: string) => import(pathToFileURL(path).href);
const generated = await load(join(folder, "main.host.mjs"));
if (jspi !== "jspi") {
  // A host without JSPI, which Node 26 has by default.
  Object.defineProperties(WebAssembly, {
    Suspending: { value: undefined },
    promising: { value: undefined },
  });
}
const { default: provider } = await load(provided);
const module = new WebAssembly.Module(readFileSync(join(folder, "main.wasm")));
let diagnostics = "";
const host = createCoreHost(
  {
    out: (text: string) => process.stdout.write(text),
    err: (text: string) => {
      diagnostics += text;
    },
  },
  {
    module,
    createPackageRuntime,
    grants: { Console: true, "pkg.main.Child": true },
    packageBindings: (runtime) => generated.bind(runtime, new Map([[name, provider]])),
  },
);
try {
  const instance = new WebAssembly.Instance(module, host.imports);
  const result = await host.run(instance, "hd.init", "hd.poll");
  if (result.trapped || result.status !== 0) {
    throw new Error(JSON.stringify({ result, diagnostics }));
  }
  // A checked build reports what it freed; nothing else may be said.
  if (diagnostics !== (cycleReport(module, instance) ?? "")) {
    throw new Error(diagnostics);
  }
} finally {
  host.close();
}
