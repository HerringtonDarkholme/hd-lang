// The test runner's case loop, shared by `hd test` on Node (test.ts) and
// the playground (website/playground/src/project-runner.ts). It uses
// web-standard APIs only; the caller hands it what touches the platform.
// The test program is compiled once; each case runs in its own fresh
// instance (module.testing.instance); a property reuses it while bodies
// succeed (std-testing.prop.shared-instance). Its module's init export runs first, then
// its test export polled to completion (docs/compiler/engines-and-test-runner.md §19.3).
//
// This file is the test runner's side of `std.testing`
// (spec/std/testing.md#runner-capabilities). A case's std body tells the
// runner what the case is:
//
// - `TestRunner.row(count)` in an `it_each` case: `count` rows. Row 0
//   ran in the first instance; each later row runs in an instance of its
//   own, and every row is reported (std-testing.it-each, .it-each.name).
// - `TestExecution.request(...)`: a property case. The property engine
//   (`PropertyEngine`, std.testing.engine) plans its cases, which run in
//   one instance while bodies succeed or are skipped: the examples first,
//   then a saved regression entry, replayed exactly, then `cases`
//   generated cases from consecutive seeds (std-testing.prop.examples,
//   .prop.regression-replay, .runner.case.seed-step). A discarded case does
//   not count, and more than 10 times `cases` discards fail the property
//   (std-testing.prop.discard, .prop.discard-limit). A failing case's node
//   keys are shrunk, at most `shrink` attempts, its shrunk nodes saved, and
//   the shrunk input's `Debug` text reported
//   (std-testing.prop.generate-and-shrink, .prop.regression-file, .prop.failure-input).
//
// Each run of a body gets a temporary directory of its own: the case's
// `tempDir` for the first, a numbered directory inside it for each later
// one, removed once that run ends (std-testing.temp-dir.per-run).
//
// One record per result goes to `emit`: its case's `test` index, then
// `status`, `trapped`, its captured output and its time. A trapped run's
// record adds its Wasm `frames`, and the `category` and `message` of its
// panic as the host recorded them, which a runner judges instead of the
// report on standard error. A row's record also has `row` and `rows`;
// an empty table is one record with `rows: 0` and no result. A property's
// record adds its failing input's text as `input` and an optional runner
// `failure` when fresh replay cannot reproduce it. An update
// run's record adds `updates`, its recorded snapshots (`encodeUpdates`).
//
// `judge` handles results for a runner that reads these records itself
// (the playground; `hd test` judges them in selfhost/src/command/test_report.hd).

import { EndCase, heapBuffer } from "./core.ts";
import type { Host, Sink } from "./core.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;

/** The files of a test run: temporary directories, snapshots, regression streams. */
export interface TestFiles {
  join(dir: string, name: string): string;
  read(path: string): string | null;
  write(path: string, text: string): void;
  remove(dir: string): void;
}

export interface CaseConfig {
  test: number;
  init: number;
  kind: string;
  expectPanic?: string | null;
  tempDir: string | null;
  seed: number | null;
  grants: Record<string, false | string[]>;
  // What its `Args.program` returns; the run's `program` when absent.
  program?: string;
  snapshot?: { dir: string; shown?: string | null; slug: string; update: boolean } | null;
  regression?: { file: string; shown?: string } | null;
}

export interface RunConfig {
  program: string;
  args: string[];
  // The program's frame classes, one per function index: `h` hidden, `s`
  // std, `u` user (std-testing.prop.origin).
  frames?: string;
  programs?: null;
  cases: CaseConfig[];
}

export interface CaseRecord extends DynamicRecord {
  test: number;
  row?: number;
  rows?: number;
  status?: number;
  trapped?: boolean;
  stdout?: string;
  stderr?: string;
  us?: number;
  frames?: [number, number][];
  input?: string;
  failure?: string;
  // A notice for the case's report, such as an ignored regression file.
  notice?: string;
  // Summary of cases dropped past the property draw limit.
  overruns?: string;
  skipped?: string;
  category?: string;
  message?: string;
}

export interface RunCasesOptions {
  module: WebAssembly.Module;
  // The property engine's module (std.testing.engine), when a property
  // case runs, or a stand-in that answers its steps.
  engine?: WebAssembly.Module | EngineSteps | null;
  config: RunConfig;
  createHost(sink: Sink, env: DynamicRecord): Host;
  files: TestFiles;
  notify(message: { type: string } & DynamicRecord): void;
  emit(record: CaseRecord): void;
}

export interface Panic {
  category: string;
  message: string;
  debug: string[];
}

export interface JudgedRecord {
  skipped?: string;
  failure?: string;
  status: number;
  trapped: boolean;
  stderr: string;
  category?: string;
  message?: string;
}

export type Verdict =
  | { outcome: "passed" }
  | { outcome: "ignored"; message: string }
  | { outcome: "failed"; message: string }
  | ({ outcome: "panicked" } & Panic);

// The wall clock, comparable across threads.
const now = () => performance.timeOrigin + performance.now();

function finishRun({ live, ran, dir, started, updates, files }: DynamicRecord): DynamicRecord {
  const { host, io } = live;
  const { trapped, ended, frames, panic } = ran;
  const skipped: string | undefined = live.env.runner.skipped();
  const leaks = host.leaks?.() ?? [];
  const leaked = skipped === undefined && !trapped && ran.status === 0 && leaks.length > 0;
  const status = leaked ? 1 : ran.status;
  if (leaked) {
    io.stderr += leakReport(leaks);
  }
  const st = host.core.st;
  if (dir && st.tempMade) {
    files.remove(dir);
  }
  if (st.ownTemp) {
    files.remove(st.ownTemp);
    st.ownTemp = null;
  }
  return {
    release: trapped || status !== 0 || ended,
    result: {
      status,
      trapped,
      ended,
      skipped,
      stdout: io.stdout,
      stderr: io.stderr,
      us: Math.round((performance.now() - started) * 1000),
      frames,
      panic: panic ?? null,
      updates,
    },
  };
}

// What one run of the cases needs from its platform:
//
// - `module`: the compiled test program; `config`: the run's
//   configuration (`program`, `args`, `programs` and per case its `test`
//   and `init` export indices, `kind`, `tempDir`, `seed`, `grants`,
//   `snapshot` and `regression`; test.ts has the format).
// - `createHost(sink, env)`: a host for one instance.
// - `files`: `join(dir, name)`, `read(path)` (the text, or null when there
//   is no such file), `write(path, text)` (making its directory) and
//   `remove(dir)`, for the temporary directories and regression files.
// - `notify(message)`: what the case loop is doing, for a supervisor that
//   stops a body running past its timeout: `case` (`ci`), `rows`
//   (`rows`), `row` (`row`), `limit` (`at`, the end of a `--time-limit`
//   for the case or row that began), `deadline` (`at`, `ms`), `fact`
//   (`label`, of the facts body that runs, or null), `input` (`text`, of
//   the property case whose body is about to run) and `done`.
// - `emit(record)`: one result.
// What the runner asks of the property engine: one step at a time.
export interface EngineSteps {
  step(input: Dynamic): Dynamic;
}

class Runner {
  module: WebAssembly.Module;
  engineModule: WebAssembly.Module | EngineSteps | null;
  #engine: EngineSteps | null = null;
  config: Dynamic;
  createHost: RunCasesOptions["createHost"];
  files: TestFiles;
  notify: RunCasesOptions["notify"];
  emit: RunCasesOptions["emit"];
  deadline: number | null;
  live: Dynamic = null;

  constructor({ module, engine, config, createHost, files, notify, emit }: RunCasesOptions) {
    this.module = module;
    this.engineModule = engine ?? null;
    this.config = config;
    this.createHost = createHost;
    this.files = files;
    this.notify = notify;
    this.emit = emit;
    // When the `--time-limit` of the case or row now running ends
    // (`config.timeLimitMs`; cli.limit.test), or null.
    this.deadline = null;
  }

  // Starts the time limit of a case, or of the next row of a table; the
  // runs of a property case share the case's.
  begin(): void {
    const ms = this.config.timeLimitMs ?? null;
    if (ms === null) {
      return;
    }
    this.deadline = now() + ms;
    this.notify({ type: "limit", at: this.deadline });
  }

  release(): void {
    this.live?.host.close();
    this.live = null;
  }

  // This worker's property engine, made at its first property case.
  engine(): EngineSteps {
    if (this.#engine === null) {
      const engine = this.engineModule;
      if (engine === null) {
        throw new Error("internal: no property engine was built");
      }
      this.#engine =
        engine instanceof WebAssembly.Module ? new PropertyEngine(engine, this.createHost) : engine;
    }
    return this.#engine;
  }

  createLive(context: Dynamic, dir: string | null, runner: Dynamic, updates: Dynamic): Dynamic {
    const io = { stdout: "", stderr: "" };
    const env = {
      args: this.config.args,
      program: context.program ?? this.config.program,
      programs: this.config.programs ?? null,
      processLauncher: this.config.processLauncher,
      stdin: null,
      grants: context.grants,
      tempDir: dir,
      seed: context.seed,
      snapshot: context.snapshot ?? null,
      updates,
      runner,
      deadline: this.deadline,
    };
    const host = this.createHost(
      {
        out: (text: string) => {
          io.stdout += text;
        },
        err: (text: string) => {
          io.stderr += text;
        },
        fact: (label: string | null) => this.notify({ type: "fact", label }),
      },
      env,
    );
    return { host, env, io, instance: null };
  }

  prepareLive(context: Dynamic, dir: string | null, runner: Dynamic, updates: Dynamic): Dynamic {
    if (!this.live) {
      this.live = this.createLive(context, dir, runner, updates);
    }
    const { host, env, io } = this.live;
    io.stdout = "";
    io.stderr = "";
    Object.assign(env, { runner, tempDir: dir, updates });
    Object.assign(host.core.st, {
      reported: false,
      panic: null,
      timeoutMs: null,
      deadline: host.core.st.baseDeadline,
      snapshots: 0,
      tempMade: false,
      payload: null,
    });
    return this.live;
  }

  async execute(live: Dynamic, context: Dynamic): Promise<Dynamic> {
    const fresh = live.instance === null;
    if (fresh) {
      live.instance = await WebAssembly.instantiate(this.module, live.host.imports);
    }
    // One export each runs a module's inits and a case, by number (#1902).
    // A retained instance has already initialized its modules.
    return live.host.run(live.instance, fresh ? "hd.test.init" : null, "hd.test", {
      test: { module: context.init, case: context.test },
    });
  }

  // Successful property bodies retain their instance and import object.
  // Rows and failures get a fresh instance; a shrink attempt after a pass
  // reuses it unless the engine asks for a fresh one (Q11).
  async runOnce(context: Dynamic, k: number, runner: Dynamic, reuse = false): Promise<Dynamic> {
    const dir =
      context.tempDir && k > 0 ? this.files.join(context.tempDir, String(k)) : context.tempDir;
    const updates = context.snapshot?.update && context.kind === "it" ? [] : null;
    if (!reuse) {
      this.release();
    }
    const live = this.prepareLive(context, dir, runner, updates);
    const started = performance.now();
    const ran = await this.execute(live, context);
    // A case that trapped before `show` leaves its nodes in its draw
    // buffer, written before the trap (std-testing.runner.buffer).
    runner?.read?.(heapBuffer(live.host.core.st));
    this.notify({ type: "done" });
    const finished = finishRun({ live, ran, dir, started, updates, files: this.files });
    if (finished.release) {
      this.release();
    }
    return finished.result;
  }
}

// The failure message of a run that left host handles open: each kind
// with its count (cli.test.leak.message).
const leakReport = (leaks: [string, number][]): string =>
  `the test case ended with open handles: ${leaks.map(([kind, count]) => `${count} ${kind}`).join(", ")}\n`;

// A trapped run's record adds its Wasm frames, [function, offset] pairs
// innermost first, when the trap had any.
const result = (context: Dynamic, result: Dynamic, extra: DynamicRecord = {}): CaseRecord => ({
  test: context.test,
  ...extra,
  status: result.status,
  trapped: result.trapped,
  stdout: result.stdout,
  stderr: result.stderr,
  us: result.us,
  ...(result.trapped && result.panic
    ? { category: result.panic.category, message: result.panic.message }
    : {}),
  ...(result.trapped && result.frames?.length ? { frames: result.frames } : {}),
  ...(result.failure === undefined ? {} : { failure: result.failure }),
  ...(result.skipped === undefined ? {} : { skipped: result.skipped }),
  ...(result.updates?.length ? { updates: encodeUpdates(result.updates) } : {}),
});

// The snapshots an update run recorded, as one string: each text as a JSON
// string, one per line.
const encodeUpdates = (updates: string[]): string =>
  updates.map((text) => JSON.stringify(text)).join("\n");

// The format version of a property case's draw buffer, which its header
// carries (`draw_format` in lib/std/testing.hd).
// What one run of a property case did: the case it ran, its draw buffer's
// address and bytes, header first, which the engine reads, and its input's
// text once shown.
class Run {
  shown: string | null = null;
  plan: Dynamic = null;
  skipped?: string;
  buffer: number | null = null;
  read = false;
  bytes: Uint8Array | null = null;
}

// A view of the heap the last draw buffer was read in, kept while the heap
// keeps its bytes.
let heapView: DataView | null = null;

// Reads a run's draw buffer in `heap` (std-testing.runner.buffer): its
// 16-byte header, whose third word is its entries' length, and those
// entries, copied. With no readable heap the run has none.
function readDraws(run: Run, heap: ArrayBufferLike | null): void {
  if (run.buffer === null || run.read) {
    return;
  }
  run.read = true;
  if (heap === null || run.buffer + 16 > heap.byteLength) {
    return;
  }
  if (heapView?.buffer !== heap) {
    heapView = new DataView(heap);
  }
  const length = heapView.getUint32(run.buffer + 8, true);
  if (run.buffer + 16 + length <= heap.byteLength) {
    run.bytes = new Uint8Array(heap, run.buffer, 16 + length).slice();
  }
}

// The runner state of one configured case, and the hooks that each of its
// instances calls.
// The property engine's instance (std.testing.engine): one per worker,
// apart from the test module's instances, so it runs no user code and
// shares no memory with it. The runner drives it one step at a time: the
// step's input waits here, the engine's one case entry runs, and it leaves
// its answer (TestEngine.input, TestEngine.answer). Cost per step: the
// input's and the answer's encoding plus the step's own work.
export class PropertyEngine implements EngineSteps {
  #input: Dynamic = null;
  #answer: Dynamic = null;
  #err = "";
  #run: () => number;

  constructor(module: WebAssembly.Module, createHost: RunCasesOptions["createHost"]) {
    const host = createHost(
      {
        out: () => {},
        err: (text: string) => {
          this.#err += text;
        },
      },
      {
        args: [],
        program: "hd-engine",
        grants: {},
        synchronous: true,
        engine: {
          input: () => this.#input,
          answer: (step: Dynamic) => {
            this.#answer = step;
          },
        },
      },
    );
    const instance = new WebAssembly.Instance(module, host.imports as WebAssembly.Imports);
    const exports = instance.exports as Record<string, (...args: number[]) => number>;
    host.prime(instance);
    exports["hd.test.init"]!(0);
    this.#run = () => {
      host.prime(instance);
      return exports["hd.test"]!(0, 0);
    };
  }

  // One step: the engine reads `input` and answers. A trap in the engine
  // is an engine fault, never the property's.
  step(input: Dynamic): Dynamic {
    this.#input = input;
    this.#answer = null;
    let status: number;
    try {
      status = this.#run();
    } catch (error) {
      throw new Error(`the property engine failed; this is a bug in hd: ${error}\n${this.#err}`);
    }
    const answer = this.#answer;
    if (status !== 0 || answer === null) {
      throw new Error(`the property engine gave no answer; this is a bug in hd: ${this.#err}`);
    }
    return answer;
  }
}

class Case {
  runner: Runner;
  context: Dynamic;
  kind: string | null;
  row: number;
  rows: number;
  prop: Property | null;

  constructor(runner: Runner, context: Dynamic) {
    this.runner = runner;
    this.context = context;
    this.kind = null;
    this.row = 0;
    this.rows = 0;
    this.prop = null;
  }

  hooks(run: Run): DynamicRecord {
    const notify = this.runner.notify;
    return {
      skip: (reason: string) => {
        run.skipped = reason;
      },
      skipped: () => run.skipped,
      // Only an `it_each` case runs rows; any other case runs row 0.
      row: (count: number) => {
        if (this.kind === null && this.context.kind === "it_each") {
          this.kind = "rows";
          this.rows = count;
          notify({ type: "rows", rows: count });
        }
        return this.row;
      },
      // A supervisor stops a run still going a little past this.
      timeout: (ms: number) => notify({ type: "deadline", at: now() + ms, ms }),
      slugSuffix: () => (this.kind === "rows" ? `.${this.row}` : ""),
      start: (cases: number, shrink: number, examples: number) => {
        if (this.kind === null) {
          this.kind = "prop";
          this.prop = new Property({
            c: this.context,
            files: this.runner.files,
            cases,
            shrink,
            examples,
            engine: this.runner.engine(),
            classes: this.runner.config.frames ?? "",
          });
        }
        const plan = this.prop!.next();
        if (plan === null) {
          throw new EndCase();
        }
        run.plan = plan;
        return plan;
      },
      buffer: (address: number) => {
        run.buffer = address;
      },
      show: (text: string, heap: ArrayBufferLike | null) => {
        readDraws(run, heap);
        if (run.shown === null) {
          run.shown = text;
          // Forward the formatted input before the body runs so a supervisor
          // terminating this worker on a time limit can still report it
          // (std-testing.prop.failure-input).
          if (text !== "") {
            notify({ type: "input", text });
          }
        }
      },
      read: (heap: ArrayBufferLike | null) => readDraws(run, heap),
    };
  }
}

// A property's host side (spec/std/testing.md#runner-capabilities): a case
// the engine asked for, and a batch of generated cases with how many ran.
class Property {
  engine: EngineSteps;
  pending: Dynamic = null;
  batch: { first: Dynamic; count: number; at: number } | null = null;

  // Starts the property in the engine with the caps the first execution
  // reports, its base seed (cli.test.seed), its regression file's text and
  // the program's frame classes.
  constructor({ c, files, cases, shrink, examples, engine, classes }: DynamicRecord) {
    this.engine = engine;
    const spec = {
      cases,
      shrink,
      examples,
      seed: BigInt(c.seed ?? 0),
      saved: c.regression ? files.read(c.regression.file) : null,
      expect_panic: c.expectPanic ?? null,
      classes,
      strict: c.shrinkFresh === true,
    };
    this.plan(engine.step({ tag: "Start", spec }));
  }

  // Keeps the case or batch the engine names.
  plan(step: Dynamic): void {
    if (step.tag === "Run") {
      this.pending = step.run.request;
    } else if (step.tag === "Batch") {
      this.batch = { first: step.request, count: step.count, at: 0 };
    }
  }

  // The case the next `request` returns, or null when nothing is left: a
  // batch's `at`th case has its seed and size `at` more than the first's.
  next(): Dynamic {
    const pending = this.pending;
    this.pending = null;
    const batch = this.batch;
    if (pending !== null || batch === null) {
      return pending;
    }
    return {
      ...batch.first,
      seed: batch.first.seed + BigInt(batch.at),
      size: batch.first.size + batch.at,
    };
  }

  // What the engine hears after a run: the run, a batch's end, or null
  // while a batch goes on.
  after(passed: boolean, record: () => Dynamic): Dynamic {
    const batch = this.batch;
    this.batch = null;
    if (batch === null) {
      return { tag: "Ran", record: record() };
    }
    if (passed && batch.at + 1 < batch.count) {
      this.batch = { ...batch, at: batch.at + 1 };
      return null;
    }
    const stopped = passed ? null : record();
    return { tag: "Batched", result: { passed: batch.at + (passed ? 1 : 0), stopped } };
  }
}

// A run as the engine reads it (std.testing.engine.CaseRecord).
const recordOf = ({ run, r: ran, reused }: Dynamic): Dynamic => ({
  request: run.plan,
  buffer: run.bytes,
  failed: ran.trapped || ran.status !== 0,
  ended: ran.ended === true,
  skipped: ran.skipped ?? null,
  category: ran.trapped ? (ran.panic?.category ?? null) : null,
  message: ran.trapped ? (ran.panic?.message ?? null) : null,
  frames: (ran.frames ?? []).map(([fn, at]: number[]) => (BigInt(fn!) << 32n) | BigInt(at!)),
  shown: run.shown,
  reused,
});

// Whether a batch goes on after a run: no failure, no end, and no status
// in its draw buffer's header.
const passes = ({ run, r: ran }: Dynamic): boolean =>
  !ran.trapped &&
  ran.status === 0 &&
  ran.ended !== true &&
  (run.bytes === null || (run.bytes[4] | run.bytes[5] | run.bytes[6] | run.bytes[7]) === 0);

// The run a report shows: a kept run, the property's first run for a pass,
// or none for a failure without a run (the discard limit).
function reportedRun(report: Dynamic, kept: Dynamic[], first: Dynamic): Dynamic {
  if (report.run !== null) {
    return kept[report.run].r;
  }
  return report.failed ? { status: 1, trapped: false, stdout: "", stderr: "" } : first;
}

// The record of the engine's report, and the regression file it saves.
function reportOf({ context, report, kept, first, us }: DynamicRecord): Dynamic {
  const base = reportedRun(report, kept, first);
  const shown = report.panicked ? base : { ...base, status: report.failed ? 1 : 0, trapped: false };
  const extra = Object.fromEntries(
    ["input", "notice", "shrink", "overruns"]
      .filter((key) => report[key] != null)
      .map((key) => [key, report[key]]),
  );
  const run = {
    ...shown,
    stderr: report.stderr + shown.stderr,
    us,
    failure: report.failure ?? undefined,
    skipped: report.skipped ?? undefined,
  };
  const regression =
    report.regression !== null && context.regression
      ? { file: context.regression.file, text: report.regression }
      : null;
  return { record: result(context, run, extra), regression };
}

// Runs a property: the engine plans, reproduces, shrinks and reports
// (std.testing.engine); the runner runs each case it asks for, in the
// instance before when that one passed and the engine allows it, and keeps
// the runs the engine asks it to keep for the report. Each report a
// shrink would give if stopped goes to the supervisor, so a timeout that
// stops this worker still reports and saves it (std-testing.prop.shrink-timeout).
async function runPropertyCases({
  runner,
  c,
  ctl,
  first,
  firstResult,
}: DynamicRecord): Promise<void> {
  const property: Property = ctl.prop;
  const kept: Dynamic[] = [];
  let count = 1;
  let us = firstResult.us;
  let last = { run: first, r: firstResult, reused: false };
  for (;;) {
    const input = property.after(passes(last), () => recordOf(last));
    let reuse = !last.r.trapped && last.r.status === 0;
    const step = input === null ? null : property.engine.step(input);
    if (step?.tag === "Report") {
      if (step.report.keep) {
        kept.push(last);
      }
      const { record, regression } = reportOf({
        context: c,
        report: step.report,
        kept,
        first: firstResult,
        us,
      });
      if (regression !== null) {
        runner.files.write(regression.file, regression.text);
      }
      runner.emit(record);
      return;
    }
    if (step?.tag === "Run") {
      if (step.run.keep) {
        kept.push(last);
      }
      reuse &&= !step.run.fresh;
      if (step.run.fallback !== null) {
        const fallback = { context: c, report: step.run.fallback, kept, first: firstResult, us };
        runner.notify({ type: "best", ...reportOf(fallback) });
      }
    }
    if (step !== null) {
      property.plan(step);
    }
    const run = new Run();
    const ran = await runner.runOnce(c, count++, ctl.hooks(run), reuse);
    us += ran.us;
    last = { run, r: ran, reused: reuse };
  }
}

// Runs the cases of `options.config` from `start` (a case index, and for a
// table resumed after a stopped row, its next row and its row count) and
// emits each result; `options` is described at `Runner`.
export async function runCases(
  options: RunCasesOptions,
  start: { case: number; row: number; rows: number } = { case: 0, row: 0, rows: 0 },
): Promise<void> {
  const runner = new Runner(options);
  const { cases } = runner.config;
  try {
    for (let ci = start.case; ci < cases.length; ci++) {
      const context = cases[ci];
      runner.notify({ type: "case", ci });
      runner.release();
      runner.begin();
      const ctl = new Case(runner, context);
      // Every row runs; one failing row hides no other.
      const rowsFrom = async (from: number, rows: number): Promise<void> => {
        for (let row = from; row < rows; row++) {
          ctl.row = row;
          runner.notify({ type: "row", row });
          runner.begin();
          runner.emit(
            result(context, await runner.runOnce(context, row, ctl.hooks(new Run())), {
              row,
              rows,
            }),
          );
        }
      };
      // A table resumed after a row its supervisor stopped.
      if (ci === start.case && start.row > 0) {
        ctl.kind = "rows";
        ctl.rows = start.rows;
        await rowsFrom(start.row, start.rows);
        continue;
      }
      const first = new Run();
      const caseResult = await runner.runOnce(context, 0, ctl.hooks(first));
      if (ctl.kind === "rows") {
        const rows = ctl.rows;
        if (rows === 0) {
          runner.emit({ test: context.test, row: 0, rows: 0 });
          continue;
        }
        runner.emit(result(context, caseResult, { row: 0, rows }));
        await rowsFrom(1, rows);
      } else if (ctl.kind === "prop") {
        await runPropertyCases({ runner, c: context, ctl, first, firstResult: caseResult });
      } else {
        runner.emit(result(context, caseResult));
      }
    }
  } finally {
    runner.release();
  }
}

// The category and message of a trapped run's panic, as its record has
// them from the host, and the other lines of its standard error, the
// `dbg` output before the report (cli.dbg.test). A record with no panic
// is the runner's own failure, `internal`.
function panicOf(record: JudgedRecord): Panic {
  const stderr = record.stderr ?? "";
  if (record.category === undefined) {
    return { category: "internal", message: stderr.trim(), debug: [] };
  }
  const { category, message = "" } = record;
  const before = [`panic: ${category}: ${message}\n`, `panic: ${category}\n`]
    .filter((report) => stderr.endsWith(report))
    .map((report) => stderr.slice(0, stderr.length - report.length))[0];
  const debug = (before ?? stderr).split("\n").filter((line) => line !== "");
  return {
    category,
    message,
    debug,
  };
}

// What one result record of the case `expectPanic` (its `expect_panic`
// option, or null) comes to (module.testing.passes, module.testing.fail-cases,
// module.testing.expect-panic-fail): `{ outcome: "passed" }`, `{ outcome:
// "failed", message }`, or `{ outcome: "panicked", category, message,
// debug }`.
export function judge(record: JudgedRecord, expectPanic: string | null): Verdict {
  if (record.failure !== undefined) {
    return { outcome: "failed", message: record.failure };
  }
  if (record.skipped !== undefined) {
    return { outcome: "ignored", message: record.skipped };
  }
  if (record.trapped) {
    const panic = panicOf(record);
    if (panic.category === expectPanic) {
      return { outcome: "passed" };
    }
    return { outcome: "panicked", ...panic };
  }
  if (expectPanic !== null) {
    return {
      outcome: "failed",
      message: `the case completed, but it expects the panic \`${expectPanic}\``,
    };
  }
  if (record.status === 0) {
    return { outcome: "passed" };
  }
  const text = record.stderr.trimEnd();
  return {
    outcome: "failed",
    message: text === "" ? `\`report()\` returned \`ExitCode(${record.status})\`` : text,
  };
}
