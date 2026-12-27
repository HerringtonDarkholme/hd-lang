/* oxlint-disable max-lines -- descriptive ABI identifiers push this legacy host past the limit. */
// The platform-neutral core of the JS host (V8 in Node, and browsers): the
// import object of the ABI in `hd_host_abi` (crates/hd_run_wasmtime/DESIGN.md §17.2,
// §17.10), built from the method descriptors and codecs generated from the
// ABI model (gen/abi.ts, over wire.ts's encoding of §17.4); the providers
// that need nothing from the platform (`Console`, `Clock`, `Random`,
// `Args`, `rt`, `prim`, and the test and property runners' hooks); and the
// entry driver of docs/compiler/wasm.md §14.4. It uses web-standard APIs
// only. A platform layer (node.ts, web.ts) adds the providers that touch
// the machine by passing `layer` to `createCoreHost`.
//
// - A provider is a host trait's methods as JS functions by name: each
//   takes its arguments and returns its result as plain values (wire.ts
//   says which), and `traitImports` makes the imports of §17.2 around it.
//   A method that never waits is one import; one that may wait is
//   `.start`, which returns `[status, value]`, then `.finish(h)`. Status 0:
//   done at once, the result is in the buffer and `value` is its length.
//   Status 1: pending, `value` is its handle. `hd:Console` `write_sync`
//   and `write_error_sync` never wait: each is one call, which may block
//   on output backpressure. `hd:Clock`
//   `sleep` completes when its duration has passed. External I/O can stay
//   pending through generic readiness and cancellation hooks; other methods
//   run synchronously and finish at once.
// - `hd:rt` `block()` waits synchronously for at least one completion,
//   writes the completed handles to the exchange buffer and returns their
//   count; `stderr(len)` writes the buffer's first `len` bytes to standard
//   error; `stdout(len)` holds them with the console's output (the REPL's
//   value line); `panic()` starts a panic stub's report: it writes
//   `panic: `, and the standard error written until the trap is the
//   report, whose category and message a run's result carries;
//   `fact(len)` marks that a facts body starts, its label in the buffer,
//   or ends (-1), and a panic report while one runs, the stub's or the
//   host's own, is `fact-evaluation-failed` naming it (factHead).
// - Each provider asks the grant before it touches a resource
//   (cli.host.default-profile.granted); a refused call returns the
//   method's `NotGranted` result, or `.None` and a notice for `Env.get`
//   (cli.cap.partial.refuse, cli.cap.env.*).
// - The driver: an init export, then a poll export until it is not -1;
//   while it is pending, the host waits for completions in its event loop
//   and hands them over with `hd.wake(n)`. A pending root with nothing
//   pending is a deadlock.
// - A REPL session (`createSession`) runs each input's module as an entry
//   in one growing set of instances, records a journal of its host calls
//   at the import call sites, and rebuilds itself from a journal
//   (journal.ts), as `hd_run_wasmtime`'s session does.
import { runStatus } from "./gen/run-status.ts";
import * as messages from "./gen/messages.ts";
import { millisecondsNanos, timePoint, timerMilliseconds } from "./time.ts";
import { OperationQueue } from "./operation-queue.ts";
import { bindPackageRuntime } from "./core-package.ts";
import { CrossError, WireHttpError as HttpError, METHODS } from "./gen/abi.ts";
import { Dec, decodeUtf8, Enc, Err, HostContract, Ok, str, variant } from "./wire.ts";
export { entryCancel, factHead, PROGRAM_TIME_LIMIT, reportIn } from "./run-support.ts";
import { completionDelay, factHead, PROGRAM_TIME_LIMIT, reportIn } from "./run-support.ts";
import type { End } from "./journal.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;
type ProviderFunction = (...args: Dynamic[]) => Dynamic;

interface StackSwitching {
  Suspending: new (call: ProviderFunction) => unknown;
  promising(call: ProviderFunction): ProviderFunction;
}

export function blockingStack(module: WebAssembly.Module | undefined): StackSwitching | null {
  const api = WebAssembly as typeof WebAssembly & Partial<StackSwitching>;
  // Inspect this input module once; other programs keep the synchronous
  // entry path, and no history or other module is searched.
  return typeof api.Suspending === "function" &&
    typeof api.promising === "function" &&
    module instanceof WebAssembly.Module &&
    WebAssembly.Module.imports(module).some((i) => i.module === "hd:rt" && i.name === "block")
    ? (api as StackSwitching)
    : null;
}

// The numbers a test program's dispatching entries take: `hd.test.init`'s
// module and `hd.test`'s case.
export interface TestEntry {
  readonly module: number;
  readonly case: number;
}

interface HostInstance {
  readonly exports: DynamicRecord;
}

export interface Sink {
  out(text: string): void;
  err(text: string): void;
  // A supervising thread may own this diagnostic, so the worker never writes it.
  programTimeLimit?(text: string): void;
  fact?(label: string | null): void;
  write?(fd: number, text: string): Dynamic;
  // Byte-oriented embeddings preserve octets; text-only displays decode chunks.
  // This callback returns Result<void, IoError>, unlike the text ConsoleError.
  write_bytes?(fd: number, bytes: Uint8Array): Dynamic;
}

export interface ProviderHttpPolicy {
  readonly coversHost: (host: string, port: number) => boolean;
  readonly isAsciiUrl: (text: string) => boolean;
  readonly writtenHost: (text: string) => string;
}

export interface ProviderConsolePolicy {
  readonly allows: () => boolean;
}

export interface ProviderInterfaceIdentity {
  readonly package: string;
  readonly version: string;
  readonly trait_path: string;
}

export type ReadinessSubscription = (ready: () => void) => void | (() => void);

export interface ProviderContext {
  readonly interfaceIdentity: ProviderInterfaceIdentity;
  readonly http: ProviderHttpPolicy;
  readonly console: ProviderConsolePolicy;
  signal: AbortSignal;
  instanceSignal: AbortSignal;
  pending<ResultValue>(
    poll: () => boolean,
    done: () => ResultValue,
    abort?: (() => void) | null,
    finish?: (() => ResultValue | undefined) | null,
    subscribe?: ReadinessSubscription | null,
  ): unknown;
}

export interface CoreEnv extends DynamicRecord {
  args?: string[];
  program?: string;
  grants?: Record<string, boolean | string[]>;
  module?: WebAssembly.Module;
  // A synchronous step driver cannot enter a JSPI promising stack.
  synchronous?: boolean;
  packageBindings?: ((runtime: unknown) => WebAssembly.Imports) | null;
  seed?: number | null;
  runner?: Dynamic;
  providers?: ((io: DynamicRecord) => DynamicRecord) | null;
  countAudit?: (rows: import("./checked-report.ts").CountPairRow[]) => void;
  // A thread's instance: the heap its program shares (module.rt.thread.heap).
  heap?: WebAssembly.Memory;
}

// Where a server provider listens, or the `ServerError` that refuses it
// (cli.cap.scope.server.*).
export type ListenAddress =
  | { ok: true; host: string; port: number }
  | {
      ok: false;
      error:
        | { tag: "Listen"; address: string; message: string }
        | { tag: "NotGranted"; address: string };
    };

export interface Grant {
  allows(key: string): boolean;
  listenAddress(port?: string | null): ListenAddress;
  limited(key: string): boolean;
  coversPath(key: string, path: string, cwd?: string, follow?: boolean): boolean;
  coversHost(key: string, host: string, port?: number | null): boolean;
  coversHostName(key: string, host: string): boolean;
  coversName(key: string, name: string): boolean;
}

export interface RunResult {
  status: number;
  trapped: boolean;
  ended?: boolean;
  frames?: [number, number][];
  panic?: { category: string; message: string } | null;
  cancelled?: boolean;
}

export interface StepDriver {
  step(): { status: number; wakes: number };
}

export interface Host {
  imports: DynamicRecord;
  run(
    instance: HostInstance,
    init: string | null,
    poll: string,
    options?: { driver?: Dynamic; cancel?: Dynamic },
  ): Promise<RunResult>;
  // Use env.synchronous before instantiation when linking block imports
  // for this driver, so an available JSPI API cannot change its call mode.
  createDriver(instance: HostInstance, init?: string, poll?: string): StepDriver;
  prime(instance: HostInstance): void;
  close(): void;
  leaks(): [string, number][];
  args: string[];
  program: string;
  grant: Dynamic;
  seed: number | null;
  tempDir?: () => string;
  core: DynamicRecord;
}

export interface InputOutcome {
  status: number | null;
  end: End;
  joined: boolean;
  error?: string | null;
}

export interface Ran {
  kept: number[];
  skipped: number[];
  dropped: number[];
  reason: string | null;
  live: InputOutcome | null;
}

export interface Session {
  run(
    wasm: Uint8Array,
    sources: Iterable<readonly [number, string]>,
    live?: number | null,
    journal?: Uint8Array | null,
  ): Promise<Ran>;
  clear(): void;
  journal(): Uint8Array | null;
  setJournalCap(cap: number): void;
  takeJournalNotice(): boolean;
  stop(): void;
  hostCalls(): number;
  checkpointStats(): {
    epochs: number;
    archivedJournals: number;
    archivedBytes: number;
    snapshotBytes: number;
    activeJournalBytes: number;
  };
  close(): void;
}

export { HostContract };

export class Deadlock extends Error {}

// Thrown by a test runner's `TestExecution.request` when the case has
// nothing left to run: the instance ends, and the runner counts the case
// as discarded (std-testing.runner.examples-done).
export class EndCase extends Error {}

// A test body that ran longer than its `timeout`, or a program past its
// `--time-limit` (cli.limit.time): the `time-limit` panic
// (std-testing.option.timeout-any-duration, flow.panic.time-limit).
export class TimeLimit extends Error {}

// A trap's stack holds every Wasm frame, not V8's default ten: a panic
// report lists them all (cli.test.report.frame). A stack is captured only
// when an error is made, so a run that never traps pays nothing.
Error.stackTraceLimit = Infinity;

// The Wasm frames of a trap's stack, innermost first, as [function index,
// module byte offset] pairs from V8's `wasm-function[i]:0xOFF`; the test
// command maps them through the module's line table (docs/compiler/wasm.md §15.9).
const wasmFrames = (error: Dynamic): [number, number][] =>
  Array.from(
    String(error.stack ?? "").matchAll(/wasm-function\[(\d+)\]:0x([0-9a-f]+)/g),
    (message) => [Number(message[1]), parseInt(message[2], 16)],
  );

// The panic report of a body that overran its timeout of `ms`
// milliseconds.
export const timeLimitReport = (ms: number): string =>
  `panic: ${messages.TEST_TIMEOUT_CATEGORY}: ${messages.test_timeout(ms)}\n`;

// What `hd.poll` returns for a root that ended cancelled, its cleanup run
// to its end, and one less when a part of it was cut short
// (selfhost/src/emit/rt/entry.hd, req.entry.cancelled).
const CANCELLED_END = -2;

// The start of every panic report after its `panic: `, the instance's
// and the host's own, while the facts labeled `fact` are evaluated, or ""
// when none are (`fact` null): a panic while a facts body runs is
// `fact-evaluation-failed`, naming its facts before the original category
// (annot.fact.eval.panic-runtime).
// The host's own panic report `report`, `panic: CATEGORY: MESSAGE` and a
// newline, as it is written while the facts labeled `fact` are evaluated.
// The category and message of a recorded panic report, the text after
// `panic: `: `CATEGORY: MESSAGE` and a newline, or `CATEGORY` alone. The
// category is the compiler's or the host's, never program text, so the
// first `: ` ends it; the message is the rest, whatever it holds.
export const panicOfReport = (report: string): { category: string; message: string } => {
  const text = report.endsWith("\n") ? report.slice(0, -1) : report;
  const colon = text.indexOf(": ");
  return colon < 0
    ? { category: text, message: "" }
    : { category: text.slice(0, colon), message: text.slice(colon + 2) };
};

// Whether `text` can be an `Http` request URL (std-http.url.valid,
// .non-ascii, .no-normalize): RFC 3986 has no space, control or non-ASCII
// character, and a provider does not percent-decode or IDNA-map a host.
// `new URL` does both, so a program's URL is checked before it is parsed;
// a host is written in punycode.
export const isAsciiUrl = (text: string): boolean => {
  if (!/^[\x21-\x7e]*$/.test(text)) {
    return false;
  }
  const authority = /^[a-z][a-z0-9+.-]*:\/\/([^/?#]*)/i.exec(text)?.[1] ?? "";
  return !authority.slice(authority.lastIndexOf("@") + 1).includes("%");
};

// `text` with its ASCII letters lowercased and every other character kept,
// as Rust's `to_ascii_lowercase` (cli.cap.scope.host.case): `toLowerCase`
// would turn the Kelvin sign (U+212A) into `k` and widen a grant.
const asciiLower = (text: string): string =>
  text.replace(/[A-Z]+/g, (letters) => letters.toLowerCase());

// The host of an absolute URL as written, in ASCII lowercase and without the
// brackets of an IPv6 literal (std-http.url.grant, .no-normalize): `new URL`
// rewrites `127.1` to `127.0.0.1` and drops a trailing dot's meaning, which
// a grant must not see.
export const writtenHost = (text: string): string => {
  const authority = /^[a-z][a-z0-9+.-]*:\/\/([^/?#]*)/i.exec(text)?.[1] ?? "";
  const hostport = authority.slice(authority.lastIndexOf("@") + 1);
  const v6 = /^\[([^\]]*)\]/.exec(hostport);
  return asciiLower(v6 ? v6[1]! : hostport.replace(/:[^:]*$/, ""));
};

// The port of an `Http`, `Net` or `HttpServer` entry, as hd_run's
// `EntryPort`: `null` when it gives none and covers every port, the port, or
// the text after the host's colon when that is no port number, as `99999`
// or `+80`. Such an entry covers nothing (cli.cap.scope.host.port).
type EntryPort = number | null | { readonly invalid: string };

const coversPort = (at: EntryPort, port: number | null): boolean =>
  at === null || (typeof at === "number" && at === port);

// An entry's host and port: `host`, `host:port`, `[v6]` or `[v6]:port`,
// as hd_run's `split_host` reads it, the port by `portNumber`.
function splitHost(entry: string): [string, EntryPort] {
  const port = (text: string): EntryPort => portNumber(text) ?? { invalid: text };
  if (entry.startsWith("[")) {
    const close = entry.indexOf("]");
    const after = entry.slice(close + 1);
    if (close < 0 || after === "") {
      return [entry.slice(1, close < 0 ? undefined : close), null];
    }
    return [
      entry.slice(1, close),
      after.startsWith(":") ? port(after.slice(1)) : { invalid: after },
    ];
  }
  const at = entry.lastIndexOf(":");
  if (at >= 0 && !entry.slice(0, at).includes(":")) {
    return [entry.slice(0, at), port(entry.slice(at + 1))];
  }
  return [entry, null];
}

// Whether an entry's host matches `host`, as hd_run's `host_matches`
// (cli.cap.scope.host.forms, .host.case): equal ignoring ASCII case, or for
// `*.example.com` a name ending in it.
const hostMatches = (offered: string, host: string): boolean =>
  offered.startsWith("*.")
    ? asciiLower(host).endsWith(asciiLower(offered.slice(1))) && host.length > offered.length - 1
    : asciiLower(offered) === asciiLower(host);

// `host:port`, with an IPv6 host in brackets, as Rust's `SocketAddr` prints it.
const joinAddress = (host: string, port: number | string): string =>
  host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`;

// Whether `host` is an IPv4 address in dotted decimal with no leading
// zeros, or an IPv6 address, as Rust's `IpAddr` parses them. The URL
// parser checks IPv6 in any JS host, with no `node:net`.
const IPV4_PART = "(25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)";
const IPV4 = new RegExp(`^${IPV4_PART}(\\.${IPV4_PART}){3}$`);
function isIpAddress(host: string): boolean {
  if (IPV4.test(host)) {
    return true;
  }
  if (!host.includes(":") || host.includes("%") || host.includes("]")) {
    return false;
  }
  try {
    new URL(`http://[${host}]/`);
    return true;
  } catch {
    return false;
  }
}

// The default listen address of a server with no `HttpServer` limit.
const SERVER_HOST = "127.0.0.1";
const SERVER_PORT = 8080;

// A decimal port number from 0 to 65535, digits only.
const portNumber = (text: string): number | null =>
  /^\d+$/.test(text) && Number(text) <= 65535 ? Number(text) : null;

const listenRefusal = (host: string, port: number | string, message: string): ListenAddress => ({
  ok: false,
  error: { tag: "Listen", address: joinAddress(host, port), message },
});

// The entry that a server listens on, at its port: with no limit
// (`entries` null), loopback; with `wanted` unset, the first entry at its
// port or 8080; else the first entry that covers `wanted`.
function chosenEntry(entries: string[] | null, wanted: number | null): [string, number] | null {
  if (entries === null) {
    return [SERVER_HOST, wanted ?? SERVER_PORT];
  }
  if (wanted === null) {
    const first = entries[0] === undefined ? undefined : splitHost(entries[0]);
    return first === undefined
      ? null
      : [first[0], typeof first[1] === "number" ? first[1] : SERVER_PORT];
  }
  const covering = entries.map(splitHost).find(([, at]) => coversPort(at, wanted));
  return covering === undefined ? null : [covering[0], wanted];
}

// cli.cap.scope.server.entry-port: with HD_SERVER_PORT unset, a first
// entry whose port is malformed names no address.
const malformedFirst = (first: [string, EntryPort] | null): ListenAddress | null =>
  first === null || first[1] === null || typeof first[1] === "number"
    ? null
    : listenRefusal(first[0], first[1].invalid, "the HttpServer entry's port is no port number");

// cli.cap.scope.server.*, the twin of hd_run's `Grants::listen_address`:
// where a server listens under the `HttpServer` limit `scope`, given
// `port`, the text of HD_SERVER_PORT when it is set. Cost: one pass over
// the entries.
function listenAddress(scope: boolean | string[] | null, port: string | null): ListenAddress {
  let entries: string[] | null = null;
  if (scope === false) {
    entries = [];
  } else if (Array.isArray(scope)) {
    entries = scope;
  }
  const first = entries?.[0] === undefined ? null : splitHost(entries[0]);
  const fallback = first === null ? SERVER_HOST : first[0];
  const wanted = port === null ? null : portNumber(port);
  if (port !== null && wanted === null) {
    return listenRefusal(fallback, port, "HD_SERVER_PORT is no port number");
  }
  const refusal = wanted === null ? malformedFirst(first) : null;
  if (refusal !== null) {
    return refusal;
  }
  const chosen = chosenEntry(entries, wanted);
  if (chosen === null) {
    const address = joinAddress(fallback, wanted ?? SERVER_PORT);
    return { ok: false, error: { tag: "NotGranted", address } };
  }
  const [host, at] = chosen;
  return isIpAddress(host)
    ? { ok: true, host, port: at }
    : listenRefusal(host, at, "a server listens only on an IP address");
}

// A program's capability grant as `hd` resolved it (Grant Precedence):
// each trait maps to `true`, unrestricted, `false`, a total deny, or its
// scope entries, whose paths are absolute and resolved; a trait it leaves
// out has no limit. A provider asks these before it touches a resource
// (cli.host.default-profile.granted), as `hd_run::Grants` does.
//
// `resolveTarget(path, cwd)` names the path a scope entry is compared with
// (cli.cap.scope.path.resolved); the Node layer resolves `..` and symbolic
// links, and a host with no file system leaves it out. `sep` is the
// separator of the paths it returns and of the entries: "\\" on Windows.
export function createGrant(
  limits: Record<string, boolean | string[]> = {},
  resolveTarget: (path: string, cwd?: string, follow?: boolean) => string = (path) => path,
  sep = "/",
  temporaryRoot?: () => string,
): Grant {
  // Expand the reserved OS-temp scope once at boundary setup, never per I/O.
  if (temporaryRoot !== undefined) {
    limits = Object.fromEntries(
      Object.entries(limits).map(([key, scope]) => [
        key,
        (key === "FsRead" || key === "FsWrite") && Array.isArray(scope)
          ? scope.map((entry) => (entry === "temp" ? temporaryRoot() : entry))
          : scope,
      ]),
    );
  }
  const limit = (key: string): boolean | string[] | null =>
    Object.hasOwn(limits, key) ? limits[key]! : null;
  const check = (key: string, covers: (entry: string) => boolean): boolean => {
    const scope = limit(key);
    if (scope === null || scope === true) {
      return true;
    }
    return scope === false ? false : scope.some(covers);
  };
  return {
    allows: (key: string) => limit(key) !== false,
    listenAddress: (port?: string | null) => listenAddress(limit("HttpServer"), port ?? null),
    limited: (key: string) => limit(key) !== null && limit(key) !== true,
    // An entry covers the file it names or every path under the directory
    // it names (cli.cap.scope.path); a relative path is from `cwd`. Only a
    // scoped grant resolves the path: an unrestricted grant or a total deny
    // answers without touching the file system (#1901). An operation that
    // does not `follow` a link at the last name acts on the link itself, so
    // both the link and where it leads must be covered (std-fs.link.itself);
    // `Grants::reach` on the Rust side.
    coversPath: (key: string, path: string, cwd?: string, follow = true) => {
      const scope = limit(key);
      if (!Array.isArray(scope)) {
        return scope !== false;
      }
      const covers = (target: string) =>
        scope.some(
          (entry) =>
            target === entry || target.startsWith(entry.endsWith(sep) ? entry : entry + sep),
        );
      // cost: one resolution, or two for an operation on a link, and one
      // comparison per entry for each.
      return (
        covers(resolveTarget(path, cwd)) && (follow || covers(resolveTarget(path, cwd, false)))
      );
    },
    // cli.cap.scope.host, .host.forms, cli.cap.scope.net.
    coversHost: (key: string, host: string, port: number | null = null) =>
      check(key, (entry) => {
        const [offered, at] = splitHost(entry);
        return hostMatches(offered, host) && coversPort(at, port);
      }),
    // cli.cap.scope.net.lookup: the host match, whatever port an entry
    // names, by an entry whose port is no malformed text.
    coversHostName: (key: string, host: string) =>
      check(key, (entry) => {
        const [offered, at] = splitHost(entry);
        return hostMatches(offered, host) && (at === null || typeof at === "number");
      }),
    // cli.cap.scope.env, .process, .sys.
    coversName: (key: string, name: string) => {
      // The Node layer supplies the native separator. Use its environment
      // name rule for get, names and vars, leaving Process and Sys exact.
      const fold = key === "Env" && sep === "\\";
      const selected = fold ? name.toUpperCase() : name;
      return check(key, (entry) => {
        const offered = fold ? entry.toUpperCase() : entry;
        return key === "Env" && offered.endsWith("*")
          ? selected.startsWith(offered.slice(0, -1))
          : offered === selected;
      });
    },
  };
}

// A synchronous sleep of `ms` milliseconds. Where `SharedArrayBuffer`
// exists and the context may block (Node, a worker), it waits with
// `Atomics.wait`. Elsewhere (a page that is not cross-origin isolated, or a
// browser's main thread) it spins until the deadline.
function sleeper(): (ms: number) => void {
  if (typeof SharedArrayBuffer === "function") {
    const cell = new Int32Array(new SharedArrayBuffer(4));
    try {
      Atomics.wait(cell, 0, 0, 0);
      return (ms: number) => {
        Atomics.wait(cell, 0, 0, ms);
      };
    } catch {
      // This context may not block.
    }
  }
  return (ms: number) => {
    const end = performance.now() + ms;
    while (performance.now() < end) {}
  };
}

// `hd:rt`: the runtime imports both hosts share (§17.2, §17.10).
function rtImports({
  sink,
  flush,
  view,
  st,
  complete,
  nextDeadline,
  waitForCompletion,
  deadlock,
  until,
  overran,
  stack,
  pathIsWindows,
}: DynamicRecord): Record<string, unknown> {
  const sleep = sleeper();
  const pause = (): number => {
    if (st.readyOnly) {
      throw new HostContract("a synchronous host wait is pending in a synchronous step driver");
    }
    const deadline = nextDeadline();
    if (deadline === null && !st.externalWaits.size) {
      deadlock();
    }
    flush();
    return Math.max(0, until(deadline ?? Infinity) - performance.now());
  };
  // Keep the guest call synchronous while its stack is suspended: the JS
  // event loop can publish Promise/timer completions, with one live wait.
  const resumed = async (ms: number, observed: object): Promise<number> => {
    for (;;) {
      await waitForCompletion(ms, undefined, observed);
      if (overran()) {
        throw new TimeLimit();
      }
      observed = st.completionToken;
      const completion = complete();
      if (completion) {
        return completion;
      }
      ms = pause();
    }
  };
  const block = (): number | Promise<number> => {
    for (;;) {
      const observed = st.completionToken;
      const syncObserved = st.completionSyncToken?.();
      const completion = complete();
      if (completion) {
        return completion;
      }
      const ms = pause();
      // Only a package Promise needs the JS event loop. Probe-backed I/O
      // and timers can complete while this thread waits synchronously.
      // The set tracks live unresolved Promises, so this check is O(1).
      if (st.promiseWaits.size) {
        if (!stack) {
          throw new HostContract("a pending package host Promise requires WebAssembly JSPI");
        }
        return resumed(ms, observed);
      }
      if (st.waitCompletionSync) {
        st.waitCompletionSync(ms, syncObserved);
      } else {
        sleep(ms);
      }
      if (overran()) {
        throw new TimeLimit();
      }
    }
  };
  return {
    stderr: (len: number) => {
      st.reported = true;
      flush();
      const text = decodeUtf8(view(len));
      sink.err(text);
      if (st.panic !== null) {
        st.panic += text;
      }
    },
    // A panic stub's start: the host writes `panic: `, and what the
    // instance writes to standard error until it traps is the report,
    // which a test runner reads instead of the standard error text.
    panic: () => {
      st.reported = true;
      flush();
      const head = factHead(st.facts.at(-1));
      sink.err(`panic: ${head}`);
      st.panic = head;
    },
    // A facts body starts, with its label in the buffer, or ends (-1). A
    // supervisor that reports a time limit for the instance hears of it
    // through `sink.fact`.
    fact: (len: number) => {
      if (len === -1) {
        st.facts.pop();
      } else {
        st.facts.push(decodeUtf8(view(len)));
      }
      sink.fact?.(st.facts.at(-1) ?? null);
    },
    block: stack ? new stack.Suspending(block) : block,
    stdout: (len: number) => {
      st.out.push(decodeUtf8(view(len)));
    },
    abort: (host: number) => abortOperation(st, host),
    // The run's map hash key: 64 random bits. The instance asks once and
    // keeps it in a runtime global; a session's journal records the call,
    // so a rebuild hashes with the same key.
    hash_seed: () => new DataView(st.random(8).buffer).getBigInt64(0, true),
    // Reuse the layer's immutable path separator; the platform-neutral web
    // host has the existing POSIX dialect. No environment or Sys provider.
    path_is_windows: () => Number(pathIsWindows()),
    // A step runs in place on this host (spec/std/remote.md#r-std-remote.steps.run.named),
    // so the program never starts one.
    step_mode: () => 0,
    "step.start": (): never => {
      throw new HostContract("a step's run on a host that runs it in place");
    },
    "step.finish": (): never => {
      throw new HostContract("a step's run on a host that runs it in place");
    },
  };
}

// The host primitives of std (spec/std/README.md#standard-library-
// primitives): the text arrives in the exchange buffer, and a text
// result goes back there. Case mapping is Unicode Default Case
// Conversion with full mappings (spec/std/text.md#r-std-text.string.lower):
// `toLowerCase` and `toUpperCase` with no locale, `ß` giving `SS`, and the
// final sigma by its context.
function primImports({ put, text, env }: DynamicRecord): Record<string, ProviderFunction> {
  return {
    string_lower: (len) => put(new Enc().str(text(len).toLowerCase())),
    string_upper: (len) => put(new Enc().str(text(len).toUpperCase())),
    // `std.testing.snapshot`'s hook (cli.test.snapshot.update): in an
    // update run of an `it` case (`env.updates` is a list) it records the
    // text, which holds the call's site, and answers 1, so the case goes
    // on; otherwise it answers 0 and the snapshot fails.
    snapshot_update: (len) => {
      const actual = text(len);
      if (!env.updates) {
        return 0;
      }
      env.updates.push(actual);
      return 1;
    },
  };
}

// A provider's answer to a method that may wait when the operation is
// pending: it completes at `at`, on `performance.now()`'s clock, and
// `done()`, when given, does it then and returns its result.
class Later {
  at: number;
  done: (() => Dynamic) | null;
  poll: (() => boolean) | null;
  abort: (() => void) | null;
  finish: (() => Dynamic) | null;
  subscribe: ReadinessSubscription | null;

  constructor(
    at: number,
    {
      done,
      poll = null,
      abort = null,
      finish = null,
      subscribe = null,
    }: {
      done: (() => Dynamic) | null;
      poll?: (() => boolean) | null;
      abort?: (() => void) | null;
      finish?: (() => Dynamic) | null;
      subscribe?: ReadinessSubscription | null;
    },
  ) {
    this.at = at;
    this.done = done;
    this.poll = poll;
    this.abort = abort;
    this.finish = finish;
    this.subscribe = subscribe;
  }
}
const later = (at: number, done: (() => Dynamic) | null = null): Later => new Later(at, { done });

// External I/O supplies a nonblocking readiness probe and a cancellation
// hook, including when complete() ran but the guest never took .finish.
// A subscription schedules only the notified operation. Legacy probe-only
// operations retain their short idle retry and readiness ordering.
// The optional delivery hook can replace the kept result, such as Closed
// after a resource closes between readiness and guest delivery.
// oxlint-disable-next-line max-params -- the approved pending API retains four positional hooks and adds subscription.
export const pendingOperation = <ResultValue>(
  poll: () => boolean,
  done: () => ResultValue,
  abort: (() => void) | null = null,
  finish: (() => ResultValue | undefined) | null = null,
  subscribe: ReadinessSubscription | null = null,
): Later => new Later(performance.now(), { done, poll, abort, finish, subscribe });

function abortOperation(st: DynamicRecord, handle: number): void {
  const operation = st.ops.get(handle);
  try {
    st.removeOperation(handle);
  } finally {
    try {
      operation?.abort?.();
    } finally {
      st.wakeCompletion?.();
    }
  }
}
export function clearOperations(st: DynamicRecord): void {
  let failure: { cause: unknown } | null = null;
  for (const handle of st.ops.keys()) {
    try {
      abortOperation(st, handle);
    } catch (cause) {
      failure ??= { cause };
    }
  }
  if (failure) {
    throw failure.cause;
  }
}

// A method's provider arguments from its import's (§17.4): its scalar
// arguments are the import's parameters, in order, and its structured ones
// are encoded in the exchange buffer, whose length is the last parameter;
// a lone `string` crosses as its bytes alone. They are decoded from a copy
// of the buffer, which the result may overwrite.
// A wasm32 `usize` (an address, a length or a count) crosses as an `i32`,
// which JavaScript reads signed, negative past 2 GiB: its unsigned value.
// Every `i32` a std host method or the exchange buffer takes is one (a
// handle number, a count, a port, an address). `argsDecoder` and `view`
// read each through this; a provider bound with no adapter (all scalars,
// `traitImports`) reads its own.
export const usize = (raw: number): number => raw >>> 0;

// Whether `module` is a Wasm64 program that imports its shared heap: its
// `hd.memory64` section says so, as the JS API shows no import's type.
export const memory64 = (module: WebAssembly.Module | undefined): boolean =>
  module !== undefined && WebAssembly.Module.customSections(module, "hd.memory64").length > 0;

// A `usize` that a thread import takes or a checked build's report answers:
// an `i32` on Wasm32, a BigInt `i64` on Wasm64, whose heap is at most
// 16 GiB, so a Number holds it exactly.
export const address = (raw: number | bigint): number =>
  typeof raw === "bigint" ? Number(raw) : usize(raw);

function argsDecoder(
  message: Dynamic,
  view: (length: number) => Uint8Array,
  text: (length: number) => string,
  scalars: number,
): (raw: Dynamic[]) => Dynamic[] {
  // The unsigned scalar: every `i32` parameter ([`usize`]).
  const scalar = (item: string, raw: Dynamic): Dynamic => (item === "i32" ? usize(raw) : raw);
  if (scalars === message.params.length) {
    return (raw) => message.params.map((item: string, at: number) => scalar(item, raw[at]));
  }
  if (message.params.length === 1 && message.params[0] === str) {
    return (raw) => [text(raw[0])];
  }
  return (raw) => {
    const data = new Dec(Uint8Array.from(view(raw[scalars])));
    let at = 0;
    return message.params.map((item: Dynamic) =>
      typeof item === "string" ? scalar(item, raw[at++]) : item.dec(data),
    );
  };
}

// A synchronous provider retains a newly created resource until its encoded
// reply reaches the guest. Failed encoding/delivery still owns cleanup.
export class OwnedReply<ResultValue> {
  readonly value: ResultValue;
  readonly abort: () => void;
  constructor(value: ResultValue, abort: () => void) {
    this.value = value;
    this.abort = abort;
  }
}

// The imports of the host trait module `module` (§17.2) around `provider`,
// its methods' JS functions by name, as its generated descriptors
// (gen/abi.ts `METHODS`) shape them. `io` reads and writes the exchange
// buffer and keeps the pending operations.
function traitImports(
  module: string,
  provider: Record<string, ProviderFunction>,
  { view, text, put, pending, finished }: DynamicRecord,
): DynamicRecord {
  const out: DynamicRecord = {};
  const methods: DynamicRecord = METHODS;
  for (const [name, providerFunction] of Object.entries(provider)) {
    const message = methods[module]?.[name];
    if (!message) {
      throw new Error(`the host ABI has no \`${module}\` \`${name}\``);
    }
    const scalars = message.params.filter((item: Dynamic) => typeof item === "string").length;
    // Classify once at binding. Wasm already supplies these arguments
    // and accepts the scalar result (or ignores it for void). With no
    // adapter, a provider here reads an unsigned `i32` with [`usize`].
    if (
      message.wait === "never" &&
      scalars === message.params.length &&
      typeof message.result === "string"
    ) {
      out[name] = providerFunction;
      continue;
    }
    const decode = argsDecoder(message, view, text, scalars);
    const key = `${module} ${name}`;
    // The import's result: a scalar as itself; a structured value written
    // at offset 0 and its length; `void` nothing, or 0 from a `.finish`.
    const written = (reply: Dynamic): Dynamic => {
      const owned = reply instanceof OwnedReply ? reply : undefined;
      const value = owned ? owned.value : reply;
      try {
        if (typeof message.result !== "string") {
          const encoder = new Enc();
          message.result.enc(encoder, value);
          return put(encoder);
        }
        if (message.result !== "void") {
          return value;
        }
        return message.wait === "may" ? 0 : undefined;
      } catch (error) {
        owned?.abort();
        throw error;
      }
    };
    if (message.wait === "never") {
      out[name] = (...raw: Dynamic[]) => written(providerFunction(...decode(raw)));
      continue;
    }
    out[`${name}.start`] = (...raw: Dynamic[]) => {
      const value = providerFunction(...decode(raw));
      return value instanceof Later
        ? pending({
            at: value.at,
            done: value.done,
            method: key,
            poll: value.poll,
            abort: value.abort,
            finish: value.finish,
            subscribe: value.subscribe,
          })
        : [0, written(value)];
    };
    out[`${name}.finish`] = (value: number) => written(finished(value, key));
  }
  return out;
}

// `hd:Console`: one text chunk per `write_sync`; `write_error_sync` writes
// its text to standard error, after the held output
// (module.console.write-error-sync.raw). Each write returns once its text
// is written (module.console.write-sync.never-suspends): a captured sink
// takes it at once, and a direct sink (output.ts) blocks until the
// stream has taken every byte.
export function consoleProvider({
  st,
  sink,
  flush,
  grant,
}: DynamicRecord): Record<string, ProviderFunction> {
  const denied = (stream: string): Dynamic => Err({ tag: "NotGranted", stream: { tag: stream } });
  const raw = (number: number, bytes: Uint8Array): Dynamic => {
    if (number !== 1 && number !== 2) {
      throw new Error("invalid console writer handle");
    }
    const subject = number === 1 ? "stdout" : "stderr";
    if (!grant.allows("Console")) {
      return Err({ tag: "NotGranted", subject });
    }
    flush();
    if (sink.write_bytes) {
      return sink.write_bytes(number, bytes);
    }
    // A text-only embedding chooses a rendered text boundary, like a browser
    // console. Default Node/native streams use their byte callback instead.
    const text = new TextDecoder().decode(bytes);
    if (sink.write) {
      const result = sink.write(number, text);
      if (result.ok) {
        return result;
      }
      const error = result.error;
      if (error.tag === "Closed") {
        return Err({ tag: "Closed" });
      }
      if (error.tag === "NotGranted") {
        return Err({ tag: "NotGranted", subject });
      }
      return Err({ tag: "Other", message: `console error ${error.code ?? 0}` });
    }
    if (bytes.length) {
      (number === 1 ? sink.out : sink.err)(text);
    }
    return Ok(undefined);
  };
  return {
    stdout: () => 1,
    stderr: () => 2,
    "Write.write": raw,
    "Write.flush": (number: number) => raw(number, new Uint8Array(0)),
    is_terminal: () => false,
    terminal_size: (stream: { tag: string }) =>
      grant.allows("Console") ? Ok(null) : denied(stream.tag),
    write_sync: (text: string) => {
      if (!grant.allows("Console")) {
        return denied("Stdout");
      }
      if (sink.write) {
        flush();
        return sink.write(1, text);
      }
      st.out.push(text);
      return Ok(undefined);
    },
    write_error_sync: (text: string) => {
      if (!grant.allows("Console")) {
        return denied("Stderr");
      }
      flush();
      if (sink.write) {
        return sink.write(2, text);
      }
      sink.err(text);
      return Ok(undefined);
    },
  };
}

// `hd:Clock`: the time, and sleeps that complete when due.
export function clockProvider(): Record<string, ProviderFunction> {
  return {
    now: () => timePoint(BigInt(Date.now()) * 1_000_000n),
    monotonic: () => timePoint(millisecondsNanos(performance.now())),
    sleep: (nanos: Dynamic) => later(performance.now() + timerMilliseconds(nanos)),
  };
}

// `count` random bytes (`getRandomValues` takes at most 65536 at a time).
// A platform layer may supply its own (`layer.randomBytes`): on Node the
// first use of `crypto` loads its module, about 3 ms of a run.
function randomBytes(count: number): Uint8Array {
  const out = new Uint8Array(count);
  for (let at = 0; at < count; at += 65536) {
    crypto.getRandomValues(out.subarray(at, at + 65536));
  }
  return out;
}

// The operating system's random source (cli.host.default-profile).
// `Random` has no scope entries: a grant of `false` refuses the whole
// program at startup (cli.cap.total.refuse).
function randomProvider(random: (count: number) => Uint8Array): Record<string, ProviderFunction> {
  return {
    next_u64: () => new DataView(random(8).buffer).getBigInt64(0, true),
    fill: (count: number) => random(count),
  };
}

// `hd:Args`: the program's path and arguments.
function argsProvider({
  program,
  args,
}: {
  program: string;
  args: string[];
}): Record<string, ProviderFunction> {
  return { program: () => program, list: () => args };
}

// The guest heap's bytes, or null when the module exports no heap.
export const heapBuffer = (st: Dynamic): ArrayBufferLike | null => st.heap?.buffer ?? null;

// `hd:TestExecution`: a property test's execution instance asks the test
// runner which case to run.
function testExecutionProvider({
  env,
  st,
}: {
  env: CoreEnv;
  st: Dynamic;
}): Record<string, ProviderFunction> {
  return {
    // The execution side of a property case
    // (std-testing.runner.start-case, .buffer, .show): the runner answers
    // the case the property engine chose and reads its draw buffer and its
    // input's text.
    request: (cases: Dynamic, shrink: Dynamic, examples: Dynamic) => {
      if (!env.runner) {
        throw new HostContract("no property runner binds this run");
      }
      return env.runner.start(cases, shrink, examples);
    },
    buffer: (address: Dynamic) => env.runner?.buffer(usize(Number(address))),
    show: (text: string) => env.runner?.show(text, heapBuffer(st)),
  };
}

// `hd:TestRunner`: the hooks every host has (a platform layer adds
// `temp_dir`). Snapshot files are read and written through `files`
// (cases.ts describes it): the disk on Node, memory in the playground.
function testRunnerProvider({ env, st, files }: DynamicRecord): Record<string, ProviderFunction> {
  // Snapshot files of the case (std-testing.snapshot-file.*).
  const snapshotCheck = (actual: string): string => {
    const snapshot = env.snapshot;
    st.snapshots += 1;
    if (!snapshot || !files) {
      return "no snapshot file: this run names no snapshot directory";
    }
    // An `it_each` row's slug adds the row's index
    // (std-testing.snapshot-file.row).
    const slug = snapshot.slug + (env.runner?.slugSuffix() ?? "");
    const file = files.join(snapshot.dir, `${slug}-${st.snapshots}.snap`);
    const shown = snapshot.shown ? `${snapshot.shown}/${slug}-${st.snapshots}.snap` : file;
    const expected = files.read(file);
    if (expected !== null) {
      if (expected === actual) {
        return "";
      }
      if (!snapshot.update) {
        return `the text differs from the snapshot file ${shown}: expected ${JSON.stringify(expected)}, actual ${JSON.stringify(actual)}; run \`hd test --update\` to record it`;
      }
    } else if (!snapshot.update) {
      return `the snapshot file ${shown} is missing; run \`hd test --update\` to record it`;
    }
    files.write(file, actual);
    return "";
  };
  return {
    // The test runner (`env.runner`, cases.ts) picks the row an `it_each`
    // case runs; without one, row 0. Timeouts run under no limit here.
    row: (count: Dynamic) => (env.runner ? env.runner.row(usize(count)) : 0),
    // The runner fails a body that runs longer than its timeout: here at
    // the end of the run or of a wait, and in test.ts by stopping an
    // instance that never returns. A program deadline that ends first
    // stays (cli.limit.time).
    report_timeout: (millis: Dynamic) => {
      const ms = Number(millis);
      const at = performance.now() + ms;
      const base = st.baseDeadline !== null && st.baseDeadline < at;
      st.timeoutMs = base ? null : ms;
      st.deadline = base ? st.baseDeadline : at;
      env.runner?.timeout?.(ms);
    },
    snapshot_check: snapshotCheck,
    skip: (reason: string): never => {
      if (!env.runner?.skip) {
        throw new HostContract("no test runner binds this run");
      }
      env.runner.skip(reason);
      throw new EndCase();
    },
  };
}

// A wire request's transport settings (std-http.settings.*): `dnsServers`
// is `null` or the literal addresses, `tlsRoots` the extra PEM roots,
// `tlsIdentity` `null` or `{ certificateChain, privateKey }`, and each
// timeout `null` or whole milliseconds.
export const httpSettings = (result: Dynamic): DynamicRecord => {
  const ms = (duration: Dynamic): number | null =>
    duration == null ? null : timerMilliseconds(duration.nanos);
  return {
    dnsServers: result.dns_servers ?? null,
    tlsRoots: result.tls_roots ?? [],
    tlsIdentity:
      result.tls_identity == null
        ? null
        : {
            certificateChain: result.tls_identity.certificate_chain,
            privateKey: result.tls_identity.private_key,
          },
    connectTimeout: ms(result.connect_timeout),
    tlsHandshakeTimeout: ms(result.tls_handshake_timeout),
    responseHeaderTimeout: ms(result.response_header_timeout),
    bodyReadTimeout: ms(result.body_read_timeout),
  };
};

// The stable name of each setting a request changes from the host default,
// in a fixed order (std-http.settings.unsupported-name).
const changedSettings = (settings: Dynamic): string[] =>
  (
    [
      ["resolver", settings?.dnsServers != null],
      ["tls.roots", (settings?.tlsRoots?.length ?? 0) > 0],
      ["tls.identity", settings?.tlsIdentity != null],
      ["connect_timeout", settings?.connectTimeout != null],
      ["tls_handshake_timeout", settings?.tlsHandshakeTimeout != null],
      ["response_header_timeout", settings?.responseHeaderTimeout != null],
      ["body_read_timeout", settings?.bodyReadTimeout != null],
    ] satisfies [string, boolean][]
  )
    .filter(([, changed]) => changed)
    .map(([name]) => name);

// The preflight refusal of a host that honours only the settings named in
// `supported`: `{ error: "UnsupportedSetting", text }` for the first other
// changed setting, or `null` (std-http.settings.preflight).
export const unsupportedSetting = (
  settings: Dynamic,
  supported: string[] = [],
): { error: string; text: string } | null => {
  const name = changedSettings(settings).find((each) => !supported.includes(each));
  return name === undefined ? null : { error: "UnsupportedSetting", text: name };
};

// `hd:Http` over `send`, a client that takes `{ method, url, headers,
// body, redirects, settings }` and answers
// `{ status, headers, body, url }`, or `{ error, text }` with an `HttpError`
// variant's name and text: http.ts's thread on Node, `browserSend` in the
// browser (std-http.send.*).
export function httpProvider(
  send: (request: Dynamic) => Dynamic,
): Record<string, ProviderFunction> {
  return {
    send: (request: Dynamic) => {
      const method =
        request.method.tag === "Other" ? request.method.name : request.method.tag.toUpperCase();
      const sent = send({
        method,
        url: request.url,
        headers: request.headers,
        body: request.body,
        redirects: request.redirects,
        settings: httpSettings(request),
      });
      const result = (answer: Dynamic): Dynamic =>
        answer.error ? Err(variant(HttpError, answer.error, answer.text)) : Ok(answer);
      // Node's worker can keep the request pending; browsers still answer
      // synchronously here. Encode the result only after readiness wins.
      return sent instanceof Later
        ? new Later(sent.at, {
            done: () => result(sent.done!()),
            poll: sent.poll,
            abort: sent.abort,
            subscribe: sent.subscribe,
          })
        : result(sent);
    },
  };
}

function initialState(env: CoreEnv, layer: Dynamic): DynamicRecord {
  return {
    memory: null,
    heap: null,
    // The operating system's random bytes: the platform's, or webcrypto.
    random: layer?.randomBytes ?? randomBytes,
    // The labels of the facts bodies running, innermost last (`hd:rt`
    // `fact`): a panic report names the innermost.
    facts: [],
    reported: false,
    // The panic report being written or written, after its `panic: `.
    panic: null,
    timeoutMs: null,
    baseDeadline: env.deadline == null ? null : env.deadline - performance.timeOrigin,
    deadline: env.deadline == null ? null : env.deadline - performance.timeOrigin,
    snapshots: 0,
    tempMade: false,
    nextHandle: 1,
    out: [],
    ops: new Map(),
    promiseWaits: new Set<number>(),
    externalWaits: new Set<number>(),
    noticed: new Set(),
    payload: null,
    readyOnly: false,
    drivingMode: null,
    closed: false,
  };
}

// Request-scoped callers own their event loop. A turn polls once and
// publishes ready host completions without retaining a Promise or timer.
function createStepDriver(
  instance: WebAssembly.Instance,
  init: string,
  poll: string,
  { st, prime, complete, flush }: DynamicRecord,
): StepDriver {
  if (st.closed) {
    throw new HostContract("instance is closed");
  }
  if (st.drivingMode !== null) {
    throw new HostContract("the host already has a driver");
  }
  const ex: DynamicRecord = instance.exports;
  if (![init, poll, "hd.wake"].every((name) => typeof ex[name] === "function")) {
    throw new HostContract("the instance is missing root driver exports");
  }
  st.drivingMode = "sync";
  st.readyOnly = true;
  prime(instance);
  let started = false,
    busy = false,
    failed = false,
    status = -1;
  return {
    step() {
      if (st.closed) {
        throw new HostContract("instance is closed");
      }
      if (busy) {
        throw new HostContract("reentrant instance poll");
      }
      if (failed) {
        throw new HostContract("the driver has failed");
      }
      if (started && status !== -1) {
        return { status, wakes: 0 };
      }
      busy = true;
      try {
        try {
          if (!started) {
            started = true;
            ex[init]();
          }
          status = ex[poll](0);
          if (typeof status !== "number" || (status | 0) !== status) {
            throw new HostContract("root poll returned an invalid status");
          }
          const wakes = status === -1 ? complete() : 0;
          if (wakes) {
            ex["hd.wake"](wakes);
          }
          return { status, wakes };
        } finally {
          flush();
        }
      } catch (error) {
        failed = true;
        throw error;
      } finally {
        busy = false;
      }
    },
  };
}

function coreState(env: CoreEnv, layer: Dynamic): Dynamic {
  const module = env.module;
  return {
    args: env.args ?? [],
    program: env.program ?? "",
    grant: createGrant(env.grants ?? {}, layer?.resolveTarget, layer?.sep, layer?.temporaryRoot),
    seed: env.seed ?? null,
    st: initialState(env, layer),
    module,
    reportsCycles:
      module instanceof WebAssembly.Module &&
      WebAssembly.Module.customSections(module, "hd.cycles").length === 1,
  };
}

function buildCoreImports(options: Dynamic): Dynamic {
  const {
    env,
    layer,
    sink,
    st,
    grant,
    flush,
    left,
    program,
    args,
    view,
    text,
    put,
    pending,
    finished,
    complete,
    nextDeadline,
    wakeCompletion,
    waitForCompletion,
    deadlock,
    until,
    overran,
    stack,
  } = options;
  const providers: Record<string, Record<string, ProviderFunction>> = {
    "hd:Console": consoleProvider({ st, sink, flush, grant }),
    "hd:Clock": clockProvider(),
    "hd:Random": randomProvider(st.random),
    "hd:Signals": {
      wait: () => {
        throw new HostContract("capability not granted: Signals");
      },
    },
    "hd:Args": argsProvider({ program, args }),
    "hd:TestRunner": testRunnerProvider({ env, st, files: env.files ?? layer?.files }),
    "hd:TestExecution": testExecutionProvider({ env, st }),
    // The property engine's own instance (std.testing.engine).
    "hd:TestEngine": {
      input: () => env.engine.input(),
      answer: (step: Dynamic) => env.engine.answer(step),
    },
    // A host without workers refuses each crossing; an instance that is
    // no worker has no frame (std-remote.workers.host).
    "hd:Workers": { send: () => Err(variant(CrossError, "Unreachable")) },
    "hd:WorkerPort": env.workerPort ?? { next: () => null, reply: () => undefined },
  };
  // The platform layer's providers; a module it names extends the core's
  // provider for that module rather than replacing it.
  const platform: Dynamic = layer?.providers({ env, sink, st, grant, flush, left }) ?? null;
  for (const module of Object.keys(platform?.traits ?? {})) {
    const base = providers[module];
    Object.defineProperty(providers, module, {
      enumerable: true,
      get: () => ({ ...base, ...platform.traits[module] }),
    });
  }
  const imports: DynamicRecord = {
    "hd:rt": rtImports({
      sink,
      flush,
      view,
      st,
      complete,
      nextDeadline,
      waitForCompletion,
      deadlock,
      until,
      overran,
      stack,
      pathIsWindows: () => layer?.sep === "\\",
    }),
    "hd:prim": primImports({ put, text, env }),
  };
  // A program that starts threads imports its heap, shared with each
  // thread's instance (module.rt.thread.heap), and asks the platform for
  // threads; a platform without them refuses each (module.rt.thread.spawn).
  let heap: WebAssembly.Memory | null = env.heap ?? null;
  Object.defineProperty(imports["hd:rt"], "heap", {
    // The module's own import type (`shared_heap` in hd_driver::wasm's module.rs).
    get: () =>
      (heap ??= memory64(env.module)
        ? new WebAssembly.Memory({
            initial: 1n,
            maximum: 262144n,
            shared: true,
            address: "i64",
          } as Dynamic)
        : new WebAssembly.Memory({ initial: 1, maximum: 65536, shared: true })),
  });
  imports["hd:rt"].thread_spawn = (block: number | bigint): number =>
    Number(layer?.startThread?.(env.module, heap, address(block)) === true);
  // A task's wait for a thread to end (module.rt.thread.running): done at
  // once when the word at `address` no longer holds `seen`, else pending
  // until a notify there. `Atomics.waitAsync` registers the wait now, so
  // it hears the notify whenever it comes, and a cancel only drops it.
  // A Promise, so a synchronous `block` resumes the event loop for it.
  const watch = "hd:rt thread_watch";
  imports["hd:rt"]["thread_watch.start"] = (at: number | bigint, seen: number): number[] => {
    const wait = Atomics.waitAsync(new Int32Array(heap!.buffer), address(at) / 4, seen);
    if (!wait.async) {
      return [0, 0];
    }
    const subscribe = (ready: () => void): void => void wait.value.then(ready);
    return pending({ at: performance.now(), done: null, method: watch, promise: true, subscribe });
  };
  imports["hd:rt"]["thread_watch.finish"] = (handle: number): number => {
    finished(handle, watch);
    return 0;
  };
  const io: DynamicRecord = {
    view,
    text,
    // The guest heap, which a C-bound method's pointer arguments address
    // (module.host.package.c-references): exported only by a module with
    // a C table.
    heap: (): ArrayBuffer => {
      if (!st.heap) {
        throw new HostContract("the guest exports no heap for C pointer arguments");
      }
      return st.heap.buffer;
    },
    put,
    pending,
    finished,
    wake: wakeCompletion,
    prepare: pendingOperation,
    prepared: (value: Dynamic) => (value instanceof Later ? value : null),
  };
  for (const module of Object.keys(providers)) {
    // Keep provider state per host; build codecs only for namespaces a
    // module actually imports. Replacement must not materialize defaults.
    Object.defineProperty(imports, module, {
      enumerable: true,
      configurable: true,
      get() {
        const value = traitImports(module, providers[module], io);
        Object.defineProperty(imports, module, { value, writable: true });
        return value;
      },
      set(value: Dynamic) {
        Object.defineProperty(imports, module, { value, writable: true });
      },
    });
  }
  if (env.providers) {
    Object.assign(imports, env.providers({ put, Enc, pending, finish: options.finish }));
  }
  return { imports, io, platform };
}

// One host per instance: `sink.out(text)` and `sink.err(text)` receive the
// program's standard output and standard error. `env` holds what the
// providers hand out: `args` and `program` for `Args`, `grants` for the
// scope checks, `stdin` (a file descriptor, or `null` for a closed
// standard input), and in a test case its `tempDir` (made on the first
// `tempDir()` call, which `TestRunner.temp_dir` makes), the base `seed`
// of a property test (Test Environments, cli.test.seed), its `snapshot`
// files (`dir`, `shown`, `slug`, `update`), the test runner's
// `programs`, the package's executables and tasks by name
// (cli.test.process), its `runner`, the hooks through which
// `TestRunner.row` and `TestExecution` reach it (`row`, `slugSuffix`,
// `start`, `record`, `show`; cases.ts), and `files`, where its snapshot
// files are when the platform layer's `files` is not where they are.
// `env.deadline` is when a `--time-limit` ends (cli.limit.time), in
// milliseconds on `performance.timeOrigin + performance.now()`, a clock
// that threads share.
/* oxlint-disable max-lines-per-function -- one host lifetime owns these closures. */
export function createCoreHost(sink: Sink, env: CoreEnv = {}, layer: Dynamic = null): Host {
  const { args, program, grant, seed, st, module, reportsCycles } = coreState(env, layer);
  const stack = env.synchronous ? null : blockingStack(module);
  const completionWaiters = new Set<() => void>();
  st.completionToken = {};
  const wakeCompletion = (): void => {
    st.completionToken = {};
    for (const wake of completionWaiters) {
      wake();
    }
  };
  st.wakeCompletion = wakeCompletion;
  // Install the notification before yielding to Promise handlers. Each
  // live idle wait owns one subscription and cancels its losing timer.
  const waitForCompletion = async (
    ms: number,
    interrupted?: (ms: number, signal: AbortSignal) => Promise<unknown>,
    observed = st.completionToken,
  ): Promise<void> => {
    const abort = new AbortController();
    let wake!: () => void;
    const settled = new Promise<void>((resolve) => {
      wake = resolve;
    });
    completionWaiters.add(wake);
    let release: (() => void) | undefined;
    try {
      // Cancellation/replay hooks may yield after the readiness check.
      // Recheck the generation after registering so that wake is not lost.
      if (observed !== st.completionToken) {
        return;
      }
      release = platform?.keepAlive?.();
      await Promise.race([settled, (interrupted ?? completionDelay)(ms, abort.signal)]);
    } finally {
      completionWaiters.delete(wake);
      abort.abort();
      release?.();
    }
  };
  const previousCountPairs = new WeakMap<WebAssembly.Instance, Map<string, bigint>>();
  // The instance's mutable state, shared with the provider functions
  // below: the exchange memory, trap reporting, the test timeout, case
  // files, pending operations, output, and noticed names.
  const writeCycleReport = async (instance: WebAssembly.Instance): Promise<void> => {
    if (!reportsCycles) {
      return;
    }
    const { cycleReport, countPairRows } = await import("./checked-report.ts");
    const report = cycleReport(module!, instance);
    if (report !== null) {
      sink.err(report);
    }
    if (env.countAudit) {
      const rows = countPairRows(module, instance);
      if (rows !== null) {
        const previous = previousCountPairs.get(instance) ?? new Map<string, bigint>();
        const current = new Map<string, bigint>();
        const delta = rows.flatMap((row) => {
          const key = JSON.stringify([row.function, row.file, row.line, row.reason]);
          const count = BigInt(row.count);
          current.set(key, count);
          const before = previous.get(key) ?? 0n;
          const difference = count >= before ? count - before : count;
          return difference === 0n ? [] : [{ ...row, count: String(difference) }];
        });
        previousCountPairs.set(instance, current);
        env.countAudit(delta);
      }
    }
  };
  const view = (len: number): Uint8Array => new Uint8Array(st.memory.buffer, 0, usize(len));
  const text = (len: number): string => decodeUtf8(view(len));
  // Writes an encoded result (or its bytes) at offset 0, growing the
  // buffer to fit, and returns its length (§17.3). A session's recorder
  // reads the bytes back as the call's result (`st.payload`).
  const put = (encoder: Dynamic): number => {
    const bytes = encoder instanceof Uint8Array ? encoder : encoder.done();
    if (bytes.length > st.memory.buffer.byteLength) {
      st.memory.grow(Math.ceil((bytes.length - st.memory.buffer.byteLength) / 65536));
    }
    new Uint8Array(st.memory.buffer, 0, bytes.length).set(bytes);
    st.payload = bytes;
    return bytes.length;
  };
  const flush = (): void => {
    if (st.out.length) {
      sink.out(st.out.join(""));
      st.out.length = 0;
    }
  };
  // Pending operations by handle: `at` is when it completes, `done()` what
  // it does then, its result kept as `value`, and `method` the import
  // module and method that started it, whose `.finish` alone takes it.
  // `since` orders delivery: the earliest time its result can be ready.
  // A timer's is `at`. A probed operation's is its start, then its last
  // failed probe, while `at` becomes the next idle retry.
  const queue = new OperationQueue<Dynamic>();
  const releaseSubscription = (operation: Dynamic): void => {
    const unsubscribe = operation.unsubscribe;
    operation.unsubscribe = null;
    unsubscribe?.();
  };
  const removeOperation = (handle: number): void => {
    const operation = st.ops.get(handle);
    if (!operation) {
      return;
    }
    st.ops.delete(handle);
    st.promiseWaits.delete(handle);
    st.externalWaits.delete(handle);
    queue.remove(operation);
    releaseSubscription(operation);
  };
  st.removeOperation = removeOperation;
  const pending = ({
    at,
    done,
    method = null,
    poll = null,
    abort = null,
    finish = null,
    promise = false,
    subscribe = null,
  }: {
    at: number;
    done: (() => Dynamic) | null;
    method?: string | null;
    poll?: (() => boolean) | null;
    abort?: (() => void) | null;
    finish?: (() => Dynamic) | null;
    promise?: boolean;
    subscribe?: ReadinessSubscription | null;
  }): [number, number] => {
    const handle = st.nextHandle++;
    const operation = {
      handle,
      at,
      since: at,
      done,
      method,
      poll,
      abort,
      finish,
      completed: false,
      promise,
      value: undefined,
      unsubscribe: null as (() => void) | null,
    };
    st.ops.set(handle, operation);
    queue.add(operation, subscribe !== null);
    if (subscribe || promise) {
      st.externalWaits.add(handle);
    }
    if (subscribe) {
      try {
        operation.unsubscribe =
          subscribe(() => {
            if (!st.closed && st.ops.get(handle) === operation && !operation.completed) {
              queue.notify(operation);
              wakeCompletion();
            }
          }) ?? null;
      } catch (error) {
        removeOperation(handle);
        operation.abort?.();
        throw error;
      }
    }
    if (promise) {
      st.promiseWaits.add(handle);
    }
    return [1, handle];
  };
  const nextDeadline = (): number | null => queue.nextDeadline();
  // Publish one completion turn: the earliest group of operations that can
  // be ready, by `since`, coalescing equal times. A delayed host turn must
  // not wake later work alongside an earlier timeout: race polls its work
  // child first when both become ready in one batch. A probe's retry delay
  // only bounds idle waiting; it never orders a ready probe after a timer
  // started later, so readiness is not hidden while other work wakes.
  const complete = (): number => {
    platform?.drainReady?.();
    const due = queue.take(performance.now());
    if (due.length * 4 > st.memory.buffer.byteLength) {
      st.memory.grow(Math.ceil((due.length * 4) / 65536));
    }
    const words = new DataView(st.memory.buffer);
    due.forEach((options, i) => {
      const handle = options.handle;
      // An earlier result callback may notify another member of this batch.
      // Its delivery already owns that readiness; remove the duplicate.
      queue.remove(options);
      options.completed = true;
      st.promiseWaits.delete(handle);
      st.externalWaits.delete(handle);
      releaseSubscription(options);
      if (options.done) {
        options.value = options.done();
      }
      words.setInt32(4 * i, handle, true);
    });
    return due.length;
  };
  // Writes the host's own panic report `report`, `panic: CATEGORY:
  // MESSAGE` and a newline, and records it.
  const hostPanic = (report: string, programLimit = false): void => {
    const text = reportIn(st.facts.at(-1), report);
    flush();
    if (programLimit && sink.programTimeLimit) {
      sink.programTimeLimit(text);
    } else {
      sink.err(text);
    }
    st.reported = true;
    st.panic = text.slice("panic: ".length);
  };
  const deadlock = (): never => {
    hostPanic(`panic: ${messages.DEADLOCK_CATEGORY}: ${messages.DEADLOCK}\n`);
    throw new Deadlock();
  };
  const finish = removeOperation;
  // The result of the completed operation `h` that `method` started, which
  // its `.finish` takes; any other handle is a broken contract (§17.2).
  const finished = (handle: number, method: string): Dynamic => {
    const options = st.ops.get(handle);
    if (options?.method !== method || !options.completed) {
      throw new HostContract("a finish of an operation that is not pending");
    }
    // Ownership transfers only at the validated guest .finish, not when
    // complete() computes the value. Abort still owns an undelivered result.
    const delivered = options.finish?.();
    removeOperation(handle);
    return delivered === undefined ? options.value : delivered;
  };
  // Waits at most until `d`, and never past the timeout: a pending host
  // wait is cut at the deadline (crates/hd_run_wasmtime/DESIGN.md §17.8).
  const until = (ms: number): number => (st.deadline === null ? ms : Math.min(ms, st.deadline));
  const overran = (): boolean => st.deadline !== null && performance.now() > st.deadline;
  // The milliseconds left before the deadline. A provider that waits
  // inside its `.start` throws `TimeLimit` when none are left.
  const left = (): number => (st.deadline === null ? Infinity : st.deadline - performance.now());
  const { imports, io, platform } = buildCoreImports({
    env,
    layer,
    sink,
    st,
    grant,
    flush,
    left,
    program,
    args,
    view,
    text,
    put,
    pending,
    finished,
    finish,
    complete,
    nextDeadline,
    wakeCompletion,
    waitForCompletion,
    deadlock,
    until,
    overran,
    stack,
  });
  // Invoker-selected package providers use signature-generated glue. A guest
  // descriptor is data only: it never selects or loads a JavaScript module.
  const packageRuntime = bindPackageRuntime({
    env,
    module,
    io,
    imports,
    grant,
    platform,
    isAsciiUrl,
    writtenHost,
  });

  // Points the host at `instance`'s memory, for a driver that calls the
  // exports itself instead of `run` (a scenario's drivers): reports and
  // codecs read the exchange buffer through it.
  const prime = (instance: WebAssembly.Instance): void => {
    st.memory = instance.exports["hd.x"] ?? null;
    st.heap = instance.exports["hd.heap"] ?? null;
    // No facts body runs yet, whatever an earlier input left.
    st.facts = [];
  };

  const createDriver = (
    instance: WebAssembly.Instance,
    init = "hd.init",
    poll = "hd.poll",
  ): StepDriver => createStepDriver(instance, init, poll, { st, prime, complete, flush });

  // Runs `init`, then polls `poll` to completion. Returns the status (3
  // for a trap), whether the instance trapped, and a Wasm trap's frames.
  // The run is one driver, context 0: a scenario's further drivers poll
  // the exports with their own contexts instead of this loop.
  //
  // A REPL session passes `driver`, its hooks: `poll()` before each poll;
  // `replaying()`, true while wakes come from a record, and then
  // `served()`, which writes the recorded wake's handles and returns their
  // count; `woke(n)` before each wake; `wait(ms)`, a wait that a stop
  // request ends at once; and `stopping()`, which answers how a stop
  // request ends a waiting input: null for none, else `cancelled` (it calls
  // `hd.cancel`) or `stopped`.
  //
  // A run that an embedder may cancel passes `cancel`, an `entryCancel`
  // (the conformance scenarios'; `hd run` passes none): a request
  // found while the root waits calls `hd.cancel` and sets the cleanup
  // deadline, and the next request or that deadline calls `hd.abandon`.
  // The deadline is a timer of its own, so a cleanup that waits on nothing
  // else waits for it instead of deadlocking. A root that ends cancelled,
  // whoever cancelled it, ends the run with `cancelled` on standard error
  // and status 130 (cli.cancel.cancelled).
  const continueRun = async ({
    instance,
    ex,
    poll,
    status,
    driver,
    cancel,
    firstError = null,
  }: {
    instance: WebAssembly.Instance;
    ex: DynamicRecord;
    poll: string;
    status: number;
    driver: Dynamic;
    cancel: Dynamic;
    firstError?: unknown;
  }): Promise<RunResult> => {
    let trapped = false;
    const ended = false;
    let limited = false;
    let cancelled = false;
    let frames: [number, number][] = [];
    let interrupted: ((ms: number, signal: AbortSignal) => Promise<unknown>) | undefined;
    if (driver?.wait) {
      interrupted = (ms, signal) => driver.wait(ms, signal);
    } else if (cancel) {
      interrupted = (ms, signal) => cancel.wait(ms, signal);
    }
    const wait = (ms: number, observed: object): Promise<void> =>
      waitForCompletion(ms, interrupted, observed);
    // The requests acted on, the cleanup deadline once the entry is
    // cancelled, and whether it was abandoned.
    let handled = 0;
    let cleanupBy: number | null = null;
    let abandoned = false;
    const pollCancellation = async (): Promise<boolean> => {
      if (!cancel) {
        return false;
      }
      const asked = cancel.requests() > handled;
      if (asked) {
        handled += 1;
      }
      if (asked && cleanupBy === null) {
        cleanupBy = performance.now() + cancel.boundMs;
        ex["hd.cancel"]();
        const next = ex[poll](0);
        status = typeof next === "number" ? next : await next;
        return true;
      }
      if (cleanupBy !== null && !abandoned && (asked || performance.now() >= cleanupBy)) {
        abandoned = true;
        ex["hd.abandon"]();
        const next = ex[poll](0);
        status = typeof next === "number" ? next : await next;
        return true;
      }
      return false;
    };
    const waitForDeadline = async (observed: object): Promise<boolean> => {
      let deadline = nextDeadline();
      if (cleanupBy !== null && !abandoned && (deadline === null || cleanupBy < deadline)) {
        deadline = cleanupBy;
      }
      if (deadline === null && !st.externalWaits.size) {
        deadlock();
      }
      flush();
      await wait(Math.max(0, until(deadline ?? Infinity) - performance.now()), observed);
      if (overran()) {
        throw new TimeLimit();
      }
      const stop = driver?.stopping(Boolean(ex["hd.cancel"]));
      if (!stop) {
        return false;
      }
      if (stop === "cancelled") {
        ex["hd.cancel"]();
      }
      flush();
      sink.err(`${stop}\n`);
      st.reported = true;
      status = runStatus("Stopped");
      trapped = true;
      return true;
    };
    const resumeAfterIdle = async (observed: object): Promise<boolean> => {
      if (cancel && (await pollCancellation())) {
        return true;
      }
      return !(await waitForDeadline(observed));
    };
    const drive = async (): Promise<void> => {
      while (status === -1) {
        const observed = st.completionToken;
        let count;
        if (driver?.replaying()) {
          count = driver.served();
        } else {
          count = complete();
          const resume = count === 0 ? await resumeAfterIdle(observed) : null;
          if (resume === false) {
            break;
          }
          if (resume === true) {
            continue;
          }
        }
        driver?.woke(count);
        ex["hd.wake"](count);
        driver?.poll();
        const next = ex[poll](0);
        status = typeof next === "number" ? next : await next;
      }
    };
    const finishCancellation = (): void => {
      if (status !== CANCELLED_END && status !== CANCELLED_END - 1) {
        return;
      }
      if (cancel?.settle?.() === false) {
        return;
      }
      flush();
      sink.err(status === CANCELLED_END ? messages.CANCELLED : messages.ABANDONED);
      status = runStatus("Cancelled");
      cancelled = true;
    };
    const handleError = async (error: unknown): Promise<RunResult | null> => {
      flush();
      if (error instanceof EndCase) {
        await writeCycleReport(instance);
        return { status: 0, trapped: false, ended: true };
      }
      if (error instanceof HostContract) {
        hostPanic(`panic: ${messages.CONTRACT_CATEGORY}: ${error.message}\n`);
      } else if (error instanceof TimeLimit) {
        st.reported = true;
        limited = true;
      } else if (error instanceof RangeError && /call stack size/i.test(error.message)) {
        // V8 reports a guest stack overflow as a RangeError ("Maximum call
        // stack size exceeded"), not a WebAssembly.RuntimeError; it is the
        // stack-exhausted panic. Other RangeErrors are host bugs and rethrow.
        hostPanic(`panic: ${messages.STACK_CATEGORY}: ${messages.STACK}\n`);
        frames = wasmFrames(error);
      } else if (error instanceof WebAssembly.RuntimeError) {
        frames = wasmFrames(error);
      } else if (env.isReplayDivergence?.(error)) {
        st.reported = true;
      } else if (!(error instanceof Deadlock)) {
        throw error;
      }
      // A panic stub wrote its report; any other trap is an internal error.
      if (!st.reported) {
        sink.err(`internal error: ${(error as Dynamic).message}\n`);
      }
      status = runStatus("Panic");
      trapped = true;
      return null;
    };
    const enforceDeadline = (): void => {
      // A body that ended after its deadline ran longer than its timeout,
      // whatever it did after the deadline.
      if (!limited && !overran()) {
        return;
      }
      const programLimit = st.timeoutMs === null;
      hostPanic(programLimit ? PROGRAM_TIME_LIMIT : timeLimitReport(st.timeoutMs!), programLimit);
      status = runStatus("Panic");
      trapped = true;
      frames = [];
    };
    try {
      if (firstError !== null) {
        throw firstError;
      }
      await drive();
      finishCancellation();
    } catch (error) {
      const endedRun = await handleError(error);
      if (endedRun) {
        return endedRun;
      }
    }
    flush();
    enforceDeadline();
    // A trap's panic as the host recorded it, or null.
    const panic = trapped && st.panic !== null ? panicOfReport(st.panic) : null;
    await writeCycleReport(instance);
    return { status, trapped, ended, frames, panic, cancelled: cancelled && !trapped };
  };

  // The entries `run` calls: `start`, the init (nothing when `init` is
  // null: a retained test instance, whose modules have run), and a view of
  // the exports whose `poll` takes the context alone. A test program's
  // entries dispatch by number (#1902): `test` binds `init` to its module's
  // and `poll` to its case's, so an instance exports two functions however
  // many cases it has. JSPI wraps the Wasm export itself, then the number
  // is bound. A view inherits the other exports rather than copying them.
  const entries = (
    ex: DynamicRecord,
    init: string | null,
    poll: string,
    test: TestEntry | undefined,
  ): { start: ProviderFunction; view: DynamicRecord } => {
    const entry = (name: string, at: number | undefined): ProviderFunction => {
      const call: ProviderFunction = stack ? stack.promising(ex[name]) : ex[name];
      return at === undefined ? call : (...rest: Dynamic[]) => call(at, ...rest);
    };
    return {
      start: init === null ? () => undefined : entry(init, test?.module),
      view:
        stack || test !== undefined
          ? Object.create(ex, { [poll]: { value: entry(poll, test?.case) } })
          : ex,
    };
  };

  // Keep the common no-suspension path apart from the full async driver:
  // a fresh Node process can compile this small wrapper without compiling
  // cancellation, waits, traps and wake delivery that it never reaches.
  const run = (
    instance: WebAssembly.Instance,
    init: string | null,
    poll: string,
    {
      driver = null,
      cancel = null,
      test,
    }: { driver?: Dynamic; cancel?: Dynamic; test?: TestEntry } = {},
  ): Promise<RunResult> => {
    if (st.drivingMode === "sync") {
      return Promise.reject(new HostContract("the host already has a synchronous driver"));
    }
    st.drivingMode = "async";
    try {
      prime(instance);
    } catch (error) {
      return Promise.reject(error);
    }
    const { start, view } = entries(instance.exports, init, poll, test);
    if (stack) {
      return (async () => {
        let status = 0;
        let firstError: unknown = null;
        try {
          await start();
          driver?.poll();
          status = await view[poll](0);
        } catch (error) {
          firstError = error;
        }
        return continueRun({ instance, ex: view, poll, status, driver, cancel, firstError });
      })();
    }
    let status: number;
    try {
      start();
      driver?.poll();
      status = view[poll](0);
    } catch (error) {
      return continueRun({
        instance,
        ex: view,
        poll,
        status: 0,
        driver,
        cancel,
        firstError: error,
      });
    }
    if (status === -1 || status === CANCELLED_END || status === CANCELLED_END - 1) {
      return continueRun({ instance, ex: view, poll, status, driver, cancel });
    }
    try {
      flush();
      if (overran()) {
        return continueRun({ instance, ex: view, poll, status, driver, cancel });
      }
      const result = {
        status,
        trapped: false,
        ended: false,
        frames: [],
        panic: null,
        cancelled: false,
      };
      return reportsCycles
        ? writeCycleReport(instance).then(() => result)
        : Promise.resolve(result);
    } catch (error) {
      return Promise.reject(error);
    }
  };

  // Releases what the platform layer holds (its client threads, its
  // scratch directory).
  const close = (): void => {
    st.closed = true;
    try {
      clearOperations(st);
    } finally {
      try {
        packageRuntime?.close();
      } finally {
        platform?.close?.();
      }
    }
  };

  // The host handles the program left open, as `[kind, count]` pairs with
  // a nonzero count, for the leak report of `hd test` (cli.test.leak).
  const leaks = (): [string, number][] => platform?.leaks?.() ?? [];

  // What a REPL session reaches past the import object: the instance
  // state, the result writer, the deadlock report and the output.
  const core: DynamicRecord = { st, put, deadlock, flush };

  return {
    imports,
    run,
    createDriver,
    prime,
    close,
    leaks,
    args,
    program,
    grant,
    seed,
    tempDir: platform?.tempDir,
    core,
  };
}
/* oxlint-enable max-lines-per-function */
