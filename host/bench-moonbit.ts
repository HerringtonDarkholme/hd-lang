// One V8 activation and the minimal MoonBit imports; scheduling lives in hd.
import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
const REPO = join(dirname(fileURLToPath(import.meta.url)), "..");
async function child(kind: string, file: string): Promise<void> {
  const bytes = readFileSync(file);
  const out: string[] = [];
  let ms: number;
  if (kind === "hd") {
    const { createStartupHost } = await import(join(REPO, "host", "startup.ts"));
    const module = await WebAssembly.compile(bytes);
    const host = await createStartupHost(
      module,
      { out: (text: string) => out.push(text), err: (text: string) => out.push(text) },
      {},
    );
    const instance = new WebAssembly.Instance(module, host.imports);
    const started = performance.now();
    const { status } = await host.run(instance, "hd.init", "hd.poll");
    ms = performance.now() - started;
    host.close();
    if (status !== 0) {
      throw new Error(`hd status ${status}`);
    }
  } else {
    // The whole host MoonBit needs: fd_write for println (wasm), or
    // print_char, one UTF-16 unit per call (wasm-gc).
    let mem: WebAssembly.Memory | undefined;
    const chunks: Buffer[] = [];
    const units: number[] = [];
    const imports = {
      spectest: { print_char: (character: number) => units.push(character) },
      wasi_snapshot_preview1: {
        fd_write(_fd: number, iov: number, value: number, nw: number) {
          const dv = new DataView(mem!.buffer);
          let total = 0;
          for (let i = 0; i < value; i++) {
            const offset = dv.getUint32(iov + i * 8, true);
            const length = dv.getUint32(iov + i * 8 + 4, true);
            chunks.push(Buffer.from(new Uint8Array(mem!.buffer, offset, length)));
            total += length;
          }
          dv.setUint32(nw, total, true);
          return 0;
        },
      },
    };
    const { instance } = await WebAssembly.instantiate(bytes, imports);
    mem = instance.exports.memory as WebAssembly.Memory;
    const started = performance.now();
    (instance.exports._start as () => void)();
    ms = performance.now() - started;
    out.push(Buffer.concat(chunks).toString());
    for (let i = 0; i < units.length; i += 4096) {
      out.push(String.fromCharCode(...units.slice(i, i + 4096)));
    }
  }
  process.stdout.write(JSON.stringify({ ms, out: out.join("") }));
}

await child(process.argv[2]!, process.argv[3]!);
