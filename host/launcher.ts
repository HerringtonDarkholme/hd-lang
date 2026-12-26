// The host trait of the program `hd` (`selfhost/src/host.hd` `Launcher`),
// for a build of `hd` that runs it on Node. Node has no file locks, so
// `hd --launcher` (`crates/hd_command/src/launcher.rs`) holds the program's:
// it answers one JSON line for each asked of it, and gives every lock back
// when this process ends.
//
// cost: one process for a program that locks a file, and a line each way per
// call.
import type { ChildProcessWithoutNullStreams } from "node:child_process";

const { spawn } = process.getBuiltinModule("node:child_process");
const { createInterface } = process.getBuiltinModule("node:readline");

type Result = { ok: true; value: unknown } | { ok: false; error: string };
type Reply = { id: number; value?: unknown; error?: string };

/** What the program asks: a method's name, or its name and argument. */
type Ask = string | Record<string, unknown>;

/** The lock files of the `hd` at `path`, whose process starts with the first. */
class LockFiles {
  readonly #path: string;
  #process: ChildProcessWithoutNullStreams | undefined;
  readonly #waiting = new Map<number, (result: Result) => void>();
  #asked = 0;

  constructor(path: string) {
    this.#path = path;
  }

  #start(): ChildProcessWithoutNullStreams {
    const child = spawn(this.#path, ["--launcher"], { stdio: ["pipe", "pipe", "inherit"] });
    createInterface({ input: child.stdout }).on("line", (line) => {
      const { id, value, error }: Reply = JSON.parse(line);
      this.#answer(id, error === undefined ? { ok: true, value } : { ok: false, error });
    });
    const ended = (why: string): void => {
      this.#process = undefined;
      for (const id of this.#waiting.keys()) {
        this.#answer(id, { ok: false, error: `hd --launcher: ${why}` });
      }
    };
    child.on("error", (error) => ended(error.message));
    child.on("exit", (code) => ended(`it ended with ${code}`));
    child.stdin.on("error", () => {});
    return child;
  }

  #answer(id: number, result: Result): void {
    const answer = this.#waiting.get(id);
    this.#waiting.delete(id);
    this.#hold(this.#waiting.size > 0);
    answer?.(result);
  }

  /** Keeps this process running while an answer is to come, and only then. */
  #hold(busy: boolean): void {
    const streams = [this.#process, this.#process?.stdin, this.#process?.stdout];
    for (const stream of streams as ({ ref(): void; unref(): void } | undefined)[]) {
      if (busy) {
        stream?.ref();
      } else {
        stream?.unref();
      }
    }
  }

  ask(ask: Ask, file?: number): Promise<Result> {
    this.#process ??= this.#start();
    const child = this.#process;
    const id = this.#asked++;
    return new Promise((answer) => {
      this.#waiting.set(id, answer);
      this.#hold(true);
      child.stdin.write(`${JSON.stringify({ id, file, ask })}\n`);
    });
  }

  /** The file that `ask` opens, as the program's `LockFile`; null for none. */
  async open(ask: Ask): Promise<Result> {
    const opened = await this.ask(ask);
    if (!opened.ok || opened.value === null) {
      return opened;
    }
    const file = opened.value as number;
    const unit = (result: Result): Result => (result.ok ? { ok: true, value: undefined } : result);
    return {
      ok: true,
      value: {
        lock: async (shared: boolean) => unit(await this.ask({ lock: shared }, file)),
        try_lock: (shared: boolean) => this.ask({ try_lock: shared }, file),
        unlock: async () => unit(await this.ask("unlock", file)),
        read: async () => {
          const read = await this.ask("read", file);
          return read.ok ? { ok: true, value: Uint8Array.from(read.value as number[]) } : read;
        },
        write: async (bytes: Uint8Array) =>
          unit(await this.ask({ write: Array.from(bytes) }, file)),
        dispose: async () => {
          await this.ask("dispose", file);
        },
      },
    };
  }
}

/** The program's `Launcher`, of the `hd` at `path` and its version. */
export function launcher(path: string, version: string) {
  const files = new LockFiles(path);
  return {
    version: () => version,
    releases: () => "https://github.com/",
    // A build that runs programs on Node loads no C library, so nothing asks
    // which are granted.
    target: () => null,
    granted: async () => ({ ok: false, error: "this build of hd loads no C library" }),
    lock_file: (file: string) => files.open({ lock_file: file }),
    existing_lock_file: (file: string) => files.open({ existing_lock_file: file }),
  };
}
