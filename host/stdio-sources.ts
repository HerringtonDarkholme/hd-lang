// cost: O(1) lookup per slot; validation and cleanup visit at most the three standard streams.
// Per-host resource namespaces. Guest ids never become OS descriptors until
// their original provider validates them. Three slots bound all work here.
import { closeSync } from "node:fs";
import type { MessagePort } from "node:worker_threads";

export const STALE_STDIO = "stdio source is closed or already moved";
export type StdioResource =
  | { tag: "Descriptor"; fd: number }
  // A regular file whose logical cursor is past 0: relayed from `at` with
  // positioned IO, since Node has no public way to move a descriptor's
  // OS cursor before a child inherits it. The process worker closes it, as
  // its relay can outlive the start of the child (process-routing.ts).
  | { tag: "Positioned"; fd: number; at: number }
  | { tag: "ChildPipe"; pipe: number; stream: "stdin" | "stdout" | "stderr" }
  | { tag: "SpecialFile"; file: number };

type Value = ReturnType<typeof JSON.parse>;
interface Provider {
  has: (id: number) => boolean;
  take: (id: number) => StdioResource;
}
export interface ClaimedStdio {
  destinations: (Value | null)[];
  // Ends the claim once the process worker has the request: closes what a
  // child inherits, and a special file unless `keepSpecial`.
  dispose: (keepSpecial?: boolean) => void;
}

export class StdioSources {
  private providers = new Map<number, Provider>();
  private specialDispose: (id: number) => void = () => {};
  private connectSpecial: (() => void) | undefined;

  register(kind: number, provider: Provider): void {
    this.providers.set(kind, provider);
  }

  special(dispose: (id: number) => void, connect: () => void): void {
    this.specialDispose = dispose;
    this.connectSpecial = connect;
  }

  claim(command: Value, spawn: boolean): ClaimedStdio {
    const slots = [spawn ? command.input : null, command.stdout, command.stderr];
    // Validate every id first; repeated references share one claimed resource.
    for (const slot of slots) {
      if (slot?.tag === "Handle") {
        const { kind, id } = slot.source;
        if (id > BigInt(Number.MAX_SAFE_INTEGER) || !this.providers.get(kind)?.has(Number(id))) {
          throw new Error(STALE_STDIO);
        }
      }
    }
    const claimed = new Map<string, StdioResource>();
    let disposed = false;
    const release = (keepSpecial: boolean, sent: boolean): void => {
      if (disposed) {
        return;
      }
      disposed = true;
      for (const source of claimed.values()) {
        if (source.tag === "Descriptor" || (source.tag === "Positioned" && !sent)) {
          closeSync(source.fd);
        }
        if (source.tag === "SpecialFile" && !keepSpecial) {
          this.specialDispose(source.file);
        }
      }
    };
    try {
      const destinations = slots.map((slot) => {
        if (slot?.tag !== "Handle") {
          return slot ?? null;
        }
        const { kind, id } = slot.source;
        const key = `${kind}:${id}`;
        let source = claimed.get(key);
        if (!source) {
          source = this.providers.get(kind)!.take(Number(id));
          claimed.set(key, source);
          if (source.tag === "SpecialFile") {
            this.connectSpecial?.();
          }
        }
        return source;
      });
      return { destinations, dispose: (keepSpecial = false) => release(keepSpecial, true) };
    } catch (error) {
      release(false, false);
      throw error;
    }
  }
}

// The special-file helper retains its existing short IPC operations. Only
// claimed special files establish this channel between the two IO workers.
export interface FileRouteRequest {
  id: number;
  file: number;
  op: "claim" | "read" | "write" | "dispose";
  max?: number;
  bytes?: Uint8Array;
}

export class FileRouteClient {
  private next = 1;
  private waiting = new Map<
    number,
    { resolve: (value: Value) => void; reject: (error: Error) => void }
  >();
  private port: MessagePort;
  constructor(port: MessagePort) {
    this.port = port;
    port.on("message", ({ id, result }) => {
      const waiter = this.waiting.get(id);
      if (waiter) {
        this.waiting.delete(id);
        waiter.resolve(result);
      }
    });
    port.on("close", () => {
      for (const waiter of this.waiting.values()) {
        waiter.reject(new Error("file routing channel closed"));
      }
      this.waiting.clear();
    });
  }
  close(): void {
    this.port.close();
  }
  call(request: Omit<FileRouteRequest, "id">): Promise<Value> {
    const id = this.next++;
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      this.port.postMessage({ ...request, id });
    });
  }
}
