import { execFile } from "node:child_process";
import { join } from "node:path";
import { promisify } from "node:util";

const execute = promisify(execFile);

/** The HD generator owns the glossary; the site consumes its Markdown. */
export async function generatedGlossary(repository: string): Promise<string> {
  const { stdout } = await execute(
    "bash",
    [join(repository, "scripts/hd-tools.sh"), "spec", "glossary", "--markdown"],
    {
      cwd: repository,
      encoding: "utf8",
      timeout: 20_000,
      // Output grows with the specification; do not add a fixed byte ceiling.
      maxBuffer: Number.POSITIVE_INFINITY,
      // Use an installed Wasmtime-enabled tool even beside a Node-only dev build.
      env: { ...process.env, HD: process.env.HD ?? "hd", HD_TOOLS_TIME_LIMIT: "15s" },
    },
  );
  return stdout;
}
