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
const all = [
  "build",
  "checks",
  "website",
  "tests",
  "suites",
  "conformance",
  "package",
  "windows",
  "macos",
  "engine",
];

function todo(event: string, scope: string, jobs: Job[]): string[] {
  const dir = mkdtempSync(join(tmpdir(), "hd-ci-todo-"));
  try {
    writeFileSync(join(dir, "scope"), scope);
    writeFileSync(join(dir, "jobs"), jobs.map((job) => JSON.stringify(job)).join("\n"));
    const args = [script, event, join(dir, "scope"), join(dir, "jobs")];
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
    "Checks (Rust)",
    "Checks (scale)",
    "Website",
    "Crate packages",
    "Rust tests (cli, 0/2)",
    "Rust tests (cli, 1/2)",
    "Rust tests (workspace remainder)",
    "Compiler suites (stages)",
    "Driver conformance (checked, 0/2)",
    "Driver conformance (checked, 1/2)",
    "Build host crates on windows-latest",
    "Host tests on windows-latest (command)",
    "Host tests on windows-latest (runtime)",
    "Build host crates on macos-latest",
    "Host tests on macos-latest (both)",
    "Engine tests on ubuntu-24.04-arm",
    "Engine tests on windows-latest",
  ].map((name) => ({ name, conclusion: name in changed ? changed[name]! : "success" }));
}

const posix = { skip: process.platform === "win32" };

test("a tree that no run has seen runs its whole scope", posix, () => {
  assert.deepEqual(todo("push", everything, []), all);
  const small = "run=false\npackages=false\nconformance=false\ndriver-tests=false\n";
  assert.deepEqual(todo("push", small, []), ["build", "checks", "website", "tests"]);
  assert.deepEqual(todo("schedule", everything, []), ["package", "windows", "macos", "engine"]);
});

test("a run repeats only what was not green", posix, () => {
  assert.deepEqual(todo("push", everything, run()), []);
  const noMachine = run({ "Host tests on macos-latest (both)": "cancelled" });
  assert.deepEqual(todo("push", everything, noMachine), ["macos"]);
  // One red or unfinished job of a family runs all of it again.
  const red = run({
    "Driver conformance (checked, 1/2)": "failure",
    "Rust tests (cli, 1/2)": null,
  });
  assert.deepEqual(todo("push", everything, red), ["build", "tests", "conformance"]);
});

test("a job that passed in another run of the tree counts", posix, () => {
  const jobs = [...run({ Checks: "failure" }), { name: "Checks", conclusion: "success" }];
  assert.deepEqual(todo("push", everything, jobs), []);
});

test("a family that was skipped or out of scope then is not green now", posix, () => {
  const names = ["Driver conformance (", "Compiler suites (", "Host tests on windows"];
  const jobs = run().filter((job) => !names.some((name) => job.name.startsWith(name)));
  // What GitHub names a matrix that it skipped.
  jobs.push(
    {
      name: "Driver conformance (${{ matrix.mode }}, ${{ matrix.partition }})",
      conclusion: "skipped",
    },
    { name: "Host tests on ${{ matrix.os }} (${{ matrix.shard }})", conclusion: "skipped" },
  );
  assert.deepEqual(todo("push", everything, jobs), ["build", "suites", "conformance", "windows"]);
  const noDriver = everything.replace("driver-tests=true", "driver-tests=false");
  assert.ok(!todo("push", noDriver, jobs).includes("suites"));
});
