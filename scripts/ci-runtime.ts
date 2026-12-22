// macOS host runtime (#3336). As in nextest, isolate cases in processes:
// parallel libtest output cannot identify which unfinished test has hung.
import { spawn, spawnSync } from "node:child_process";
import { availableParallelism } from "node:os";

const [target, binary, ...filters] = process.argv.slice(2);
const limit = Number(process.env.CI_TEST_LIMIT ?? 300);
const jobs = Number(process.env.RUST_TEST_THREADS ?? availableParallelism());
if (!Number.isSafeInteger(jobs) || jobs < 1 || !Number.isSafeInteger(limit) || limit < 1) {
  throw new Error("Expected positive integer test threads and timeout seconds");
}

function cases(): string[] {
  // This target owns the process signal mask (harness = false). Running
  // it with --list would execute the test outside its deadline.
  if (target === "crates/hd_run_wasmtime/child_signals") {
    return [""];
  }
  // cost: one discovery process per binary, reading only its test names.
  const result = spawnSync(binary, ["--list", "--format", "terse", ...filters], {
    encoding: "utf8",
    timeout: limit * 1000,
    killSignal: "SIGKILL",
  });
  if (result.status !== 0) {
    throw new Error(
      `${target} --list failed: ${result.error ?? result.signal ?? result.status} ${result.stderr}`,
    );
  }
  return result.stdout
    .trimEnd()
    .split("\n")
    .filter(Boolean)
    .map((line) => {
      const match = /^(.+): (?:test|benchmark)$/.exec(line);
      if (!match) {
        throw new Error(`${target} unexpected --list output: ${line}`);
      }
      return match[1];
    });
}

function run(name: string): Promise<void> {
  const label = name ? `${target} ${name}` : target;
  const start = performance.now();
  return new Promise((resolve) => {
    // cost: one isolated process per selected case, bounded by jobs.
    const child = spawn(binary, name ? ["--exact", name] : [], {
      detached: true,
      stdio: "inherit",
    });
    let reported = false;
    const timer = setTimeout(() => {
      reported = true;
      console.error(`::error::${label} exceeded ${limit}s`);
      process.exitCode = 1;
      // Stop the whole group, including subprocesses inheriting CI's pipes.
      if (child.pid) {
        try {
          process.kill(-child.pid, "SIGKILL");
        } catch (err) {
          if ((err as NodeJS.ErrnoException).code !== "ESRCH") {
            throw err;
          }
        }
      }
    }, limit * 1000);
    child.once("error", (err) => {
      reported = true;
      console.error(`::error::${label} ${err.message}`);
      process.exitCode = 1;
    });
    child.once("close", (code, signal) => {
      clearTimeout(timer);
      if (reported) {
        resolve();
        return;
      }
      const elapsed = ((performance.now() - start) / 1000).toFixed(3);
      if (code !== 0) {
        console.error(`::error::${label} failed (${signal ?? code}) after ${elapsed}s`);
        process.exitCode = 1;
      } else {
        console.log(`${elapsed}s ${label}`);
      }
      resolve();
    });
  });
}

// cost: one listing per binary, then one process per case, at most jobs
// in flight. Workers share one iterator, with no rescans or retries.
const names = cases();
const queue = names.values();
async function worker() {
  for (const name of queue) {
    await run(name);
  }
}
await Promise.all(Array.from({ length: Math.min(jobs, names.length) }, worker));
