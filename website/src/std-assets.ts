// The playground's compiler and what it reads, as tools/src/web_build.hd writes
// them.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

export const STD_ASSETS = resolve(import.meta.dirname, "../playground/assets");
export const STD_METADATA = "hd-std.json";

/** The names of one build's files, each with its SHA-256. */
export interface Assets {
  readonly compiler: string;
  /** The sources of std. */
  readonly file: string;
  /** The engine of property tests. */
  readonly engine: string;
}

const NAMES = {
  compiler: /^hd-compiler-[0-9a-f]{64}\.wasm$/,
  file: /^hd-std-[0-9a-f]{64}\.bundle$/,
  engine: /^hd-engine-[0-9a-f]{64}\.wasm$/,
};

/** The files that the build in `assets` wrote, or why there are none. */
export function stdAssets(assets: string = STD_ASSETS): Assets {
  let text: string;
  try {
    text = readFileSync(join(assets, STD_METADATA), "utf8");
  } catch (error) {
    throw new Error(
      `the playground's compiler is not built (${assets}): run pnpm run build:web-compiler`,
      { cause: error },
    );
  }
  const metadata = JSON.parse(text) as Record<string, unknown> | null;
  for (const [key, name] of Object.entries(NAMES)) {
    const file = metadata?.[key];
    if (typeof file !== "string" || !name.test(file)) {
      throw new Error(`invalid ${key} in ${STD_METADATA}; rebuild the web compiler`);
    }
  }
  return metadata as unknown as Assets;
}

/** The compiler and the std of one build. */
export function readCompiler(assets: string = STD_ASSETS): {
  readonly module: Uint8Array<ArrayBuffer>;
  readonly std: Uint8Array<ArrayBuffer>;
} {
  const { compiler, file } = stdAssets(assets);
  const read = (name: string) => new Uint8Array(readFileSync(join(assets, name)));
  return { module: read(compiler), std: read(file) };
}
