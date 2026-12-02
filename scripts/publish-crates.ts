// Packages the crates that `cargo install hd-lang` builds, checks that each
// one builds from its own package, and with --publish uploads them to
// crates.io (crates/README.md, "Publishing").
//
// A published crate holds only the files in its own directory, and two of
// ours read files outside theirs: hd_driver embeds `lib/std`, and hd_command
// embeds the Node host that Node strips from `host/*.ts`. So this script
// stages a copy of the workspace under target/publish/stage, puts `lib/std`
// in the copy of hd_driver as `std/` and the stripped host in the copy of
// hd_command as `host/`, and runs cargo there. Each crate's build.rs reads
// its staged directory when it has one. The source tree is never written, so
// a checkout never builds from a stale staged copy.
//
// cargo then packages every publishable crate and runs `cargo install` on
// the hd-lang package with every other crate taken from its package, not
// from the workspace paths. A crate that still reads outside its directory
// fails here. HOME and HD_HOME point into the run's directory, so the
// install's std tree lands there (crates/hd-lang/build.rs). The installed
// `hd` then runs a std.regex program from an unrelated directory with no
// `node` on PATH, must not embed std's text, must name its tree and the
// reinstall command once that tree is gone, and that reinstall, in the same
// target directory, must restore it. Last, a build of the checkout's
// hd-lang must write nothing under HD_HOME.
//
// Uploading goes in dependency order and skips a version crates.io already
// has, so a run that stops can be run again. crates.io limits new crate
// names (a burst of 5, then one every 10 minutes), which the first release
// of about 26 crates meets; the script waits and retries.
//
// Cost per run: one copy of each source file under crates/ (about 5,600),
// one download and one release build from nothing of the publishable crates
// and their dependencies, each compiled once (a run keeps no cargo state,
// see `cargoHome`), one relinking reinstall, one `cargo check` of the
// checkout's hd-lang, three runs of the installed `hd`, and with --publish one index request and one
// upload per crate.
//
// Usage: node scripts/publish-crates.ts             stage, package, install, check
//        node scripts/publish-crates.ts --publish   the same, then upload

import { execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const root = join(import.meta.dirname, "..");
/** Everything a run writes. A run starts by deleting it. */
const work = join(root, "target", "publish");
const stage = join(work, "stage");
const targetDir = join(work, "target");
/**
 * The verifying cargo's own home. cargo takes a registry package of one
 * name and version as never changing: it unpacks it once under its home and
 * compiles it once into a target directory. A second run with the same
 * version then builds against the first run's packages (2026-11-20: hd_wasm
 * was checked against the hd_tir of an older commit, and failed). With the
 * home and the target directory inside `work`, nothing outlives a run, and
 * nothing is written outside target/.
 */
const cargoHome = join(work, "cargo-home");
const manifest = join(stage, "Cargo.toml");

/** The crate users install, and a program its `hd` must run from anywhere. */
const INSTALLED = "hd-lang";
const SMOKE = `use std.regex.Regex

pub fn main() -> void $ Console:
    match Regex::new("[0-9]+"):
        .Ok(pattern) => println(pattern.is_match("abc 42"))
        .Err(_) => println("bad pattern")
`;
/** A std doc line, which an `hd` that embedded std's text would contain. */
const STD_DOC_LINE = "## Quote text for literal use in a regular expression.";
/** Where `cargo install` puts `hd`, and the HOME and HD_HOME it builds with. */
const installRoot = join(work, "install");
const home = join(work, "home");
const hdHome = join(work, "hd-home");

/** crates.io refills one new crate name every 10 minutes. */
const RATE_LIMIT_WAIT_MS = 10 * 60 * 1000;
/** Enough waits for 40 new names; a first release has about 26. */
const RATE_LIMIT_TRIES = 40;

interface Package {
  name: string;
  version: string;
  /** `null`: any registry. `[]`: `publish = false`. */
  publish: string[] | null;
  dependencies: { name: string; kind: string | null }[];
}

function git(...args: string[]): string {
  // cost: one git process per call; the publish run makes a fixed handful.
  return execFileSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
}

/** The files git tracks or would track under `paths`, as the tree has them now. */
function sourceFiles(...paths: string[]): string[] {
  return git("ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ...paths)
    .split("\0")
    .filter((file) => file && existsSync(join(root, file)));
}

function copyInto(files: string[], destination: (file: string) => string): void {
  const made = new Set<string>();
  for (const file of files) {
    const to = destination(file);
    const directory = dirname(to);
    if (!made.has(directory)) {
      mkdirSync(directory, { recursive: true });
      made.add(directory);
    }
    copyFileSync(join(root, file), to);
  }
}

function stageWorkspace(): void {
  rmSync(work, { recursive: true, force: true });
  copyInto(
    sourceFiles("Cargo.toml", "Cargo.lock", "README.md", "rust-toolchain.toml", "crates"),
    (file) => join(stage, file),
  );
  // The whole tree, as a release archive carries it: sources and licenses.
  const std = sourceFiles("lib/std");
  if (!std.some((file) => file.endsWith(".hd"))) {
    throw new Error("lib/std holds no .hd files");
  }
  copyInto(std, (file) => join(stage, "crates", "hd_driver", "std", file.slice("lib/std/".length)));
  const host = join(stage, "crates", "hd_command", "host");
  // cost: one node process, once per publish run, listing the host files.
  const listing = execFileSync(
    process.execPath,
    ["--no-warnings", join(root, "scripts", "ship-host.ts"), host],
    { cwd: root, encoding: "utf8" },
  );
  // `src` lines name the checkout's files, which a package does not have.
  const kept = listing.split("\n").filter((line) => line && !line.startsWith("src "));
  writeFileSync(join(host, "ship-host.txt"), kept.join("\n") + "\n");
}

/** The publishable crates, each after the crates it depends on. */
function publishOrder(): Package[] {
  // cost: one `cargo metadata` process, once per publish run.
  const metadata = JSON.parse(
    execFileSync(
      "cargo",
      ["metadata", "--no-deps", "--format-version", "1", "--manifest-path", manifest],
      { encoding: "utf8", maxBuffer: 1 << 28 },
    ),
  ) as { packages: Package[] };
  const byName = new Map(metadata.packages.map((crate) => [crate.name, crate]));
  const publishable = (crate: Package) => crate.publish === null || crate.publish.length > 0;
  const order: Package[] = [];
  const state = new Map<string, "visiting" | "done">();
  // An explicit stack: depth is the dependency chain's, bounded by the
  // number of crates, but the worklist form costs nothing more.
  for (const start of metadata.packages.filter(publishable)) {
    const stack: { crate: Package; next: number }[] = [{ crate: start, next: 0 }];
    while (stack.length > 0) {
      const top = stack[stack.length - 1];
      if (top.next === 0) {
        if (state.has(top.crate.name)) {
          stack.pop();
          continue;
        }
        state.set(top.crate.name, "visiting");
      }
      // A dev-dependency names a path only, and cargo drops it on publish.
      const needed = top.crate.dependencies.filter(
        (needs) => needs.kind !== "dev" && byName.has(needs.name),
      );
      if (top.next < needed.length) {
        const dependency = byName.get(needed[top.next++].name)!;
        if (!publishable(dependency)) {
          throw new Error(
            `${top.crate.name} depends on ${dependency.name}, which is not published`,
          );
        }
        if (state.get(dependency.name) === "visiting") {
          throw new Error(`${top.crate.name} and ${dependency.name} depend on each other`);
        }
        stack.push({ crate: dependency, next: 0 });
      } else {
        state.set(top.crate.name, "done");
        order.push(top.crate);
        stack.pop();
      }
    }
  }
  return order;
}

/** Where each package is unpacked, as `<name>-<version>/`, to be built. */
const unpacked = join(work, "unpacked");

/** HOME moves into the run; rustup still finds its toolchains. */
const isolated: NodeJS.ProcessEnv = {
  ...process.env,
  CARGO_HOME: cargoHome,
  RUSTUP_HOME: process.env.RUSTUP_HOME ?? join(process.env.HOME ?? "", ".rustup"),
  HOME: home,
  HD_HOME: hdHome,
};

function cargo(args: string[], cwd: string, env: NodeJS.ProcessEnv = isolated): void {
  // cost: one cargo process; a publish run makes three.
  const result = spawnSync("cargo", args, {
    cwd,
    stdio: "inherit",
    // cargo still reads the user's configuration, from the .cargo
    // directories above the stage.
    env,
  });
  if (result.status !== 0) {
    throw new Error(`cargo ${args[0]} failed`);
  }
}

/**
 * Packages every crate, then installs the hd-lang package with every other
 * crate taken from its own package. hd-lang depends on all of them, so
 * this one build compiles each package once; a crate it leaves out fails
 * the run.
 * `cargo publish --dry-run` built each package by itself and then again as
 * the next one's dependency, so every crate, and Wasmtime, compiled twice
 * (5 min, run 45186991942).
 */
function verify(order: Package[], installed: Package): () => void {
  const selected = order.flatMap((crate) => ["-p", crate.name]);
  // cost: one cargo process packaging every crate together.
  cargo(
    ["package", "--no-verify", "--manifest-path", manifest, "--target-dir", targetDir, ...selected],
    stage,
  );
  const directory = (crate: Package) => join(unpacked, `${crate.name}-${crate.version}`);
  mkdirSync(unpacked, { recursive: true });
  for (const crate of order) {
    const file = join(targetDir, "package", `${crate.name}-${crate.version}.crate`);
    // cost: one tar process per crate, about 26.
    execFileSync("tar", ["-xzf", file, "-C", unpacked]);
  }
  // A package is its own workspace, not a member of the checkout's above it.
  const top = join(directory(installed), "Cargo.toml");
  writeFileSync(top, readFileSync(top, "utf8") + "\n[workspace]\n");
  const patches = order
    .filter((crate) => crate !== installed)
    .flatMap((crate) => [
      "--config",
      `patch.crates-io.${crate.name}.path=${JSON.stringify(directory(crate))}`,
    ]);
  mkdirSync(home, { recursive: true });
  // cost: the first run is one release build of every package and its
  // dependencies; a rerun in the same target directory relinks `hd` only.
  const install = () =>
    cargo(
      [
        "install",
        "--force",
        "--path",
        directory(installed),
        "--root",
        installRoot,
        "--target-dir",
        targetDir,
        ...patches,
      ],
      unpacked,
    );
  install();
  // The target directory is new each run, so a build entry is this build's.
  // Cargo 1.100 keeps one `release/build/<crate>/<hash>/` directory per
  // compiled crate (it used to be `release/.fingerprint/<crate>-<hash>`).
  // cost: one listing of about 200 entries, one per compiled crate.
  const built = new Set(readdirSync(join(targetDir, "release", "build")));
  const missed = order.filter((crate) => !built.has(crate.name)).map((crate) => crate.name);
  if (missed.length > 0) {
    throw new Error(`${INSTALLED} does not build ${missed.join(", ")}; verify it another way`);
  }
  return install;
}

/** Where `cargo install` puts the `hd` it builds from the hd-lang package. */
const installedHd = join(installRoot, "bin", process.platform === "win32" ? "hd.exe" : "hd");

/** Runs the installed `hd` on SMOKE from a directory outside any checkout, with no Node. */
function runInstalled(directory: string) {
  writeFileSync(join(directory, "main.hd"), SMOKE);
  // cost: one run of the installed `hd` on one small program.
  return spawnSync(installedHd, ["main.hd"], {
    cwd: directory,
    encoding: "utf8",
    env: { PATH: "", HOME: home, HD_HOME: hdHome, HD_CACHE: join(work, "cache") },
    timeout: 120_000,
  });
}

/** Checks the installed std tree, the installed `hd`, that `hd` without its
 * tree, and that the reinstall it names restores the tree. */
function smoke(install: () => void): void {
  if (!existsSync(installedHd)) {
    throw new Error(`cargo install left no hd at ${installedHd}`);
  }
  // cost: one listing of the run's own HD_HOME, which holds one tree.
  const trees = readdirSync(join(hdHome, "std"));
  if (trees.length !== 1 || !/^[0-9a-f]{32}$/.test(trees[0])) {
    throw new Error(`HD_HOME/std must hold one tree named by its hash, not ${trees.join(", ")}`);
  }
  const tree = join(hdHome, "std", trees[0]);
  for (const file of ["regex.hd", "hd-std.manifest", "regex/LICENSE-UNICODE.txt"]) {
    if (!existsSync(join(tree, file))) {
      throw new Error(`the installed std tree ${tree} has no ${file}`);
    }
  }
  // Outside the checkout and the run's directory: nothing near it names std.
  const elsewhere = mkdtempSync(join(tmpdir(), "hd-install-"));
  const result = runInstalled(elsewhere);
  if (result.status !== 0 || result.stdout !== "true\n") {
    throw new Error(
      `the installed hd did not run its std.regex program: status ${result.status}, ` +
        `stdout ${JSON.stringify(result.stdout)}, stderr ${JSON.stringify(result.stderr)}`,
    );
  }
  // cost: one read of the binary, tens of MB.
  if (readFileSync(installedHd).includes(STD_DOC_LINE)) {
    throw new Error(`${installedHd} embeds std's text: it holds "${STD_DOC_LINE}"`);
  }
  rmSync(tree, { recursive: true });
  const missing = runInstalled(elsewhere);
  if (
    missing.status === 0 ||
    !missing.stderr.includes(tree) ||
    !missing.stderr.includes("cargo install --force hd-lang")
  ) {
    throw new Error(
      `without its std tree the installed hd must name ${tree} and the reinstall: ` +
        `status ${missing.status}, stderr ${JSON.stringify(missing.stderr)}`,
    );
  }
  // The same target directory: only the deleted tree makes the script rerun.
  install();
  const restored = runInstalled(elsewhere);
  rmSync(elsewhere, { recursive: true });
  if (restored.status !== 0 || restored.stdout !== "true\n") {
    throw new Error(
      `cargo install --force did not restore ${tree}: status ${restored.status}, ` +
        `stderr ${JSON.stringify(restored.stderr)}`,
    );
  }
  process.stdout.write(`the installed hd ran std.regex from ${tree} without Node\n`);
}

/** A build of the checkout's hd-lang installs nothing: hd_driver reads lib/std there. */
function checkoutWritesNothing(): void {
  const devHome = join(work, "checkout-hd-home");
  // cost: one `cargo check` of the checkout's hd-lang, in its usual target directory.
  cargo(["check", "--locked", "-p", INSTALLED], root, { ...process.env, HD_HOME: devHome });
  if (existsSync(devHome)) {
    throw new Error(`a checkout build of ${INSTALLED} wrote ${devHome}`);
  }
}

/** Whether crates.io's index already lists this version of the crate. */
async function published(crate: Package): Promise<boolean> {
  // The sparse index path of a name of 4 or more characters.
  const name = crate.name.toLowerCase();
  if (name.length < 4) {
    throw new Error(`${crate.name}: index paths of short names are not handled`);
  }
  const url = `https://index.crates.io/${name.slice(0, 2)}/${name.slice(2, 4)}/${name}`;
  const response = await fetch(url, { signal: AbortSignal.timeout(30_000) });
  if (response.status === 404) {
    return false;
  }
  if (!response.ok) {
    throw new Error(`${url}: HTTP ${response.status}`);
  }
  const lines = (await response.text()).split("\n").filter(Boolean);
  return lines.some((line) => (JSON.parse(line) as { vers: string }).vers === crate.version);
}

async function upload(order: Package[]): Promise<void> {
  let waits = 0;
  for (const crate of order) {
    for (;;) {
      if (await published(crate)) {
        process.stdout.write(`${crate.name} ${crate.version} is on crates.io already\n`);
        break;
      }
      // --no-verify: `verify` built these same packages just now.
      const args = ["publish", "--no-verify", "--manifest-path", manifest, "-p", crate.name];
      // cost: one index request and one cargo process per crate, plus one
      // more of each per rate-limit wait (at most RATE_LIMIT_TRIES in a run).
      const result = spawnSync("cargo", [...args, "--target-dir", targetDir], {
        cwd: stage,
        encoding: "utf8",
        stdio: ["ignore", "inherit", "pipe"],
      });
      process.stderr.write(result.stderr);
      if (result.status === 0) {
        break;
      }
      if (!/429|too many|try again after/i.test(result.stderr) || ++waits > RATE_LIMIT_TRIES) {
        throw new Error(`cargo publish -p ${crate.name} failed; run the script again to resume`);
      }
      process.stdout.write(
        `crates.io limited the upload of ${crate.name}; trying again in 10 minutes ` +
          `(help@crates.io can raise the limit)\n`,
      );
      await sleep(RATE_LIMIT_WAIT_MS);
    }
  }
}

const options = process.argv.slice(2);
const unknown = options.filter((option) => option !== "--publish");
if (unknown.length > 0) {
  throw new Error(`usage: node scripts/publish-crates.ts [--publish] (got ${unknown.join(" ")})`);
}
const publish = options.includes("--publish");
if (publish && git("status", "--porcelain").trim() !== "") {
  throw new Error("--publish uploads what a commit holds: commit or stash the changes first");
}
stageWorkspace();
const order = publishOrder();
const installed = order.find((crate) => crate.name === INSTALLED);
if (!installed) {
  throw new Error(`${INSTALLED} is not a publishable crate of the workspace`);
}
process.stdout.write(`${order.length} crates: ${order.map((crate) => crate.name).join(" ")}\n`);
smoke(verify(order, installed));
checkoutWritesNothing();
if (publish) {
  await upload(order);
  process.stdout.write(`published; install with: cargo install ${INSTALLED}\n`);
} else {
  process.stdout.write("dry run passed; --publish uploads these crates\n");
}
