// Writes the form of a stage's module that the page's compiler holds
// (crates/hd_web/DESIGN.md, "Web Stages"): the module without the sections
// that say where its code came from, which a page never reads, as one
// Zstandard frame. `website/playground/src/compiler-host.ts` unpacks it.
// crates/hd_stages/build.rs runs this for a build with the feature `page`.
//
// A page is served with gzip, which looks back 32 KB. A module repeats
// itself over its whole length, since the code of a generic function is there
// once for each type, so a frame whose window is the module is about half of
// what gzip makes of it.
//
// Usage: node scripts/pack-stage.ts MODULE OUT
//
// cost: one compression at zstd's highest level, about 3 s for 6 MB.
import { readFileSync, writeFileSync } from "node:fs";
import { constants, zstdCompressSync } from "node:zlib";

/** The sections only a tool that reads a module's origins asks for. */
const ORIGINS = new Set(["hd.lines", "hd.positions"]);

/** `module` without its sections of `ORIGINS`. */
function withoutOrigins(module: Uint8Array): Uint8Array {
  const kept = [module.subarray(0, 8)];
  let at = 8;
  const u32 = () => {
    let value = 0;
    for (let shift = 0; ; shift += 7) {
      const byte = module[at++]!;
      value |= (byte & 127) << shift;
      if (byte < 128) {
        return value >>> 0;
      }
    }
  };
  while (at < module.length) {
    const start = at;
    const id = module[at++];
    const size = u32();
    const end = at + size;
    const length = id === 0 ? u32() : 0;
    const name = new TextDecoder().decode(module.subarray(at, at + length));
    if (!ORIGINS.has(name)) {
      kept.push(module.subarray(start, end));
    }
    at = end;
  }
  return Buffer.concat(kept);
}

const [from, to] = process.argv.slice(2);
if (from === undefined || to === undefined) {
  throw new Error("usage: node scripts/pack-stage.ts MODULE OUT");
}
const module = withoutOrigins(readFileSync(from));
const windowLog = Math.max(10, Math.ceil(Math.log2(module.length)));
const packed = zstdCompressSync(module, {
  params: {
    [constants.ZSTD_c_compressionLevel]: 22,
    [constants.ZSTD_c_windowLog]: windowLog,
  },
});
writeFileSync(to, packed);
