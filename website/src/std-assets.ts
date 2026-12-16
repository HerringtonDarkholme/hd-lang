// Read-only browser compiler bundle lookup; packaging lives in tools/src/std_assets.hd.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

export const STD_ASSETS = resolve(import.meta.dirname, "../playground/assets");
export const STD_METADATA = "hd-std.json";

export function stdAssets(assets: string = STD_ASSETS) {
  const metadata: unknown = JSON.parse(readFileSync(join(assets, STD_METADATA), "utf8"));
  if (
    typeof metadata !== "object" ||
    metadata === null ||
    !("file" in metadata) ||
    typeof metadata.file !== "string" ||
    !/^hd-std-[0-9a-f]{64}\.bundle$/.test(metadata.file)
  ) {
    throw new Error("invalid browser std asset metadata; rebuild the web compiler");
  }
  const engine = "engine" in metadata ? metadata.engine : undefined;
  if (
    engine !== undefined &&
    (typeof engine !== "string" || !/^hd-engine-[0-9a-f]{64}\.wasm$/.test(engine))
  ) {
    throw new Error("invalid property engine metadata; rebuild the web compiler");
  }
  return { file: metadata.file, engine };
}

export function readCompilerStd() {
  return readFileSync(join(STD_ASSETS, stdAssets().file));
}
