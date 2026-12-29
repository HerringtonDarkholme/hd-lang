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
      // Output and run time grow with the specification and the runner's load:
      // no fixed byte or time ceiling here; hd-tools keeps its own deadline.
      maxBuffer: Number.POSITIVE_INFINITY,
      // Use an installed hd with the native engine even beside a Node-only dev build.
      env: { ...process.env, HD: process.env.HD ?? "hd" },
    },
  );
  return stdout;
}
