// The test runner's case loop, shared by `hd test` on Node (test.ts) and
// the playground (website/playground/src/rust-runner.ts). It uses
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
// (the playground; `hd test` judges them in test_cmd.rs).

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
  failure?: string;
  status: number;
  trapped: boolean;
  stderr: string;
  category?: string;
  message?: string;
}

export type Verdict =
  | { outcome: "passed" }
  | { outcome: "failed"; message: string }
  | ({ outcome: "panicked" } & Panic);

// The wall clock, comparable across threads.
const now = () => performance.timeOrigin + performance.now();

function finishRun({ live, ran, dir, started, updates, files }: DynamicRecord): DynamicRecord {
  const { host, io } = live;
  const { trapped, ended, frames, panic } = ran;
  const leaks = host.leaks?.() ?? [];
  const leaked = !trapped && ran.status === 0 && leaks.length > 0;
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
//   (`label`, of the facts body that runs, or null) and `done`.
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
      program: this.config.program,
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
  // Rows, failures and every shrink attempt get a fresh instance.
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
  ...(result.updates?.length ? { updates: encodeUpdates(result.updates) } : {}),
});

// The snapshots an update run recorded, as one string: each text as a JSON
// string, one per line.
const encodeUpdates = (updates: string[]): string =>
  updates.map((text) => JSON.stringify(text)).join("\n");

// The format version of a property case's draw buffer, which its header
// carries (`draw_format` in lib/std/testing.hd).
const DRAW_FORMAT = 1;

// Each draw-buffer entry kind's node keys and its width in words: an
// integer node, a float node, a span start, a span stop.
const ENTRIES: Record<number, [number, number]> = { 1: [1, 3], 2: [2, 4], 3: [0, 2], 4: [0, 1] };

// What one run of a property case did: its draw buffer's entries, whose
// node keys only a failure decodes, its input's text once shown, and what
// it was asked to run.
class Run {
  shown: string | null = null;
  plan: Dynamic = null;
  // The address of its draw buffer, whether that was read, its entries,
  // the status in its header, and whether the heap could not be read.
  buffer: number | null = null;
  read = false;
  entries: Uint8Array | null = null;
  status = 0;
  unavailable = false;
  #draws: bigint[] | null = null;
  #nodes: bigint[] = [];

  // The keys of its nodes, in order. A span is skipped; one a trap left
  // open ends at the buffer's end.
  get draws(): bigint[] {
    this.decode();
    return this.#draws!;
  }

  // Its nodes as an exact replay reads them: each node's entry tag and
  // value bits.
  get nodes(): bigint[] {
    this.decode();
    return this.#nodes;
  }

  decode(): void {
    if (this.#draws === null) {
      this.#draws = [];
      const entries = this.entries ?? new Uint8Array(0);
      const view = new DataView(entries.buffer, entries.byteOffset, entries.byteLength);
      const words = Math.floor(entries.length / 8);
      for (let at = 0; at < words;) {
        const tag = view.getUint32(at * 8, true) & 0xff;
        const entry = ENTRIES[tag];
        if (entry === undefined) {
          throw new Error(`the draw buffer has an entry of kind ${tag}`);
        }
        const [keys, width] = entry;
        if (keys > 0 && at + width <= words) {
          for (let key = 1; key <= keys; key++) {
            this.#draws.push(view.getBigInt64((at + key) * 8, true));
          }
          const word = (index: number): bigint => view.getBigInt64(index * 8, true);
          this.#nodes.push(word(at), word(at + width - 1));
        }
        at += width;
      }
    }
  }
}

// A view of the heap the last draw buffer was read in, kept while the heap
// keeps its bytes.
let heapView: DataView | null = null;

// Reads a run's draw buffer in `heap` (std-testing.runner.buffer): its
// header in place, and a copy of its entries. With no readable heap the
// run has no nodes, and its failure is not shrunk.
function readDraws(run: Run, heap: ArrayBufferLike | null): void {
  if (run.buffer === null || run.read) {
    return;
  }
  run.read = true;
  if (heap === null || run.buffer + 16 > heap.byteLength) {
    run.unavailable = true;
    return;
  }
  if (heapView?.buffer !== heap) {
    heapView = new DataView(heap);
  }
  const head = heapView;
  const version = head.getUint32(run.buffer, true);
  if (version !== DRAW_FORMAT) {
    throw new Error(
      `the draw buffer has format ${version}, and this runner reads format ${DRAW_FORMAT}`,
    );
  }
  run.status = head.getUint32(run.buffer + 4, true);
  const length = head.getUint32(run.buffer + 8, true);
  if (run.buffer + 16 + length > heap.byteLength) {
    run.unavailable = true;
    return;
  }
  run.entries = new Uint8Array(heap, run.buffer + 16, length).slice();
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
        }
      },
      read: (heap: ArrayBufferLike | null) => readDraws(run, heap),
    };
  }
}

// A property's host side (spec/std/testing.md#runner-capabilities): its
// `shrink` cap and regression file, the case the engine answered last,
// and a case the host runs itself, a replay or a shrink attempt.
class Property {
  shrink: number;
  seed: bigint;
  regression: Dynamic;
  // The notice of a regression file in another format, for the record.
  notice: string | null = null;
  engine: EngineSteps;
  queued: Dynamic = null;
  pending: Dynamic = null;
  retry: Dynamic = null;

  // Starts the property in the engine with the caps the first execution
  // reports, its base seed (cli.test.seed) and its saved failure.
  constructor({ c, files, cases, shrink, examples, engine }: DynamicRecord) {
    this.shrink = shrink;
    this.seed = BigInt(c.seed ?? 0);
    this.engine = engine;
    this.regression = c.regression ?? null;
    let saved: bigint[] | null = null;
    const text = this.regression ? files.read(this.regression.file) : null;
    if (text !== null) {
      saved = readRegression(text, this.regression.shown);
      if (saved === null) {
        this.notice = UNSUPPORTED;
      }
    }
    const spec = { cases, shrink, examples, seed: this.seed, saved };
    this.queue(engine.step({ tag: "Start", spec }));
  }

  // Keeps the engine's answer: the case to run next, or null.
  queue(step: Dynamic): Dynamic {
    this.queued = step.tag === "Run" ? step.request : null;
    return step;
  }

  // The case the next `request` returns, or null when nothing is left.
  next(): Dynamic {
    if (this.retry) {
      const plan = this.retry;
      this.retry = null;
      return plan;
    }
    if (this.pending !== null) {
      // A guided replay of a shrink candidate's keys
      // (std-testing.runner.case.mode).
      const { replay, size } = this.pending;
      this.pending = null;
      return { example: null, seed: this.seed, size, replay, mode: 1 };
    }
    const plan = this.queued;
    this.queued = null;
    return plan;
  }
}

// The failures that report as themselves, which no discard masks (Q9).
const FATAL = new Set(["stack-exhausted", "heap-exhausted", "time-limit"]);

// What a run of a property case came to (std-testing.prop.outcome),
// highest first: a fatal failure; the first of an invalid replay, a
// discard and a draw past the limit that its draw buffer's status holds;
// an ordinary failure; a pass. Whether a replay was valid is kept apart.
const STATUS = ["", "discard", "limit", "invalid"];
// Each outcome as the engine's `CaseOutcome` names it.
const OUTCOMES: Record<string, string> = {
  pass: "Passed",
  discard: "Discarded",
  limit: "DrawLimitExceeded",
  invalid: "InvalidReplay",
  fail: "Failed",
};
const outcome = (run: Run, result: Dynamic): string => {
  if (result.ended) {
    return "ended";
  }
  const failed = result.trapped || result.status !== 0;
  if (failed && result.trapped && FATAL.has(result.panic?.category)) {
    return "fail";
  }
  if (run.status !== 0) {
    return STATUS[run.status] ?? "invalid";
  }
  return failed ? "fail" : "pass";
};

// `a` is simpler than `b`: shorter, or as long and smaller key by key. A
// key is an unsigned node key that the `i64` exchange carries as its bit
// pattern.
const simpler = (left: bigint[], right: bigint[]): boolean => {
  if (left.length !== right.length) {
    return left.length < right.length;
  }
  for (let i = 0; i < left.length; i++) {
    if (left[i] !== right[i]) {
      return BigInt.asUintN(64, left[i]!) < BigInt.asUintN(64, right[i]!);
    }
  }
  return false;
};

// Shrinks a failing case's choice stream (std-testing.prop.generate-and-shrink): deletes
// blocks of draws, zeroes them, and moves each draw toward 0 by halving
// the distance, keeping each attempt that still fails with a simpler
// stream. Each attempt is a run of its own; there are at most `budget`.
async function tryShrink(state: Dynamic, stream: bigint[]): Promise<boolean> {
  if (state.left <= 0) {
    return false;
  }
  state.left -= 1;
  const got = await state.attempt(stream);
  if (got !== null && simpler(got.run.draws, state.best.run.draws)) {
    state.best = got;
    return true;
  }
  return false;
}

async function deleteDraws(state: Dynamic): Promise<void> {
  for (const k of [8, 4, 2, 1]) {
    for (let i = 0; i + k <= state.best.run.draws.length && state.left > 0;) {
      const draws = state.best.run.draws;
      if (await tryShrink(state, [...draws.slice(0, i), ...draws.slice(i + k)])) {
        state.improved = true;
      } else {
        i += 1;
      }
    }
  }
}

async function zeroDraws(state: Dynamic): Promise<void> {
  for (const k of [8, 4, 2, 1]) {
    for (let i = 0; i + k <= state.best.run.draws.length && state.left > 0; i++) {
      const draws = state.best.run.draws;
      if (draws.slice(i, i + k).every((value: bigint) => value === 0n)) {
        continue;
      }
      const candidate = [...draws];
      candidate.fill(0n, i, i + k);
      if (await tryShrink(state, candidate)) {
        state.improved = true;
      }
    }
  }
}

// Moves each key toward 0 by bisection among the keys of its parity, which
// keeps an integer key's sign (Hegel's zigzag index), then tries the key
// just below it once.
async function reduceDraws(state: Dynamic): Promise<void> {
  for (let i = 0; i < state.best.run.draws.length && state.left > 0; i++) {
    let lo = 0n;
    while (state.left > 0) {
      const draws = state.best.run.draws;
      const key = i < draws.length ? BigInt.asUintN(64, draws[i]) : 0n;
      if (key <= lo) {
        break;
      }
      let mid = lo + (key - lo) / 2n;
      mid += (mid ^ key) & 1n;
      const last = mid >= key;
      if (last) {
        mid = key - 1n;
      }
      const candidate = [...draws];
      candidate[i] = BigInt.asIntN(64, mid);
      if (await tryShrink(state, candidate)) {
        state.improved = true;
      } else if (last) {
        break;
      } else {
        lo = mid + 1n;
      }
    }
  }
}

async function shrink(
  failing: Dynamic,
  attempt: (stream: bigint[]) => Promise<Dynamic>,
  budget: number,
): Promise<Dynamic> {
  const state = { best: failing, left: budget, attempt, improved: true };
  while (state.improved && state.left > 0) {
    state.improved = false;
    await deleteDraws(state);
    await zeroDraws(state);
    await reduceDraws(state);
  }
  return state.best;
}

// Where a property's failure comes from (std-testing.prop.origin): its
// category, its site, the first raw frame that `classes` (the program's
// frame classes) does not class hidden, and the site's caller, the next
// such frame, when the site is a std function's. A resource exhaustion is
// its category and the outermost frame inside the property case (`p`),
// or its category alone. Origins compare as raw [function, offset]
// frames, within one run.
const originOf = (record: Dynamic, classes: string): string => {
  const category = record.trapped ? (record.panic?.category ?? null) : null;
  const frames: [number, number][] = record.frames ?? [];
  if (FATAL.has(category)) {
    const at = frames.findIndex(([fn]) => classes[fn] === "p");
    return JSON.stringify([category, at > 0 ? frames[at - 1] : null]);
  }
  const shown = frames.filter(([fn]) => classes[fn] !== "h");
  const site = shown[0] ?? null;
  const caller = site && "sp".includes(classes[site[0]] ?? "u") ? (shown[1] ?? null) : null;
  return JSON.stringify([category, site, caller]);
};

// Replays a failure found in a shared instance in a fresh one
// (std-testing.prop.reproduce): the replay to shrink, or why the property
// fails unshrunk. A replay that fails elsewhere gets a second fresh replay,
// which decides between earlier cases' state and nondeterminism.
async function reproduce(
  current: Dynamic,
  property: Property,
  again: (pending: Dynamic) => Promise<Dynamic>,
  origin: (got: Dynamic) => string,
): Promise<{ replayed: Dynamic; note: string } | { failure: string }> {
  const { run } = current;
  const replay = async (): Promise<Dynamic> => {
    // An exact replay of the nodes the case drew.
    property.retry = { ...run.plan, replay: [...run.nodes], mode: 2 };
    return again(null);
  };
  const replayed = await replay();
  const input = `input ${run.shown ?? ""} (seed ${run.plan.seed})`;
  if (replayed.outcome !== "fail" || replayed.run.status === 3) {
    const ended = { pass: "passed", fail: "drew other nodes", invalid: "drew other nodes" }[
      replayed.outcome as string
    ];
    return {
      failure: `${input} failed only after earlier cases ran in the same instance and ${ended ?? "was discarded"} when replayed in a fresh instance; the property depends on state left by earlier cases`,
    };
  }
  if (origin(replayed) !== origin(current)) {
    const second = await replay();
    if (second.outcome !== "fail" || origin(second) !== origin(replayed)) {
      return {
        failure: `${input} failed elsewhere when replayed in a fresh instance, and replayed again it did not fail there; the property is nondeterministic`,
      };
    }
    const text = (got: Dynamic): string => `${got.r.panic?.category}: ${got.r.panic?.message}`;
    const note = `first found at \`${text(current)}\` (state-dependent); shrinking \`${text(replayed)}\`\n`;
    return { replayed, note };
  }
  return { replayed, note: "" };
}

// Saves a shrunk failure's nodes at its origin
// (std-testing.prop.regression-file).
function saveRegression(runner: Runner, property: Property, failing: Dynamic): void {
  if (property.regression) {
    const origin = failing.r.trapped ? (failing.r.panic?.category ?? "failure") : "failure";
    runner.files.write(property.regression.file, writeRegression(origin, failing.run.nodes));
  }
}

async function reportPropertyFailure({
  runner,
  c,
  p,
  current,
  again,
  timing,
}: DynamicRecord): Promise<void> {
  const classes: string = runner.config.frames ?? "";
  const origin = (got: Dynamic): string => originOf(got.r, classes);
  let note = "";
  if (current.reused && current.run.plan) {
    const reproduced = await reproduce(current, p, again, origin);
    if ("failure" in reproduced) {
      const { failure } = reproduced;
      runner.emit(
        result(
          c,
          { ...current.r, status: 1, trapped: false, us: timing.total, failure },
          { input: current.run.shown ?? "" },
        ),
      );
      return;
    }
    current = reproduced.replayed;
    note = reproduced.note;
  }
  const { run } = current;
  const target = origin(current);
  // A failure of the expected category passes, unshrunk and unsaved
  // (std-testing.prop.expect-panic).
  const expected =
    c.expectPanic != null && current.r.trapped && current.r.panic?.category === c.expectPanic;
  let failing = current;
  if (run.plan && run.plan.example === null && !run.unavailable && !expected) {
    const size = run.plan.size;
    // Only a failure at the target's origin counts (std-testing.prop.origin).
    const attempt = async (stream: bigint[]) => {
      const got = await again({ replay: stream, size });
      return got.outcome === "fail" && origin(got) === target ? got : null;
    };
    failing = await shrink(current, attempt, p.shrink);
    saveRegression(runner, p, failing);
  }
  const caseResult = { ...failing.r, stderr: note + failing.r.stderr, us: timing.total };
  // A generator that trapped shows no input: its drawn prefix.
  const prefix = `the generator trapped after drawing [${nodeTexts(failing.run.nodes).join(", ")}]`;
  runner.emit(result(c, caseResult, { input: failing.run.shown ?? prefix }));
}

// Runs a property case to its end and reports it in one record.
// The first word and version of a regression file
// (std-testing.prop.regression-format): `hd-choices 1 <origin>`, then one
// node per line, `i <integer>` or `f 0x<bits>`. A file in another format
// is ignored with a notice (std-testing.prop.regression-unsupported).
const HEADER = "hd-choices 1";
const UNSUPPORTED =
  "Ignoring a regression entry from an unsupported format. The property will run with normal generation.";

// A saved failure's nodes, entry tag and value bits each, or null for a
// file in another format.
function readRegression(text: string, shown: string): bigint[] | null {
  const lines = text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");
  if (lines[0] !== HEADER && !lines[0]?.startsWith(`${HEADER} `)) {
    return null;
  }
  return lines.slice(1).flatMap((line) => {
    const [kind, value = ""] = line.split(" ");
    if (kind === "i" && /^-?[0-9]+$/.test(value)) {
      return [value.startsWith("-") ? 257n : 1n, BigInt.asIntN(64, BigInt(value))];
    }
    if (kind === "f" && /^0x[0-9a-f]{1,16}$/.test(value)) {
      return [2n, BigInt.asIntN(64, BigInt(value))];
    }
    throw new Error(`${shown}: invalid regression node ${JSON.stringify(line)}`);
  });
}

function writeRegression(origin: string, nodes: bigint[]): string {
  let text = `${HEADER} ${origin}\n`;
  for (const node of nodeTexts(nodes)) {
    text += `${node}\n`;
  }
  return text;
}

// Each node as a regression file writes it: `i <integer>` or `f 0x<bits>`.
function nodeTexts(nodes: bigint[]): string[] {
  const texts = [];
  for (let at = 0; at + 1 < nodes.length; at += 2) {
    const [tag, bits] = [nodes[at]!, nodes[at + 1]!];
    if (tag === 257n) {
      texts.push(`i ${bits}`);
    } else if (tag === 1n) {
      texts.push(`i ${BigInt.asUintN(64, bits)}`);
    } else {
      texts.push(`f 0x${BigInt.asUintN(64, bits).toString(16).padStart(16, "0")}`);
    }
  }
  return texts;
}

// Every record of a property carries the notice of an ignored regression
// file.
async function runProperty(options: DynamicRecord): Promise<void> {
  const { runner, ctl } = options;
  const emit = runner.emit;
  if (ctl.prop.notice !== null) {
    runner.emit = (record: CaseRecord) => emit({ ...record, notice: ctl.prop.notice });
  }
  try {
    await runPropertyCases(options);
  } finally {
    runner.emit = emit;
  }
}

async function runPropertyCases({
  runner,
  c,
  ctl,
  first,
  firstResult,
}: DynamicRecord): Promise<void> {
  const property = ctl.prop;
  let k = 1;
  const timing = { total: firstResult.us };
  const again = async (pending: Dynamic, reuse = false): Promise<Dynamic> => {
    property.pending = pending;
    const run = new Run();
    const result = await runner.runOnce(c, k++, ctl.hooks(run), reuse);
    timing.total += result.us;
    return { run, r: result, outcome: outcome(run, result), reused: reuse };
  };
  let current = { run: first, r: firstResult, outcome: outcome(first, firstResult) };
  for (;;) {
    const { run, outcome: caseOutcome } = current;
    if (caseOutcome === "ended") {
      break;
    }
    if (caseOutcome === "fail") {
      await reportPropertyFailure({ runner, c, p: property, current, again, timing });
      return;
    }
    // The engine counts the outcome and answers the next case
    // (std-testing.prop.discard-limit, std-testing.runner.start-case).
    const step = property.queue(
      property.engine.step({ tag: "Outcome", outcome: { tag: OUTCOMES[caseOutcome] } }),
    );
    if (step.tag === "DiscardLimit") {
      runner.emit(
        result(c, {
          status: 1,
          trapped: false,
          stdout: "",
          stderr: `the property discarded ${step.discarded} cases, more than 10 times its ${step.cases} cases\n`,
          us: timing.total,
        }),
      );
      return;
    }
    if (step.tag === "Done") {
      break;
    }
    // A case whose body did not run keeps its instance too (Q9).
    current = await again(null, !current.r.trapped && current.r.status === 0);
  }
  runner.emit(result(c, { ...firstResult, status: 0, trapped: false, us: timing.total }));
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
        await runProperty({ runner, c: context, ctl, first, firstResult: caseResult });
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
  // The host's `deadlock` report is the `suspension-deadlock` panic.
  return {
    category: category === "deadlock" ? "suspension-deadlock" : category,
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
