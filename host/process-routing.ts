// cost: O(1) setup per standard stream; adapters copy each remaining byte once with backpressure.
// OS descriptors are inherited directly. A host stream that already holds
// bytes uses one bounded endpoint and a backpressured streaming adapter.
import { closeSync, read, write } from "node:fs";
import { promisify } from "node:util";
import { pipeline } from "node:stream/promises";
import { Readable, Writable } from "node:stream";
import { processPipe } from "./process-pipe.ts";
import { FileRouteClient, STALE_STDIO } from "./stdio-sources.ts";
import type { StdioResource } from "./stdio-sources.ts";
import type { MessagePort } from "node:worker_threads";
import type { Destination } from "./process-stdio.ts";

const readAt = promisify(read);
const writeAt = promisify(write);

export type ChildStream = number | Readable | Writable | "pipe" | "inherit" | "ignore";
export interface PipeSource {
  stream: Readable | Writable;
  direct: boolean;
}
let takePipe: ((pipe: number) => PipeSource) | undefined;
let files: FileRouteClient | undefined;
export function pipeResolver(resolve: NonNullable<typeof takePipe>): void {
  takePipe = resolve;
}
export function fileRouteConnection(port: MessagePort): void {
  files = new FileRouteClient(port);
}
export function closeFileRoutes(): void {
  files?.close();
  files = undefined;
}

// The positioned files a relay has taken, which it closes when it ends.
const relayed = new WeakSet<StdioResource>();

// Closes the positioned files of a request that no relay took: its start was
// cancelled or refused. The worker owns them from the request on, so that no
// descriptor closes, and is issued again, under a relay that still uses it.
export function closeUnrelayed(destinations: unknown[]): void {
  for (const destination of new Set(destinations as (Destination | null | undefined)[])) {
    if (destination?.tag === "Positioned" && !relayed.has(destination)) {
      relayed.add(destination);
      closeSync(destination.fd);
    }
  }
}

interface Relay {
  input: boolean;
  task: Promise<void>;
  abort: () => void;
  error: Error | null;
}
export class RoutedStdio {
  slots: (ChildStream | undefined)[] = [undefined, undefined, undefined];
  private parents: (() => void)[] = [];
  private relays: Relay[] = [];
  private closed = false;
  closeParents(): void {
    for (const close of this.parents.splice(0)) {
      close();
    }
  }
  abort(): void {
    if (this.closed) {
      return;
    }
    this.closed = true;
    this.closeParents();
    for (const relay of this.relays) {
      relay.abort();
    }
  }
  async finish(): Promise<void> {
    for (const relay of this.relays) {
      if (relay.input) {
        relay.abort();
      }
    }
    await Promise.all(this.relays.filter((relay) => !relay.input).map((relay) => relay.task));
    const error = this.relays.find((relay) => !relay.input && relay.error)?.error;
    this.abort();
    if (error) {
      throw error;
    }
  }
  async source(source: StdioResource, index: number): Promise<ChildStream> {
    if (source.tag === "Descriptor") {
      return source.fd;
    }
    let stream: Readable | Writable;
    let dispose = () => {};
    if (source.tag === "Positioned") {
      // cost: one relay per routed positioned file; each byte is copied once.
      // An aborted relay's last read or write still runs, so the descriptor
      // closes after it.
      relayed.add(source);
      const fd = source.fd;
      let at = source.at;
      let last: Promise<unknown> = Promise.resolve();
      const close = (): void => closeSync(fd);
      dispose = () => {
        dispose = () => {};
        void last.then(close, close);
      };
      stream =
        index === 0
          ? Readable.from(
              (async function* () {
                for (;;) {
                  const buffer = Buffer.allocUnsafe(65536);
                  const reading = readAt(fd, buffer, 0, buffer.length, at);
                  last = reading;
                  const { bytesRead } = await reading;
                  if (bytesRead === 0) {
                    return;
                  }
                  at += bytesRead;
                  yield buffer.subarray(0, bytesRead);
                }
              })(),
            )
          : new Writable({
              write(bytes: Buffer, _encoding, callback) {
                const writing = (async () => {
                  for (let done = 0; done < bytes.length;) {
                    const { bytesWritten } = await writeAt(
                      fd,
                      bytes,
                      done,
                      bytes.length - done,
                      at,
                    );
                    done += bytesWritten;
                    at += bytesWritten;
                  }
                })();
                last = writing;
                void writing.then(callback.bind(null, null), callback);
              },
            });
    } else if (source.tag === "ChildPipe") {
      if (!takePipe) {
        throw new Error(STALE_STDIO);
      }
      const taken = takePipe(source.pipe);
      stream = taken.stream;
      if (taken.direct) {
        this.parents.push(() => stream.destroy());
        return stream;
      }
    } else {
      const client = files;
      if (!client) {
        throw new Error("file routing channel is unavailable");
      }
      const claimed = await client.call({ op: "claim", file: source.file });
      if (!claimed.ok) {
        throw new Error(STALE_STDIO);
      }
      let released = false;
      dispose = () => {
        if (!released) {
          released = true;
          void client.call({ op: "dispose", file: source.file }).catch(() => {});
        }
      };
      stream =
        index === 0
          ? Readable.from(
              (async function* () {
                for (;;) {
                  const read = await client.call({ op: "read", file: source.file, max: 65536 });
                  if (!read.ok) {
                    throw new Error(read.error.message ?? read.error.tag);
                  }
                  if (read.value.length === 0) {
                    return;
                  }
                  yield read.value;
                }
              })(),
            )
          : new Writable({
              write(bytes, _encoding, callback) {
                void client
                  .call({ op: "write", file: source.file, bytes })
                  .then((result) => {
                    if (!result.ok) {
                      throw new Error(result.error.message ?? result.error.tag);
                    }
                  })
                  .then(callback.bind(null, null), callback);
              },
            });
    }
    const pipe = await processPipe().catch((error: Error) => {
      dispose();
      throw error;
    });
    this.parents.push(pipe.closeWriter);
    const relay: Relay = {
      input: index === 0,
      task: Promise.resolve(),
      error: null,
      abort: () => {
        pipe.reader.destroy();
        stream.destroy();
        dispose();
      },
    };
    relay.task = (
      index === 0
        ? pipeline(stream as Readable, pipe.reader)
        : pipeline(pipe.reader, stream as Writable)
    )
      .catch((error: Error) => {
        relay.error = error;
      })
      .finally(() => dispose());
    this.relays.push(relay);
    return pipe.writer;
  }
}

export async function routedStdio(
  destinations: (Destination | null | undefined)[],
): Promise<RoutedStdio> {
  const routed = new RoutedStdio();
  const claimed = new Map<StdioResource, ChildStream>();
  try {
    for (const [index, destination] of destinations.entries()) {
      if (
        destination?.tag === "Descriptor" ||
        destination?.tag === "Positioned" ||
        destination?.tag === "ChildPipe" ||
        destination?.tag === "SpecialFile"
      ) {
        let stream = claimed.get(destination);
        if (stream === undefined) {
          stream = await routed.source(destination, index);
          claimed.set(destination, stream);
        }
        routed.slots[index] = stream;
      }
    }
    return routed;
  } catch (error) {
    routed.abort();
    throw error;
  }
}
