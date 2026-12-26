// The runtime's tasks, wakes and boundary codecs (`src/emit/rt/`) in a real
// engine: trees of tasks run under random schedules of completions and
// cancels, and every codec round-trips, against a model that finds a leak, a
// double free, a lost wake and a host operation that never ends.
//
//     HD=PATH_TO_HD node --test tests/tasks.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { World as Model, encoder, load, moduleOf } from "./world.ts";
import type { Dynamic, Given, Pointer } from "./world.ts";

const modules = load("rt-tasks");
const ALL = ["wasm32", "wasm64", "plain", "threads", "checked"];
const WAKERS = ["wasm32", "wasm64", "threads", "checked"];

// A frame's prefix, and its flags.
const [F_POLL, F_CANCEL, F_FLAGS, F_CHILD, F_SAVED] = [0, 4, 12, 16, 24];
const [ACTIVE, DONE, CANCELLED, UNWINDING] = [1, 4, 8, 16];
const RUNNING = 128;

/** One test for each kind of program. */
function each(name: string, kinds: string[], run: (kind: string) => void): void {
  for (const kind of kinds) {
    test(`${name} (${kind})`, () => run(kind));
  }
}

/** What a task does; it answers a text. */
type Spec =
  | { op: "text"; text: string; count: number; given?: boolean }
  // An operation polled as it starts, in a slot of the caller's or not.
  | { op: "drive"; text: string; count: number; given?: boolean; slot?: boolean }
  | { op: "join" | "race"; parts: Spec[] }
  | { op: "seq"; steps: Spec[]; cleanup?: Spec }
  | { op: "share" | "cancel"; part: Spec }
  | { op: "cell" | "end" | "hold" | "never" | "shared" };

interface Held {
  at: number;
  kids: number[];
}
/** A body that runs: its spec, the step it is at and its answer so far. */
interface Task {
  spec: Spec;
  step: number;
  text: string;
  held?: Held;
  cleaning?: number;
  cleaned?: boolean;
}
interface Operation {
  answer: number[];
  state: "open" | "done";
}
/** A collection: its elements' run, or a map's entries. */
interface Store {
  base: number;
  count: number;
  entries: [number, number, number][];
}

type Next = (bound: number) => number;

/** A generator of numbers below a bound, the same every run. */
function random(seed: number): Next {
  let state = BigInt(seed) + 0x9e37_79b9n;
  return (bound) => {
    state = (state * 6364136223846793005n + 1442695040888963407n) & ((1n << 64n) - 1n);
    return Number((state >> 33n) % BigInt(bound));
  };
}

// The wire format, written from its description alone.
function uleb(value: number | bigint): number[] {
  const out: number[] = [];
  let rest = BigInt.asUintN(64, BigInt(value));
  for (; rest >= 128n; rest >>= 7n) {
    out.push(Number(rest & 127n) | 128);
  }
  return [...out, Number(rest)];
}

const sleb = (value: number | bigint): number[] =>
  uleb((BigInt(value) << 1n) ^ (BigInt(value) >> 63n));
const wire = (text: string): number[] => {
  const bytes = encoder.encode(text);
  return [...uleb(bytes.length), ...bytes];
};
const floats = (value: number, size: 4 | 8): number[] => {
  const view = new DataView(new ArrayBuffer(size));
  (size === 8 ? view.setFloat64 : view.setFloat32).call(view, 0, value, true);
  return [...new Uint8Array(view.buffer)];
};

/** Steps whose parts are held elsewhere: a race alone, and a join. */
const HOLD: Spec = { op: "race", parts: [] };
const JOIN: Spec = { op: "join", parts: [] };

/** A world whose host has slow operations and whose bodies are the test's. */
class World extends Model {
  // Host operations by handle: a slot in its low 20 bits, then the
  // generation that tells it from the last one there.
  ops = new Map<number, Operation>();
  slots: { generation: number; used: boolean }[] = [];
  /** The last handle that ended. */
  stale?: number;
  tasks = new Map<number, Task>();
  cells = new Map<number, Pointer>();
  stores = new Map<number, Store>();
  polls = new Map<number, number>();
  reports: string[] = [];
  /** The arguments of the last host call. */
  seen: Dynamic[] = [];
  /** The task that one body made and another may end. */
  shared = 0;
  onHook?: () => void;
  /** Takes what a root that is a join answers, as a test says. */
  reportRoom: (room: Pointer) => number = () => assert.fail("the root is no join");
  /** Makes the root task's frame, as a test says. */
  rootFrame: () => number = () => assert.fail("the test has no root");

  constructor(kind: string, std: Given = {}) {
    const self: { world?: Dynamic } = {};
    const bind =
      (name: string) =>
      (...args: Dynamic[]): Dynamic =>
        self.world[name](...args);
    const given: Given = Object.fromEntries(
      [
        ["root", "makeRoot"],
        ["report", "report"],
        ["report_room", "reportRoom"],
        ["hook", "runHook"],
        ["task_poll", "pollTask"],
        ["task_cancel", "cancelTask"],
        ["task_drop", "dropTask"],
        ["span_base", "spanBase"],
        ["span_len", "spanLen"],
        ["room", "room"],
        ["run_of_room", "runOfRoom"],
        ["with_capacity", "withCapacity"],
        ["extend", "extend"],
        ["iter", "iter"],
        ["cursor_len", "cursorLen"],
        ["next", "next"],
        ["insert", "insert"],
        ["write_codec", "writeCodec"],
        ["read_codec", "readCodec"],
      ].map(([name, method]) => [name, bind(method)]),
    );
    given.hosts = {
      test: {
        "read.start": bind("start"),
        "read.finish": bind("finish"),
        "ping.start": bind("startPing"),
        "ping.finish": bind("finish"),
        call: bind("call"),
        size: (...args: Dynamic[]) => ((self.world.seen = args), 41),
        handle: (...args: Dynamic[]) => ((self.world.seen = args), 9),
      },
      "hd:rt": { abort: bind("abort"), block: bind("block") },
    };
    super(moduleOf(modules, kind), kind, { ...given, ...std });
    self.world = this;
    this.wasm.Stack.value = this.ptr(65536 * 2);
    this.wasm.StackLimit.value = this.ptr(65536 + 32768);
  }

  // The host.

  open(answer: number[]): number {
    let slot = this.slots.findIndex((item) => !item.used);
    if (slot < 0) {
      slot = this.slots.push({ generation: 0, used: false }) - 1;
    }
    const item = this.slots[slot];
    item.used = true;
    item.generation += 1;
    const handle = ((item.generation % 2048) << 20) | slot;
    this.ops.set(handle, { answer, state: "open" });
    return handle;
  }

  write(bytes: ArrayLike<number>, at = 0): number {
    const short = at + bytes.length - this.wasm.buffer.buffer.byteLength;
    if (short > 0) {
      this.wasm.buffer.grow(Math.ceil(short / 65536));
    }
    new Uint8Array(this.wasm.buffer.buffer).set(bytes, at);
    return at + bytes.length;
  }

  start(count: number, length: number): [number, number] {
    // The argument is a text alone, so its bytes, not its codec's.
    const text = this.buffer(length);
    const answer = wire(`${text}${count}`);
    return text.startsWith("!") ? [0, this.write(answer)] : [1, this.open(answer)];
  }

  startPing(size: number, length: number): [number, number] {
    this.seen = [size, [...new Uint8Array(this.wasm.buffer.buffer, 0, length)]];
    return [1, this.open([2, 5])];
  }

  finish(handle: number): number {
    const op = this.close(handle, "done");
    return this.write(op.answer);
  }

  abort(handle: number): void {
    this.close(handle);
  }

  close(handle: number, state?: Operation["state"]): Operation {
    const op = this.ops.get(handle);
    assert(op, `handle ${handle} is not open`);
    if (state) {
      assert.equal(op.state, state);
    }
    this.ops.delete(handle);
    this.slots[handle & 0xf_ffff].used = false;
    this.stale = handle;
    return op;
  }

  waiting(): number[] {
    return [...this.ops].filter(([, op]) => op.state === "open").map(([handle]) => handle);
  }

  /** Completes `handles`, and tells the program so. */
  complete(handles: number[]): number {
    for (const handle of handles) {
      const op = this.ops.get(handle);
      if (op) {
        op.state = "done";
      }
    }
    this.write(new Uint8Array(new Int32Array(handles).buffer));
    return handles.length;
  }

  wake(handles: number[]): void {
    this.wasm.wake(this.complete(handles));
  }

  call(...args: Dynamic[]): number {
    this.seen = args;
    return this.write(wire("called"));
  }

  block(): number {
    return this.complete(this.waiting());
  }

  runHook(): void {
    this.log.push("hook");
    this.onHook?.();
  }

  // Frames.

  flags(at: Pointer): number {
    return this.view.getUint32(Number(at) + F_FLAGS, true);
  }

  mark(at: Pointer, on: number, off = 0): void {
    this.view.setUint32(Number(at) + F_FLAGS, (this.flags(at) & ~off) | on, true);
  }

  slot(at: Pointer, field: number): Dynamic {
    return this.wasm.table.get(this.view.getUint32(Number(at) + field, true));
  }

  poll(at: Pointer): Dynamic {
    const key = Number(at);
    this.polls.set(key, (this.polls.get(key) ?? 0) + 1);
    return this.unmarked(key, () => this.slot(key, F_POLL)(this.ptr(key)));
  }

  /** What `run` answers, which leaves the collector's mark as it was. */
  unmarked(at: Pointer, run: () => Dynamic): Dynamic {
    const before = this.flags(at) & RUNNING;
    const out = run();
    assert.equal(this.flags(at) & RUNNING, before);
    return out;
  }

  cancel(at: Pointer): void {
    this.unmarked(at, () => this.slot(at, F_CANCEL)(this.ptr(Number(at))));
  }

  /** The bytes of a text that is given up. */
  taken(text: Pointer[]): string {
    const out = this.read(text);
    if (Number(text[1])) {
      this.drop(text);
    }
    return out;
  }

  /** A list of tasks, which its holder owns. */
  list(specs: Spec[]): Held {
    const kids = specs.map((spec) => this.make(spec));
    const at = Number(this.wasm.new(this.ptr(Math.max(8, kids.length * this.word)), 0));
    for (const [index, kid] of kids.entries()) {
      this.store(at + index * this.word, kid);
    }
    return { at, kids };
  }

  dropList({ at, kids }: Held): void {
    for (const kid of kids) {
      this.drop(this.ptr(kid));
    }
    this.drop(this.ptr(at));
  }

  /** The cold frame of the text task `spec` describes. */
  make(spec: Spec): number {
    let at: Pointer;
    if (spec.op === "text") {
      const text = this.text(spec.text);
      const name = spec.given ? "given_cold" : "lent_cold";
      at = this.wasm[name](this.ptr(0), ...text, spec.count);
      if (!spec.given) {
        this.drop(text);
      }
    } else if (spec.op === "race") {
      const held = this.list(spec.parts);
      at = this.wasm.race(this.ptr(held.at), this.ptr(held.kids.length));
      // Its holder is a body of its own.
      const outer = Number(this.wasm.frame());
      this.tasks.set(outer, { spec: { op: "hold" }, step: 0, text: "", held });
      this.store(outer + F_CHILD, Number(at));
      return outer;
    } else if (spec.op === "never") {
      at = this.wasm.pending_cold();
    } else {
      at = this.wasm.frame();
      this.tasks.set(Number(at), { spec, step: 0, text: "" });
    }
    return Number(at);
  }

  /** Starts a body's step: its child's frame, or its text at once. */
  begin(task: Task, step: Spec): { at?: Pointer; text?: string } {
    if (step.op === "join") {
      task.held = this.list(step.parts);
      return { at: this.wasm.join(this.ptr(task.held.at), this.ptr(task.held.kids.length)) };
    }
    if (step.op === "cell") {
      const cell = this.wasm.wait_cell();
      const at = this.wasm.wait_cold(cell);
      this.cells.set(Number(cell), at);
      return { at };
    }
    if (step.op === "share") {
      this.shared = this.make(step.part);
      this.poll(this.shared);
      return { text: "s" };
    }
    if (step.op === "end") {
      // `cancel!` of a task that another body made.
      const at = this.wasm.cleanup_cold(this.ptr(this.shared));
      this.drop(this.ptr(this.shared));
      return { at };
    }
    if (step.op === "cancel") {
      const kid = this.make(step.part);
      const [ready, ...text] = this.poll(kid);
      if (ready) {
        this.taken(text);
      }
      const at = this.wasm.cleanup_cold(this.ptr(kid));
      this.drop(this.ptr(kid));
      return { at };
    }
    if (step.op === "drive") {
      const text = this.text(step.text);
      const name = `${step.given ? "given" : "lent"}_${step.slot ? "slot" : "drive"}`;
      const [at, ...got] = this.wasm[name](this.ptr(0), ...text, step.count);
      if (!step.given) {
        this.drop(text);
      }
      return Number(at) ? { at } : { text: this.taken(got) };
    }
    return { at: this.make(step) };
  }

  /** What a step's child answered, as text. */
  answer({ held }: Pick<Task, "held">, step: Spec, got: Pointer[]): string {
    if (step.op === "join") {
      assert(held);
      const room = Number(got[0]);
      const texts = held.kids.map((_, index) => {
        const at = room + 2 * index * this.word;
        return this.taken([this.ptr(this.load(at)), this.ptr(this.load(at + this.word))]);
      });
      if (room) {
        assert.equal(this.count(room), 1);
        this.drop(this.ptr(room));
      }
      return `[${texts.join()}]`;
    }
    if (step.op === "cell") {
      return "c";
    }
    if (step.op === "cancel" || step.op === "end") {
      return got[0] ? "x" : "k";
    }
    return this.taken(got);
  }

  endChild(at: number, task: Task): void {
    this.wasm.release_ref(this.ptr(this.load(at + F_CHILD)));
    this.store(at + F_CHILD, 0);
    if (task.held) {
      this.dropList(task.held);
      task.held = undefined;
    }
  }

  // The bodies: a step after another, then a cleanup when it is cancelled.

  /** The task whose frame is at `at`. */
  task(at: number): Task {
    const task = this.tasks.get(at);
    assert(task, `no task has its frame at ${at}`);
    return task;
  }

  pollTask(frame: Pointer): Dynamic[] {
    const at = Number(frame);
    const none = [0, this.ptr(0), this.ptr(0)];
    if (this.wasm.poll_check(frame)) {
      return none;
    }
    const task = this.task(at);
    const { spec } = task;
    assert(spec.op === "seq" || spec.op === "hold");
    const steps = spec.op === "seq" ? spec.steps : [HOLD];
    this.mark(at, ACTIVE);
    while (task.step < steps.length) {
      const step = steps[task.step];
      if (!this.load(at + F_CHILD)) {
        const { at: child, text } = this.begin(task, step);
        if (child === undefined) {
          task.text += text;
          task.step += 1;
          continue;
        }
        this.store(at + F_CHILD, Number(child));
        // A driven child was polled when it was made.
        if (step.op === "drive") {
          this.mark(at, 0, ACTIVE);
          return none;
        }
      }
      const child = this.load(at + F_CHILD);
      const [ready, ...got] = [this.poll(child)].flat();
      if (!ready) {
        this.mark(at, 0, ACTIVE);
        return none;
      }
      assert(this.flags(child) & DONE);
      task.text += this.answer(task, step, got);
      this.endChild(at, task);
      task.step += 1;
    }
    this.mark(at, DONE, ACTIVE);
    return [1, ...this.text(task.text)];
  }

  cancelTask(frame: Pointer): void {
    const at = Number(frame);
    const task = this.task(at);
    if (!this.wasm.cancel_check(frame)) {
      return;
    }
    this.mark(at, ACTIVE);
    const wait = this.unwind(at, task);
    this.mark(at, wait ? UNWINDING : 0, ACTIVE | (wait ? 0 : UNWINDING));
  }

  /** Whether the body still unwinds. */
  unwind(at: number, task: Task): boolean {
    if (!task.cleaning && this.load(at + F_CHILD)) {
      if (this.wasm.cancel_child(this.ptr(at))) {
        return true;
      }
      this.endChild(at, task);
    }
    const cleanup = task.spec.op === "seq" ? task.spec.cleanup : undefined;
    if (cleanup === undefined || task.cleaned) {
      return false;
    }
    if (!task.cleaning) {
      if (this.wasm.Aband.value) {
        return false;
      }
      task.cleaning = this.make(cleanup);
    }
    const [ready, ...text] = this.poll(task.cleaning);
    if (ready) {
      assert(this.taken(text).length > 0);
      this.log.push("cleaned");
    } else if (!this.wasm.Aband.value) {
      return true;
    } else {
      this.cancel(task.cleaning);
    }
    task.cleaned = true;
    return false;
  }

  dropTask(frame: Pointer): void {
    const at = Number(frame);
    const task = this.task(at);
    if (this.load(at + F_CHILD)) {
      this.endChild(at, task);
    }
    if (task.cleaning) {
      this.drop(this.ptr(task.cleaning));
    }
    this.tasks.delete(at);
  }

  makeRoot(): Pointer {
    return this.ptr(this.rootFrame());
  }

  report(...text: Pointer[]): number {
    this.reports.push(this.taken(text));
    return 7;
  }

  signal(): void {
    for (const [cell, at] of this.cells) {
      this.cells.delete(cell);
      this.wasm.wait_signal(this.ptr(cell));
      this.drop(this.ptr(cell));
      assert(at);
    }
  }

  // Collections: a held one is the address of a block that names it.

  collection(held: Pointer): Store {
    const store = this.stores.get(this.load(Number(held)));
    assert(store, `${held} holds no collection`);
    return store;
  }

  withCapacity(): Pointer[] {
    const at = Number(this.wasm.new(this.ptr(8), 0));
    this.stores.set(at, { base: 0, count: 0, entries: [] });
    return [this.ptr(at), this.ptr(0)];
  }

  room(count: Pointer, size: Pointer): Pointer {
    return this.wasm.new(this.ptr(Number(count) * Number(size)), 0);
  }

  runOfRoom(room: Pointer, count: Pointer): Pointer[] {
    return [room, count];
  }

  extend(held: Pointer, base: Pointer, count: Pointer): void {
    Object.assign(this.collection(held), { base: Number(base), count: Number(count) });
  }

  spanBase(held: Pointer): Pointer {
    return this.ptr(this.collection(held).base);
  }

  spanLen(held: Pointer): Pointer {
    return this.ptr(this.collection(held).count);
  }

  insert(held: Pointer, key: number, at: Pointer, length: Pointer): void {
    if (Number(length)) {
      this.retain(Number(at));
    }
    this.collection(held).entries.push([key, Number(at), Number(length)]);
  }

  iter(held: Pointer): Pointer[] {
    const { entries } = this.collection(held);
    const stride = 4 * this.word;
    const at = Number(this.wasm.new(this.ptr(8 + entries.length * stride), 0));
    this.view.setUint32(at, entries.length, true);
    for (const [index, [key, text, length]] of entries.entries()) {
      const entry = at + 8 + index * stride;
      this.view.setInt32(entry, key, true);
      this.store(entry + 2 * this.word, text);
      this.store(entry + 3 * this.word, length);
    }
    return [this.ptr(at), 0];
  }

  cursorLen(cursor: Pointer): Pointer {
    return this.ptr(this.view.getUint32(this.load(Number(cursor)), true));
  }

  next(cursor: Pointer): Pointer[] {
    const at = this.load(Number(cursor));
    const index = this.view.getUint32(Number(cursor) + this.word, true);
    if (index >= this.view.getUint32(at, true)) {
      return [this.ptr(0), this.ptr(0)];
    }
    this.view.setUint32(Number(cursor) + this.word, index + 1, true);
    const entry = at + 8 + index * 4 * this.word;
    return [this.ptr(entry), this.ptr(entry + 2 * this.word)];
  }

  writeCodec(at: Pointer): Pointer[] {
    return this.text(String(this.view.getBigInt64(Number(at), true)));
  }

  readCodec(...text: Pointer[]): bigint {
    return BigInt(this.taken(text));
  }

  /** Everything ended: no operation, body, or block is left. */
  done(): void {
    assert.deepEqual([...this.ops], []);
    assert.equal(this.tasks.size, 0);
    assert.equal(Number(this.wasm.Root.value), 0);
    assert.equal(Number(this.wasm.BlockingWakes.value), 0);
    for (const table of ["WakeTab", "NodeTab"]) {
      const at = Number(this.wasm[table]?.value ?? 0);
      if (at) {
        this.free(at);
      }
    }
    super.done();
  }
}

each("validates", ALL, (kind) => {
  const names = WebAssembly.Module.exports(moduleOf(modules, kind)).map((entry) => entry.name);
  assert(names.includes("wake"));
});

each("an operation starts, waits and finishes once", ALL, (kind) => {
  for (const name of ["lent_cold", "given_cold"]) {
    const world = new World(kind);
    const text = world.text("a");
    const at = world.wasm[name](world.ptr(0), ...text, 5);
    assert.equal(world.count(Number(text[0])), name === "lent_cold" ? 2 : 1);
    if (name === "lent_cold") {
      world.drop(text);
    }
    const never = world.ptr(0);
    assert.deepEqual(world.poll(at), [0, never, never]);
    assert.deepEqual(world.poll(at), [0, never, never]);
    // A stale handle of the same slot completes nothing.
    const [handle] = world.waiting();
    world.wake([handle + (1 << 20)]);
    assert.deepEqual(world.poll(at), [0, never, never]);
    world.wake([handle]);
    const [ready, ...got] = world.poll(at);
    assert.equal(ready, 1);
    assert.equal(world.taken(got), "a5");
    assert.match(
      world.trap(() => world.poll(at)),
      /suspension-invalid-state/,
    );
    world.drop(at);
    world.done();
  }
});

each("a drive makes no frame for an answer at once", ALL, (kind) => {
  for (const name of ["lent", "given"]) {
    for (const how of ["drive", "slot", "block"]) {
      const world = new World(kind);
      const text = world.text("!now");
      const before = world.live.size;
      const storage = how === "block" ? [world.ptr(4096 + 8)] : [];
      const [at, ...got] = world.wasm[`${name}_${how}`](world.ptr(0), ...text, 1, ...storage);
      assert.equal(Number(at), 0);
      assert.equal(world.taken(got), "!now1");
      if (how !== "slot") {
        assert(world.live.size <= before);
      }
      if (name === "lent") {
        world.drop(text);
      }
      world.done();
    }
  }
});

each("a blocking drive waits in its caller's frame", ALL, (kind) => {
  for (const cancels of kind === "plain" ? [false] : [false, true]) {
    for (const name of ["lent", "given"]) {
      const world = new World(kind);
      const texts = [world.text("a"), world.text("b"), world.text("c")];
      const at = texts.map((text, index) => {
        const storage = 8192 + 256 * index;
        const [frame] = world.wasm[`${name}_block`](
          world.ptr(0),
          ...text,
          index,
          world.ptr(storage),
        );
        assert.equal(Number(frame), storage);
        return storage;
      });
      const handles = world.waiting();
      const zero = world.ptr(0);
      assert.deepEqual(world.poll(at[1]), [0, zero, zero]);
      // The middle one of the list ends first.
      if (cancels) {
        world.cancel(at[1]);
        assert.equal(world.waiting().length, 2);
      }
      world.wake(handles.filter((_, index) => !cancels || index !== 1));
      for (const index of cancels ? [2, 0] : [1, 2, 0]) {
        const [ready, ...got] = world.poll(at[index]);
        assert.equal(ready, 1);
        assert.equal(world.taken(got), `${"abc"[index]}${index}`);
      }
      for (const [index, text] of texts.entries()) {
        // What the emitter's drive does at its end: the glue it was left.
        const field = world.wide ? F_SAVED + 4 : 20;
        const glue = world.view.getInt32(at[index] + field, true);
        assert.equal(glue >= 0, name === "given");
        if (glue >= 0) {
          world.wasm.table.get(glue)(world.ptr(at[index]));
        } else {
          world.drop(text);
        }
      }
      world.done();
    }
  }
});

each("structured arguments and tags cross", ALL, (kind) => {
  const world = new World(kind);
  const text = world.text("hé");
  const [at] = world.wasm.ping_drive(world.ptr(0), world.ptr(77), -3, ...text);
  assert.deepEqual(world.seen, [77, [...sleb(-3), ...wire("hé")]]);
  assert.deepEqual(world.poll(at), [0, 0, 0]);
  world.wake(world.waiting());
  assert.deepEqual(world.poll(at), [1, 2, 5]);
  world.drop(at);
  world.drop(text);

  const [lhs, rhs] = [world.text("x"), world.text("yz")];
  const got = world.wasm.call(world.ptr(0), ...lhs, world.ptr(6), 2.5, 8, ...rhs);
  const bytes = [...encoder.encode("x"), ...sleb(8), ...wire("yz")];
  assert.deepEqual(world.seen, [6, 2.5, bytes.length]);
  assert.equal(world.taken(got), "called");
  // The call owned its first argument.
  world.drop(rhs);

  const held = world.withCapacity();
  world.store(4096, Number(held[0]));
  world.extend(4096, 512, 3);
  assert.equal(Number(world.wasm.size(world.ptr(0), world.ptr(4096))), 41);
  assert.deepEqual(world.seen.map(Number), [512, 3]);
  world.drop(held);
  world.view.setInt32(4096, 13, true);
  assert.equal(world.wasm.handle(world.ptr(4096), 1n << 40n, world.ptr(1)), 9);
  assert.deepEqual(world.seen, [13, 1n << 40n]);
  world.done();
});

each("a frame takes over what a cold call saved", ALL, (kind) => {
  const world = new World(kind);
  const text = world.text("t");
  const saved = 4096;
  world.bytes.fill(0, saved, saved + 56);
  world.store(saved + 8, Number(text[0]));
  // Made for its slots alone, it takes no count until it is handed out.
  const [at, owes] = world.wasm.frame_ensure(world.ptr(0), world.ptr(saved), 0, 0);
  world.tasks.set(Number(at), { spec: { op: "hold" }, step: 0, text: "" });
  assert.equal(owes, 1);
  assert.equal(world.flags(at), RUNNING);
  assert.equal(world.load(Number(at) + 48), Number(text[0]));
  assert.equal(world.count(Number(text[0])), 1);
  assert.deepEqual(world.wasm.frame_ensure(at, world.ptr(saved), owes, 1), [at, 0]);
  assert.equal(world.count(Number(text[0])), 2);
  assert.deepEqual(world.wasm.frame_ensure(at, world.ptr(saved), 0, 1), [at, 0]);
  world.drop(text);
  world.drop(text);
  world.drop(at);
  world.done();
});

each("a frame is polled by one caller, and not once it is done", ALL, (kind) => {
  for (const [flags, message] of [
    [ACTIVE, /suspension-reentrant-poll/],
    [DONE, /suspension-invalid-state/],
  ] as const) {
    const world = new World(kind);
    const at = world.wasm.frame();
    world.mark(at, flags);
    assert.match(
      world.trap(() => world.wasm.poll_check(at)),
      message,
    );
  }
  const world = new World(kind);
  const at = world.wasm.frame();
  world.mark(at, ACTIVE);
  assert.match(
    world.trap(() => world.wasm.cancel_check(at)),
    /suspension-reentrant-poll/,
  );
  // A frame that ended is left as it is; one that unwinds goes on.
  for (const [flags, goes, after] of [
    [0, 1, CANCELLED],
    [DONE, 0, DONE],
    [CANCELLED, 0, CANCELLED],
    [CANCELLED | UNWINDING, 1, CANCELLED | UNWINDING],
  ]) {
    world.mark(at, flags, 0xffff);
    assert.equal(world.wasm.cancel_check(at), goes);
    assert.equal(world.flags(at), after);
  }
});

each("a join polls only the tasks that woke", WAKERS, (kind) => {
  for (const size of [0, 1, 30, 31, 32, 961, 962, 2000]) {
    const world = new World(kind);
    const next = random(size);
    const parts = Array.from({ length: size }, (_, index) => ({
      op: "text" as const,
      text: "t",
      count: index,
    }));
    let held: Held = { at: 0, kids: [] };
    world.rootFrame = () => {
      held = world.list(parts);
      return Number(world.wasm.join(world.ptr(held.at), world.ptr(size)));
    };
    let texts: string[] = [];
    world.reportRoom = (room) => {
      texts = world.answer({ held }, JOIN, [room]).slice(1, -1).split(",");
      return 7;
    };
    let status = world.wasm.poll_room(0);
    assert.equal(world.wasm.AllPolls.value, size);
    let rounds = 0;
    while (status === -1) {
      const open = world.waiting();
      // One of them, or a few.
      const some = open.filter((_, index) => index === 0 || next(open.length) < 9);
      const before = world.wasm.AllPolls.value;
      world.wake(some);
      status = world.wasm.poll_room(0);
      assert.equal(world.wasm.AllPolls.value - before, some.length);
      rounds += 1;
    }
    assert(rounds <= size);
    assert.equal(status, 7);
    if (size) {
      assert.deepEqual(
        texts,
        parts.map((part) => `t${part.count}`),
      );
    }
    world.dropList(held);
    world.done();
  }
});

each("a race's first ready task wins", WAKERS, (kind) => {
  const world = new World(kind);
  world.rootFrame = () =>
    world.make({
      op: "race",
      parts: ["a", "b", "c"].map((text, count) => ({ op: "text", text, count })),
    });
  assert.equal(world.wasm.poll(0), -1);
  const [, lhs, rhs] = world.waiting();
  world.wake([rhs, lhs]);
  assert.equal(world.wasm.poll(0), 7);
  assert.deepEqual(world.reports, ["b1"]);
  world.done();

  const none = new World(kind);
  none.rootFrame = () => none.make({ op: "race", parts: [] });
  assert.match(
    none.trap(() => none.wasm.poll(0)),
    /explicit-panic: `race!` of an empty list/,
  );
});

each("an entry that waits collects only when a collection is due", ALL, (kind) => {
  for (const waits of [20, 80]) {
    let asked = 0;
    let adopted = 0;
    let waiting = true;
    const world = new World(kind, {
      due: () => ((asked += 1), waiting && asked % 10 === 0 ? 1 : 0),
      adopt_deferred: () => ((adopted += 1), world.ptr(0)),
    });
    const collected = (): number =>
      world.log.filter((item) => Array.isArray(item) && item[0] === "collect").length;
    const step: Spec = { op: "text", text: "a", count: 0 };
    world.rootFrame = () => world.make({ op: "seq", steps: Array(waits).fill(step) });
    for (let k = 0; k < waits; k += 1) {
      const [before, taken] = [asked, adopted];
      assert.equal(world.wasm.collect_poll(0), -1);
      assert(asked > before, "each wait asks");
      // Ended workers' candidates count toward what is due.
      assert.equal(adopted > taken, kind === "threads");
      world.wake(world.waiting());
    }
    assert.equal(collected(), Math.floor(asked / 10), `collections in ${waits} waits`);
    // The end collects, due or not.
    waiting = false;
    const before = collected();
    assert.equal(world.wasm.collect_poll(0), 7);
    assert.equal(collected(), before + 1);
    world.done();
  }
});

/** A root that is a join of `parts`, and what it answers as text. */
function joined(world: World, parts: () => Spec[]): () => void {
  let held: Held = { at: 0, kids: [] };
  world.rootFrame = () => {
    held = world.list(parts());
    return Number(world.wasm.join(world.ptr(held.at), world.ptr(held.kids.length)));
  };
  world.reportRoom = (room) => {
    world.reports.push(world.answer({ held }, JOIN, [room]));
    return 7;
  };
  return () => world.dropList(held);
}

each("a task that another cancels ends the join that waits on it", WAKERS, (kind) => {
  const world = new World(kind);
  const drop = joined(world, () => {
    world.shared = world.make({ op: "text", text: "a", count: 0 });
    world.retain(world.shared);
    const other: Spec = { op: "seq", steps: [{ op: "text", text: "b", count: 0 }, { op: "end" }] };
    const make = world.make.bind(world);
    world.make = (spec) => (spec.op === "shared" ? world.shared : make(spec));
    return [{ op: "shared" }, other];
  });
  assert.equal(world.wasm.poll_room(0), -1);
  const [, handle] = world.waiting();
  world.wake([handle]);
  // No completion follows, as the host's operation was aborted.
  assert.equal(world.wasm.poll_room(0), -2);
  drop();
  world.done();
});

each("a cleanup wakes who cancels, not who made the task", WAKERS, (kind) => {
  const world = new World(kind);
  const text = (name: string): Spec => ({ op: "text", text: name, count: 0 });
  const slow: Spec = { op: "seq", steps: [text("a")], cleanup: text("b") };
  const drop = joined(world, () => [
    {
      op: "seq",
      steps: [{ op: "share", part: { op: "seq", steps: [{ op: "join", parts: [slow] }] } }],
    },
    { op: "seq", steps: [text("c"), { op: "end" }] },
  ]);
  assert.equal(world.wasm.poll_room(0), -1);
  world.wake([world.waiting()[1]]);
  assert.equal(world.wasm.poll_room(0), -1);
  world.wake(world.waiting());
  assert.equal(world.wasm.poll_room(0), 7);
  assert.deepEqual(world.reports, ["[s,c0k]"]);
  drop();
  world.done();
});

each("one driver owns a root", ALL, (kind) => {
  const world = new World(kind);
  world.rootFrame = () => world.make({ op: "text", text: "a", count: 0 });
  assert.equal(world.wasm.poll(3), -1);
  assert.match(
    world.trap(() => world.wasm.poll(4)),
    /suspension-competing-driver/,
  );
});

test("the idle hook runs where every task waits (wasm32)", () => {
  const world = new World("wasm32");
  // A closure object, whose code is in the fourth slot.
  world.view.setUint32(4096, 3, true);
  world.wasm.idle_hook(4096);
  world.rootFrame = () => world.make({ op: "seq", steps: [{ op: "cell" }, { op: "cell" }] });
  world.onHook = () => world.signal();
  assert.equal(world.wasm.poll(0), 7);
  assert.deepEqual(world.reports, ["cc"]);
  assert.equal(world.log.filter((item) => item === "hook").length, 2);
  world.onHook = undefined;
  assert.equal(world.wasm.idle_block(), 0);
  world.done();
});

/** A random task of texts, joins, races, cells and cancels. */
function grow(next: Next, depth: number, wide: boolean): Spec {
  const text = () => ({
    op: "text" as const,
    text: `${next(4) ? "" : "!"}${"abcdef"[next(6)]}`,
    count: next(3),
    given: next(2) === 0,
  });
  const some = (least: number, most: number, make: () => Spec): Spec[] =>
    Array.from({ length: least + next(most - least + 1) }, make);
  const task = (level: number): Spec => {
    if (level === 0 || next(4) === 0) {
      return text();
    }
    if (wide && next(3) === 0) {
      return { op: "race", parts: some(1, 4, () => task(level - 1)) };
    }
    const steps = some(1, 3, (): Spec => {
      const kind = next(wide ? 7 : 2);
      if (kind === 0) {
        return { ...text(), op: "drive", slot: next(2) === 0 };
      }
      if (kind === 2) {
        return { op: "join", parts: some(0, next(9) ? 4 : 40, () => task(level - 1)) };
      }
      if (kind === 3) {
        return { op: "cell" };
      }
      if (kind === 4) {
        return { op: "cancel", part: task(level - 1) };
      }
      return task(level - 1);
    });
    const cleanup = wide && next(2) === 0 ? text() : undefined;
    return { op: "seq", steps, cleanup };
  };
  return task(depth);
}

/** Whether `text` from `at` on may be what `spec` answers: each end of it. */
function ends(spec: Spec, text: string, starts: Set<number>): Set<number> {
  if (spec.op === "race") {
    return new Set(spec.parts.flatMap((part) => [...ends(part, text, starts)]));
  }
  if (spec.op === "seq") {
    return spec.steps.reduce((from, step) => ends(step, text, from), starts);
  }
  const after = (from: Set<number>, tokens: string[]): Set<number> =>
    new Set(
      [...from].flatMap((at) =>
        tokens.filter((token) => text.startsWith(token, at)).map((token) => at + token.length),
      ),
    );
  if (spec.op === "join") {
    const inner = spec.parts.reduce(
      (from, part, index) => ends(part, text, index ? after(from, [","]) : from),
      after(starts, ["["]),
    );
    return after(inner, ["]"]);
  }
  if (spec.op === "cell") {
    return after(starts, ["c"]);
  }
  if (spec.op === "cancel") {
    return after(starts, ["k", "x"]);
  }
  assert(spec.op === "text" || spec.op === "drive");
  return after(starts, [`${spec.text}${spec.count}`]);
}

/** One round of the host and of who else holds the root. */
function disturb(world: World, next: Next, cancels: boolean, seed: number): void {
  const open = world.waiting();
  const some = open.filter(() => next(3) === 0);
  if (some.length === 0 && open.length) {
    some.push(open[next(open.length)]);
  }
  // A handle that ended wakes nothing.
  if (world.stale !== undefined && next(4) === 0) {
    some.splice(next(some.length + 1), 0, world.stale);
  }
  assert(some.length || world.cells.size, `seed ${seed} waits on nothing`);
  if (some.length) {
    world.wake(some);
  }
  if (world.cells.size && (open.length === 0 || next(3) === 0)) {
    world.signal();
  }
  if (cancels && next(3) === 0) {
    world.wasm[next(3) ? "entry_cancel" : "entry_abandon"]();
  }
}

each("random tasks under random schedules end as they should", ALL, (kind) => {
  const seen = { ready: 0, cancelled: 0, cut: 0, cleaned: 0 };
  for (let seed = 0; seed < 400; seed += 1) {
    const next = random(seed);
    const world = new World(kind);
    const wide = kind !== "plain";
    const spec = grow(next, 3, wide);
    const cancels = wide && next(3) === 0;
    world.rootFrame = () => world.make(spec);
    let status = world.wasm.poll(0);
    let rounds = 0;
    while (status === -1) {
      rounds += 1;
      assert(rounds < 2000, `seed ${seed} does not end`);
      disturb(world, next, cancels, seed);
      status = world.wasm.poll(0);
    }
    if (status === 7) {
      const [text] = world.reports;
      assert(ends(spec, text, new Set([0])).has(text.length), `seed ${seed}: ${text}`);
      seen.ready += 1;
    } else {
      assert([-2, -3].includes(status), `seed ${seed}: ${status}`);
      seen[status === -2 ? "cancelled" : "cut"] += 1;
    }
    seen.cleaned += world.log.filter((item) => item === "cleaned").length;
    world.signal();
    world.done();
  }
  assert(seen.ready > 100);
  if (kind !== "plain") {
    assert(seen.cancelled > 10 && seen.cut > 10 && seen.cleaned > 10, JSON.stringify(seen));
  }
});

// The codecs.

const VALUES: Record<string, number[][]> = {
  bool: [[0], [1]],
  i8: [-128, -1, 0, 127].map(sleb),
  u16: [0, 127, 128, 65535].map(uleb),
  i32: [-(2 ** 31), -1, 0, 63, 64, 2 ** 31 - 1].map(sleb),
  i64: [-(1n << 63n), -1n, 0n, (1n << 63n) - 1n].map(sleb),
  u64: [0n, 1n, (1n << 64n) - 1n].map(uleb),
  char: [0, 0x7f, 0xd7ff, 0xe000, 0x10ffff].map(uleb),
  f32: [0, -1.5, Infinity].map((value) => floats(value, 4)),
  f64: [0, -0, 1e300].map((value) => floats(value, 8)),
  text: ["", "a", "héllo", "x".repeat(300)].map(wire),
  empty: [[]],
  record: [[...sleb(-5), ...sleb(70000), ...wire("in"), ...floats(2.5, 8)]],
  maybe: [[0], [1, ...wire("")], [1, ...wire("some")]],
  shape: [
    [0],
    [1, ...sleb(-9)],
    [2, ...wire("text")],
    [3, ...floats(1.25, 4), ...uleb(200)],
    [4, ...floats(-7.5, 8)],
    [5, ...sleb(-(1n << 60n)), ...uleb(4000000000)],
  ],
  flags: [[0], [1, 0], [1, 1], [2], [3]],
  object: [[...sleb(3), ...wire("held")]],
  bytes: [[0], [3, 1, 2, 3], [...uleb(200), ...new Uint8Array(200).fill(7)]],
  ints: [[0], [2, ...sleb(-1), ...sleb(1 << 30)]],
  texts: [[0], [3, ...wire("a"), ...wire(""), ...wire("ccc")]],
  table: [[0], [2, ...sleb(4), ...wire("four"), ...sleb(-5), ...wire("")]],
  codec: [wire("-9007199254740993")],
};

each("every codec writes what it read, and counts what it made", ALL, (kind) => {
  for (const [name, values] of Object.entries(VALUES)) {
    for (const bytes of values) {
      const world = new World(kind);
      const inward = name === "codec" ? "in_codec" : name;
      const outward = name === "codec" ? "out_codec" : name;
      world.write(bytes, 11);
      const got = [world.wasm[`dec_${inward}`](11)].flat();
      const at = got.pop();
      assert.equal(at, 11 + bytes.length, name);
      // Over other bytes, across the page's end.
      const from = 65536 - 1;
      const after = world.wasm[`enc_${outward}`](from, ...got);
      assert.equal(after, from + bytes.length, name);
      const written = [...new Uint8Array(world.wasm.buffer.buffer, from, bytes.length)];
      assert.deepEqual(written, bytes, name);
      if (name === "object") {
        world.drop(got[0]);
      } else {
        for (const block of world.live.keys()) {
          assert.equal(world.view.getInt32(block, true), 1, name);
        }
        for (const block of world.live.keys()) {
          world.free(block);
        }
      }
      assert.equal(Number(world.wasm.Stack.value), 65536 * 2);
      world.done();
    }
  }
});

each("a decoder refuses what no value encodes to", ALL, (kind) => {
  const refused: [string, number[], RegExp][] = [
    ["bool", [2], /out of range/],
    ["i8", sleb(128), /out of range/],
    ["u16", uleb(65536), /out of range/],
    ["i32", sleb(2n ** 31n), /out of range/],
    ["char", uleb(0xd800), /not a Unicode scalar/],
    ["char", uleb(0xdfff), /not a Unicode scalar/],
    ["char", uleb(0x110000), /not a Unicode scalar/],
    ["char", uleb((1n << 32n) + 65n), /not a Unicode scalar/],
    ["maybe", [2], /does not decode/],
    ["shape", uleb((1n << 32n) + 1n), /does not decode/],
    ["text", uleb(65536), /does not decode/],
    ["text", uleb((1n << 32n) + 1n), /does not decode/],
    ["ints", uleb(0xffff_ffff), /does not decode/],
    ["table", uleb(1n << 40n), /does not decode/],
    ["u64", [...Array.from({ length: 9 }, () => 255), 2], /does not decode/],
    ["u64", Array.from({ length: 11 }, () => 128), /does not decode/],
  ];
  for (const [name, bytes, message] of refused) {
    const world = new World(kind);
    world.write(bytes);
    assert.match(
      world.trap(() => world.wasm[`dec_${name}`](0)),
      message,
      name,
    );
  }
  const world = new World(kind);
  assert.match(
    world.trap(() => world.wasm.dec_never(0)),
    /host-contract: read answered, but it never returns/,
  );
});

each("no bytes make a decoder read past the buffer", ALL, (kind) => {
  const names = Object.keys(VALUES).filter((name) => name !== "codec");
  const next = random(5);
  for (let round = 0; round < 1500; round += 1) {
    const world = new World(kind);
    const name = names[next(names.length)];
    const valid = VALUES[name][next(VALUES[name].length)];
    // A value cut short at the buffer's end, or any bytes there.
    const bytes = next(2)
      ? valid.slice(0, next(valid.length + 1))
      : Array.from({ length: next(12) }, () => next(256) & (next(2) ? 255 : 7));
    world.write(bytes, 65536 - bytes.length);
    try {
      const got = [world.wasm[`dec_${name}`](65536 - bytes.length)].flat();
      assert(got.pop() <= 65536);
    } catch (error) {
      if (!(error instanceof WebAssembly.RuntimeError)) {
        throw error;
      }
      assert.match(world.stderr.join(""), /host-contract/);
    }
  }
});

each("a value that reaches itself is refused", ALL, (kind) => {
  const world = new World(kind);
  world.write([...sleb(3), ...wire("held")]);
  const [at] = world.wasm.dec_object(0);
  const mark = 0x4000_0000;
  world.view.setUint32(Number(at) - 8, mark | 1, true);
  assert.match(
    world.trap(() => world.wasm.enc_object(0, at)),
    /boundary-cycle/,
  );
  world.view.setUint32(Number(at) - 8, 1, true);
  world.wasm.enc_object(0, at);
  assert.equal(world.view.getUint32(Number(at) - 8, true), 1);
});

each("the buffer cannot grow past its memory", ["wasm32"], (kind) => {
  const world = new World(kind);
  world.wasm.fit(65537);
  assert.equal(world.wasm.buffer.buffer.byteLength, 131072);
  world.wasm.fit(131072);
  assert.equal(world.wasm.buffer.buffer.byteLength, 131072);
});
