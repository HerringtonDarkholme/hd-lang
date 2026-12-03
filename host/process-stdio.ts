// Shared output preparation for captured commands and spawned children.
import { openSync, closeSync } from "node:fs";
import { processPipe } from "./process-pipe.ts";
import type { ProcessPipe } from "./process-pipe.ts";
import type { Socket } from "node:net";
import type { StdioResource } from "./stdio-sources.ts";
import type { RoutedStdio } from "./process-routing.ts";
import type { Readable } from "node:stream";

export type Destination =
  | { tag: "Inherit" }
  | { tag: "Null" }
  | { tag: "Append"; path: string }
  | { tag: "Piped" }
  | { tag: "Stdout" }
  | StdioResource;

type ChildStream = number | "pipe" | "inherit" | "ignore" | Socket;
export interface OutputStdio {
  stdout: ChildStream;
  stderr: ChildStream;
  reader: Readable | null;
  closeParents: () => void;
  destroy: () => void;
}

// cost: at most two opens; merged capture adds one shared endpoint. A merge
// inherits the same descriptor twice, before any output is read or decoded.
export async function outputStdio(
  stdout: Destination | null | undefined,
  stderr: Destination | null | undefined,
  capture: boolean,
  routed?: RoutedStdio,
): Promise<OutputStdio> {
  const opened: number[] = [];
  let pipe: ProcessPipe | undefined;
  const closeParents = (): void => {
    for (const fd of opened.splice(0)) {
      closeSync(fd);
    }
    pipe?.closeWriter();
  };
  const destroy = (): void => {
    closeParents();
    pipe?.reader.destroy();
  };
  const destination = (to: Destination | null | undefined, index: number): ChildStream => {
    const source = routed?.slots[index];
    if (source !== undefined) {
      return source as ChildStream;
    }
    switch (to?.tag) {
      case undefined:
        return capture ? "pipe" : "inherit";
      case "Piped":
        return "pipe";
      case "Inherit":
        return "inherit";
      case "Null":
        return "ignore";
      case "Append": {
        const fd = openSync(to.path, "a");
        opened.push(fd);
        return fd;
      }
      case "Descriptor":
        return to.fd;
      case "Positioned":
      case "ChildPipe":
      case "SpecialFile":
        throw new Error("stdio source was not prepared");
      case "Stdout":
        throw new Error("Stdio.Stdout is valid only for stderr");
    }
  };
  try {
    let out = destination(stdout, 1);
    let err: ChildStream;
    if (stderr?.tag === "Stdout") {
      if (out === "pipe") {
        pipe = await processPipe();
        out = pipe.writer;
        err = pipe.writer;
      } else {
        err = out === "inherit" ? 1 : out;
      }
    } else {
      err = destination(stderr, 2);
    }
    return { stdout: out, stderr: err, reader: pipe?.reader ?? null, closeParents, destroy };
  } catch (error) {
    destroy();
    throw error;
  }
}
