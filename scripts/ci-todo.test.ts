import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

type Job = { name: string; conclusion: string | null };

const script = fileURLToPath(new URL("./ci-todo.sh", import.meta.url));
const everything = "run=true\npackages=true\nconformance=true\ndriver-tests=true\n";
const main = "refs/heads/main";
const all = ["build", "checks", "website", "tests", "conformance", "package", "windows", "macos"];

function todo(event: string, ref: string, scope: string, jobs: Job[]): string[] {
  const dir = mkdtempSync(join(tmpdir(), "hd-ci-todo-"));
  try {
    writeFileSync(join(dir, "scope"), scope);
    writeFileSync(join(dir, "jobs"), jobs.map((job) => JSON.stringify(job)).join("\n"));
    const args = [script, event, ref, join(dir, "scope"), join(dir, "jobs")];
    const result = spawnSync("bash", args, { encoding: "utf8", timeout: 10_000 });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /^todo=\[.*\]\n$/);
    return JSON.parse(result.stdout.slice("todo=".length));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** A whole run in which every job passed, but those that `changed` names. */
function run(changed: Record<string, string | null> = {}): Job[] {
  return [
    "Already tested",
    "JS lint",
    "Build",
    "Checks",
    "Website",
    "Crate packages",
    "Rust tests (cli)",
    "Rust tests (workspace remainder)",
    "Rust tests (driver workloads)",
    "Driver conformance (checked, 0/2)",
    "Driver conformance (checked, 1/2)",
    "Build host crates on windows-latest",
    "Host tests on windows-latest (command)",
    "Host tests on windows-latest (runtime)",
    "Build host crates on macos-latest",
    "Host tests on macos-latest (both)",
  ].map((name) => ({ name, conclusion: name in changed ? changed[name]! : "success" }));
}

const posix = { skip: process.platform === "win32" };

test("a tree that no run has seen runs its whole scope", posix, () => {
  assert.deepEqual(todo("push", main, everything, []), all);
  const small = "run=false\npackages=false\nconformance=false\ndriver-tests=false\n";
  assert.deepEqual(todo("push", "refs/heads/claude/a", small, []), [
    "build",
    "checks",
    "website",
    "tests",
  ]);
  assert.deepEqual(todo("schedule", main, everything, []), ["package", "windows", "macos"]);
});

test("main runs again only what was not green, and Build for its caches", posix, () => {
  assert.deepEqual(todo("push", main, everything, run()), ["build"]);
  const noMachine = run({ "Host tests on macos-latest (both)": "cancelled" });
  assert.deepEqual(todo("push", main, everything, noMachine), ["build", "macos"]);
  // One red or unfinished job of a family runs all of it again.
  const red = run({
    "Driver conformance (checked, 1/2)": "failure",
    "Rust tests (cli)": null,
  });
  assert.deepEqual(todo("push", main, everything, red), ["build", "tests", "conformance"]);
});

test("a job that passed in another run of the tree counts", posix, () => {
  const jobs = [...run({ Checks: "failure" }), { name: "Checks", conclusion: "success" }];
  assert.deepEqual(todo("push", main, everything, jobs), ["build"]);
});

test("a family that was skipped or out of scope then is not green now", posix, () => {
  const names = ["Driver conformance (", "Rust tests (driver", "Host tests on windows"];
  const jobs = run().filter((job) => !names.some((name) => job.name.startsWith(name)));
  // What GitHub names a matrix that it skipped.
  jobs.push(
    {
      name: "Driver conformance (${{ matrix.mode }}, ${{ matrix.partition }})",
      conclusion: "skipped",
    },
    { name: "Host tests on ${{ matrix.os }} (${{ matrix.shard }})", conclusion: "skipped" },
  );
  assert.deepEqual(todo("push", main, everything, jobs), [
    "build",
    "tests",
    "conformance",
    "windows",
  ]);
  const noDriver = everything.replace("driver-tests=true", "driver-tests=false");
  assert.ok(!todo("push", main, noDriver, jobs).includes("tests"));
});
