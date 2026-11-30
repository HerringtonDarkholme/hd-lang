// Build-time std asset locations, shared by the builder and Node consumers.
import { createHash } from "node:crypto";
import { copyFileSync, cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";

export const STD_ASSETS = resolve(import.meta.dirname, "../website/playground/assets");
export const STD_METADATA = "hd-std.json";

export function stdBundleFile(assets: string = STD_ASSETS): string {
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
  return metadata.file;
}

export function readCompilerStd() {
  return readFileSync(join(STD_ASSETS, stdBundleFile()));
}

export function writeStdAsset(bundle: string, assets: string = STD_ASSETS): string {
  const bytes = readFileSync(bundle);
  // Content address covers the format and directory too, not only source text.
  const hash = createHash("sha256").update(bytes).digest("hex");
  const file = `hd-std-${hash}.bundle`;
  copyFileSync(bundle, join(assets, file));
  writeFileSync(join(assets, STD_METADATA), `${JSON.stringify({ file })}\n`);
  return join(assets, file);
}

/** Cargo reports the active build-script output even when dependencies are fresh. */
export function stdBuildOutput(json: string): string {
  let output: string | undefined;
  for (const line of json.split("\n")) {
    if (!line.trim()) {
      continue;
    }
    const event = JSON.parse(line) as { reason?: string; package_id?: string; out_dir?: string };
    if (
      event.reason !== "build-script-executed" ||
      !/(?:\/|#)hd_driver(?:@[^#]+)?(?:#[^#]+)?$/.test(event.package_id ?? "")
    ) {
      continue;
    }
    if (output !== undefined || typeof event.out_dir !== "string") {
      throw new Error("Cargo must report exactly one hd_driver std output");
    }
    output = event.out_dir;
  }
  if (output === undefined) {
    throw new Error("Cargo did not report the hd_driver std output");
  }
  return output;
}

/** Restore sidecars at their generated paths for test binaries built in another CI job. */
export function stdArtifactPaths(cargoJson: string, root: string = process.cwd()): string[] {
  const output = relative(root, stdBuildOutput(cargoJson));
  if (isAbsolute(output) || output === ".." || output.startsWith(`..${sep}`)) {
    throw new Error("std test artifacts must be inside the checkout");
  }
  // cost: the two fixed sidecars, with no scan of build directories or history.
  return ["hd-std.manifest", "hd-std.bundle"].map((file) =>
    join(output, file).split(sep).join("/"),
  );
}

/** One complete, inspectable native std tree, with its matching build facts. */
export function prepareNativeStd(
  cargoJson: string,
  destination: string,
  source: string = resolve(import.meta.dirname, "../lib/std"),
): void {
  const output = stdBuildOutput(cargoJson);
  const input = resolve(source);
  const dest = resolve(destination);
  if (input === dest || input.startsWith(dest + sep) || dest.startsWith(input + sep)) {
    throw new Error("std distribution output must be separate from its source tree");
  }
  // Read the matching manifest before replacing any previous generated output.
  const manifest = readFileSync(join(output, "hd-std.manifest"));
  mkdirSync(dirname(dest), { recursive: true });
  rmSync(dest, { recursive: true, force: true });
  // This also carries the Unicode license alongside its original source.
  cpSync(input, dest, { recursive: true });
  writeFileSync(join(dest, "hd-std.manifest"), manifest);
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [kind, build, destination, ...extra] = process.argv.slice(2);
  if (kind === "artifacts" && build && !destination && extra.length === 0) {
    for (const path of stdArtifactPaths(readFileSync(build, "utf8"))) {
      console.log(path);
    }
  } else if (kind === "native" && build && destination && extra.length === 0) {
    prepareNativeStd(readFileSync(build, "utf8"), destination);
  } else {
    throw new Error("usage: std-assets.ts native BUILD_JSON DESTINATION | artifacts BUILD_JSON");
  }
}
