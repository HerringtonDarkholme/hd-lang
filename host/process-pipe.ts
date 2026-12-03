// One inheritable endpoint for both child output descriptors. The child writes
// into one kernel stream, so merge order is preserved before Node sees chunks.
// Node has no public anonymous-pipe constructor; its documented stdio Stream
// forwarding accepts a local connection (a named pipe on Windows).
import { randomUUID } from "node:crypto";
import { openSync, closeSync } from "node:fs";
import { createConnection, createServer } from "node:net";
import type { Socket } from "node:net";

export interface ProcessPipe {
  reader: Socket;
  writer: Socket | number;
  closeWriter: () => void;
}

// cost: one listener and one local connection per requested merged capture;
// no extra process, per-byte forwarding task, or accumulated global registry.
export function processPipe(): Promise<ProcessPipe> {
  return new Promise((resolve, reject) => {
    const server = createServer({ pauseOnConnect: true });
    server.maxConnections = 1;
    let reader: Socket | undefined;
    let writer: Socket | number | undefined;
    let settled = false;
    let connected = false;
    const closeWriter = (): void => {
      if (typeof writer === "number") {
        closeSync(writer);
      } else {
        writer?.destroy();
      }
      writer = undefined;
    };
    const failed = (error: Error): void => {
      if (settled) {
        return;
      }
      settled = true;
      reader?.destroy();
      closeWriter();
      if (server.listening) {
        server.close();
      }
      reject(error);
    };
    const ready = (): void => {
      if (!settled && reader && writer !== undefined && connected) {
        settled = true;
        server.close();
        // The reader stays paused until its owner installs the output consumer.
        resolve({ reader, writer, closeWriter });
      }
    };
    server.once("error", failed);
    server.once("connection", (socket) => {
      if (settled) {
        socket.destroy();
        return;
      }
      reader = socket;
      ready();
    });
    const listening = (): void => {
      try {
        const address = server.address();
        if (address === null) {
          failed(new Error("merged child pipe has no listening address"));
          return;
        }
        if (typeof address === "string") {
          // Windows child stdio needs a synchronous pipe handle. A net.Socket
          // client would retain FILE_FLAG_OVERLAPPED; an ordinary existing-file
          // open gives the child standard blocking write semantics.
          writer = openSync(address, "r+");
          connected = true;
          ready();
          return;
        }
        const socket = createConnection({ host: "127.0.0.1", port: address.port });
        writer = socket;
        socket.setNoDelay(true);
        socket.once("error", failed);
        socket.once("connect", () => {
          connected = true;
          ready();
        });
      } catch (error) {
        failed(error instanceof Error ? error : new Error(String(error)));
      }
    };
    if (process.platform === "win32") {
      server.listen(`\\\\.\\pipe\\hd-stdio-${randomUUID()}`, listening);
    } else {
      server.listen({ host: "127.0.0.1", port: 0 }, listening);
    }
  });
}
