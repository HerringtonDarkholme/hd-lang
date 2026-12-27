// The Node host's file providers, `hd:FsRead` and `hd:FsWrite` (std.fs),
// with the handles they return: a `File` with selected access and a
// `FileWriter` opened to write. A regular file is read and written on the
// program thread; a special file's calls go to the file worker (fs.ts).
// `node.ts` installs them.
import { OwnedReply, pendingOperation } from "./core.ts";
import { METHODS, Path } from "./gen/abi.ts";
import {
  beforeDotDot,
  controlOpen,
  entryKind,
  metadataOpen,
  fileOperation,
  fileOperations,
  fsErr,
  openOptionsError,
  readOpen,
  readOpenAt,
  resolvePath,
  resolveTarget,
  temporaryRoot,
  writeAll,
  writeOpen,
} from "./node-files.ts";
import { ioError } from "./node-io.ts";
import { Err, Ok } from "./wire.ts";

import type { FileControl, FileTimesInput } from "./node-files.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;

type FileAccess = { readable: boolean; writable: boolean; append: boolean };
type OpenFile = ({ fd: number } | { special: number }) &
  FileAccess & { at: bigint; path: string; kind?: string };

const { closeSync, fstatSync, statSync } = process.getBuiltinModule("node:fs");
const { resolve, sep } = process.getBuiltinModule("node:path");

// The open files of every host that this thread made. A thread that runs a
// program gives descriptors away (stdio-sources.ts), so it starts without
// Node's own close at its end (`trackUnmanagedFds`): that closes a number that
// it gave away, which may be another thread's file or event queue by then.
// These are what it still has. A thread that is stopped for its time limit
// runs no `exit`, so its files stay open until the process ends.
// cost: one close per open file, once a thread.
const tables: Map<number, { fd: number } | { special: number }>[] = [];

function closeAtExit(table: Map<number, { fd: number } | { special: number }>): void {
  if (tables.length === 0) {
    process.once("exit", () => {
      for (const open of tables.flatMap((files) => [...files.values()])) {
        if ("fd" in open) {
          closeSync(open.fd);
        }
      }
    });
  }
  tables.push(table);
}

// The same refusal spelling as hd_run::refused_path. Resolving cwd first
// avoids mistaking a link in the working directory itself for a change in
// the requested relative path. Path hints use std.path's / separators.
function refusedPath(path: string, follow = true, cwd = process.cwd()): string {
  const base = resolvePath(cwd);
  const target = resolveTarget(path, cwd, follow);
  if (target === resolve(base, path)) {
    return path;
  }
  if (target === base) {
    return ".";
  }
  const prefix = base.endsWith(sep) ? base : base + sep;
  return (target.startsWith(prefix) ? target.slice(prefix.length) : target).split(sep).join("/");
}

// Only methods that open a path can wait for a special-file peer. A
// missing or uninspectable path stays inline and reports its ordinary error.
// `open` or `create` of a special file leaves its descriptor with the
// helper child that opened it (fs.ts), which makes the file's reads or
// writes.
const fileOpening = new Set([
  "open",
  "open_options",
  "create",
  "read_bytes",
  "read_text",
  "write_bytes",
  "write_text",
  "append_text",
  "append_bytes",
  "copy",
]);
// What a file-opening call finds at `path`: "special" for a FIFO, device
// or socket, whose call is offloaded; a regular file's size, so a read
// makes no second stat (#1901); or null (missing, a directory, a stat
// error), which the operation itself reports.
const fileKind = (path: string): "special" | number | null => {
  if (process.platform === "win32") {
    // Inspecting a Windows pipe can itself open/wait on it. Native uses
    // these same device namespace spellings without touching the device.
    const normalized = path.replaceAll("/", "\\").toLowerCase();
    if (
      normalized.startsWith("\\\\.\\") ||
      normalized.startsWith("\\\\?\\pipe\\") ||
      normalized.startsWith("\\\\?\\globalroot\\device\\") ||
      /^\\\\(?:\?\\unc\\)?[^\\]+\\pipe\\/.test(normalized)
    ) {
      return "special";
    }
  }
  let st;
  try {
    st = statSync(path);
  } catch {
    return null;
  }
  if (st.isFile()) {
    return st.size;
  }
  return st.isDirectory() ? null : "special";
};

// Match the existing ready-result boundary: successful encoding transfers the
// path; a reply that throws still owns this fresh private directory.
function directoryReply(name: string, result: Dynamic): Dynamic {
  if (name !== "create_temp_dir" || result.ok !== true) {
    return result;
  }
  const path = result.value;
  return new OwnedReply(result, () => {
    try {
      fileOperation("hd:FsWrite", "remove_temp_dir", [path]);
    } catch {
      /* failed delivery cleanup is best effort */
    }
  });
}

// A special-file call the file worker started (fs.ts): pending until the
// worker has its result. `.finish` takes the result from the worker, since
// a dispose after the poll makes a read's `Closed`
// (std-io.read.pending-closed), and `deliver` makes it the program's.
const waitFile = (
  fsClient: Dynamic,
  { ok: operation }: { ok: number },
  deliver: (result: Dynamic) => Dynamic = (result) => result,
): Dynamic => {
  let result: Dynamic = null;
  const poll = () => {
    const outcome = fsClient.call({ op: "wait_poll", operation });
    if (outcome.pending) {
      return false;
    }
    result = outcome.result;
    return true;
  };
  return pendingOperation(
    poll,
    () => result,
    () => fsClient.cancel({ op: "wait_abort", operation }),
    () => deliver(fsClient.call({ op: "wait_finish", operation }).result),
    (ready) => fsClient.subscribe(operation, ready),
  );
};

// The methods that act on a link at the last name of a path, not on where it
// leads (std-fs.link.itself), or that make that name anew.
const ON_LINKS = new Set([
  "lstat",
  "read_link",
  "remove",
  "remove_file",
  "remove_dir",
  "remove_dir_all",
  "remove_temp_dir",
  "create_dir",
  "rename",
  "hard_link",
  "symlink",
]);

// Options are checked against each capability they request before any path I/O.
function optionGrants(path: string, options: Dynamic): [string, string][] {
  const checks: [string, string][] = [];
  if (options.read_access) {
    checks.push(["FsRead", path]);
  }
  if (
    options.write_access ||
    options.append_access ||
    options.create_file ||
    options.create_new_file ||
    options.truncate_file
  ) {
    checks.push(["FsWrite", path]);
  }
  return checks;
}

// `hd:FsRead` and `hd:FsWrite`: the file providers (std.fs).
export function fsProviders({
  grant,
  flush,
  fsClient,
  stdioSources,
}: DynamicRecord): DynamicRecord {
  // An open file's handle is a number never issued twice, not its
  // descriptor, so an alias of a disposed file is `Closed` even once the
  // OS reuses the descriptor (std-fs.open.dispose-access). A regular file's
  // descriptor is this thread's; a special file is the file worker's
  // number for it.
  const files = new Map<number, OpenFile>();
  closeAtExit(files);
  stdioSources?.register(0, {
    has: (id: number) => files.has(id),
    take: (id: number) => {
      const file = files.get(id)!;
      if ("special" in file) {
        files.delete(id);
        return { tag: "SpecialFile", file: file.special };
      }
      files.delete(id);
      // Reads and writes here are positioned, so the descriptor's OS cursor
      // never moved: a child can inherit it directly only from offset 0 or
      // in append mode. Otherwise the router relays from the logical cursor.
      if (file.kind === "File" && file.at !== 0n && !file.append) {
        if (file.at > BigInt(Number.MAX_SAFE_INTEGER)) {
          throw new Error("cannot route a file positioned past 2^53 bytes");
        }
        return { tag: "Positioned", fd: file.fd, at: Number(file.at) };
      }
      return { tag: "Descriptor", fd: file.fd };
    },
  });

  let nextFile = 1;
  const issue = (
    file: { fd: number } | { special: number },
    access: FileAccess = { readable: true, writable: false, append: false },
    path = "",
  ): Dynamic => {
    let kind: string | undefined;
    if ("fd" in file) {
      // Successful classification is immutable for the open inode. An
      // initial stat error is retried at seek time rather than cached.
      try {
        kind = entryKind(fstatSync(file.fd, { bigint: true }));
      } catch {
        /* retry on seek */
      }
    }
    files.set(nextFile, { ...file, ...access, path, at: 0n, kind });
    return Ok(nextFile++);
  };
  // A special file's handle is issued when the program takes its open.
  const openedSpecial = (opened: Dynamic, path: string): Dynamic =>
    opened.ok ? issue({ special: opened.value }, undefined, path) : opened;
  // A file open for writing: `create`'s descriptor, which
  // `FileWriter.dispose` closes. Its numbers come from the same counter as
  // a read file's, so neither trait's call ever reaches the other's file.
  const writers = new Map<number, { fd: number } | { special: number }>();
  closeAtExit(writers);
  const issueWriter = (file: { fd: number } | { special: number }): Dynamic => {
    writers.set(nextFile, file);
    return Ok(nextFile++);
  };
  const createdSpecial = (opened: Dynamic): Dynamic =>
    opened.ok ? issueWriter({ special: opened.value }) : opened;
  // The error of a call that the grants of `checks` do not all cover. It names
  // where the path leads when that is not covered, else the link itself.
  // `symlink` leads nowhere: its link is all that it names.
  const refusal = (name: string, args: Dynamic[], checks: [string, string][]): Dynamic => {
    const onLink = name === "open_options" ? args[1].create_new_file : ON_LINKS.has(name);
    const refused = checks.find(([key, path]) => !grant.coversPath(key, path, undefined, !onLink));
    if (refused === undefined) {
      return undefined;
    }
    const leads = name !== "symlink" && !grant.coversPath(refused[0], refused[1]);
    return fsErr(refusedPath(refused[1], leads), "NotGranted");
  };
  // The methods `ops` of `module`, each `run` once the grant covers every
  // path it names, its `Path` arguments (its resource, gen/abi.ts). A
  // special-file call is offloaded after these checks. Output is flushed
  // first (std-console.host.visible-text-sync). A method that
  // creates its directories keeps the OS's own rule for a `..` after a
  // missing name, as the Rust host's `create` does.
  const fsOps = (module: string, ops: DynamicRecord): DynamicRecord =>
    Object.fromEntries(
      Object.entries(ops).map(([name, op]) => {
        const message = (METHODS as DynamicRecord)[module][name];
        const { create = false } = typeof op === "function" ? {} : (op as DynamicRecord);
        const provider = (...args: Dynamic[]) => {
          // A symlink's grant covers its link, never its target
          // (std-fs.write.symlink).
          let ps: Dynamic[];
          if (name === "create_temp_dir") {
            ps = [temporaryRoot()];
          } else if (name === "symlink") {
            ps = [args[1]];
          } else {
            ps = args.filter((_, i) => message.resource === "path" && message.params[i] === Path);
          }
          const checks: [string, string][] =
            name === "open_options"
              ? optionGrants(args[0], args[1])
              : ps.map((item, i) => [
                  name === "copy" && i === 0 ? "FsRead" : module.slice("hd:".length),
                  item,
                ]);
          const refused = refusal(name, args, checks);
          if (refused !== undefined) {
            return refused;
          }
          if (name === "open_options") {
            const invalid = openOptionsError(args[1]);
            if (invalid !== null) {
              return Err({ tag: "Other", message: invalid });
            }
          }
          for (const path of create ? [] : ps) {
            const missing = beforeDotDot(path);
            if (missing !== undefined) {
              return fsErr(path, missing);
            }
          }
          flush();
          // cost: one stat per path a file-opening call names.
          const kinds = fileOpening.has(name) ? ps.map(fileKind) : [];
          if (kinds.includes("special")) {
            const started = fsClient.call({ op: "wait_start", module, name, args });
            const issued =
              name === "open_options"
                ? (result: Dynamic) =>
                    result.ok
                      ? issue(
                          { special: result.value },
                          {
                            readable: args[1].read_access,
                            writable: args[1].write_access || args[1].append_access,
                            append: args[1].append_access,
                          },
                          args[0],
                        )
                      : result
                : {
                    open: (result: Dynamic) => openedSpecial(result, args[0]),
                    create: createdSpecial,
                  }[name];
            return waitFile(fsClient, started, issued);
          }
          if (module === "hd:FsRead" && typeof kinds[0] === "number") {
            return fileOperation(module, name, [...args, kinds[0]]);
          }
          const result = fileOperation(module, name, args) as Dynamic;
          return directoryReply(name, result);
        };
        return [name, provider];
      }),
    );
  const providers = Object.fromEntries(
    Object.entries(fileOperations).map(([module, ops]) => [module, fsOps(module, ops)]),
  );
  const reads = providers["hd:FsRead"];
  const writes = providers["hd:FsWrite"];
  return {
    ...providers,
    "hd:FsWrite": {
      ...writes,
      open_options: (path: string, options: Dynamic) => {
        const opened = writes.open_options(path, options);
        return opened.ok === true && typeof opened.value === "number"
          ? issue(
              { fd: opened.value },
              {
                readable: options.read_access,
                writable: options.write_access || options.append_access,
                append: options.append_access,
              },
              path,
            )
          : opened;
      },
      ...writerMethods(writes, writers, issueWriter, { flush, fsClient }),
    },
    "hd:FsRead": {
      ...reads,
      // std-fs.read.canonicalize: the grant covers the real path too, so a
      // link that moved out after the check is `NotGranted`.
      canonicalize: (path: string) => {
        const real = reads.canonicalize(path);
        return real.ok === true && !grant.coversPath("FsRead", real.value)
          ? fsErr(refusedPath(path), "NotGranted")
          : real;
      },
      // A regular file opens inline; a special file's open is pending in
      // the file worker, and `openedSpecial` issues its handle.
      open: (path: string) => {
        const opened = reads.open(path);
        return opened.ok === true ? issue({ fd: opened.value }, undefined, path) : opened;
      },
      ...fileMethods(files, { flush, fsClient }),
    },
  };
}

// File handles share one registry and logical cursor; constructing the methods
// does constant work once per provider, with one lookup per call.
function fileMethods(
  files: Map<number, OpenFile>,
  { flush, fsClient }: DynamicRecord,
): DynamicRecord {
  const control = (
    file: number,
    method: FileControl,
    length = 0n,
    times?: FileTimesInput,
  ): Dynamic => {
    flush();
    const open = files.get(file);
    if (open === undefined) {
      return Err({ tag: "Closed" });
    }
    if (!open.writable) {
      return Err({ tag: "Other", message: "file was not opened for writing" });
    }
    if ("special" in open) {
      const started = fsClient.call({
        op: "file_control_start",
        file: open.special,
        method,
        length,
        times,
      });
      return waitFile(fsClient, started);
    }
    return controlOpen(open.fd, method, length, times);
  };

  return {
    "File.host_handle": (file: number) => BigInt(file),
    "File.read": (file: number, max: number) => {
      flush();
      const open = files.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if (!open.readable) {
        return Err({ tag: "Other", message: "file was not opened for reading" });
      }
      if ("special" in open) {
        // std-fs.open.special-file: the read waits off this thread.
        const started = fsClient.call({ op: "read_start", file: open.special, max });
        return waitFile(fsClient, started);
      }
      try {
        return Ok(readOpen(open.fd, max, open));
      } catch (error) {
        return Err(ioError(error, `read: ${(error as Error).message}`));
      }
    },
    // std-fs.open.read-at: at most `max` bytes from `offset` with
    // positioned reads, so the file's position stays. A special file
    // has no offsets; its error comes back at once.
    "File.read_at": (file: number, offset: Dynamic, max: number) => {
      flush();
      const open = files.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if (!open.readable) {
        return Err({ tag: "Other", message: "file was not opened for reading" });
      }
      if ("special" in open) {
        return Err({ tag: "Other", message: "read_at: not a regular file" });
      }
      try {
        return Ok(readOpenAt(open.fd, BigInt.asUintN(64, BigInt(offset)), max));
      } catch (error) {
        return Err(ioError(error, `read_at: ${(error as Error).message}`));
      }
    },
    "File.size": (file: number) => {
      const open = files.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if ("special" in open) {
        return Err({ tag: "Other", message: "size: not a regular file" });
      }
      try {
        return Ok(fstatSync(open.fd, { bigint: true }).size);
      } catch (error) {
        return Err(ioError(error, `size: ${(error as Error).message}`));
      }
    },
    "File.write": (file: number, bytes: Uint8Array) => {
      flush();
      const open = files.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if (!open.writable) {
        return Err({ tag: "Other", message: "file was not opened for writing" });
      }
      if ("special" in open) {
        const started = fsClient.call({ op: "write_start", file: open.special, bytes });
        return waitFile(fsClient, started);
      }
      try {
        writeOpen(open.fd, bytes, open);
        return Ok(undefined);
      } catch (error) {
        return Err(ioError(error, `write: ${(error as Error).message}`));
      }
    },
    "File.seek": (file: number, from: Dynamic) => {
      flush();
      const open = files.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if ("special" in open) {
        return waitFile(
          fsClient,
          fsClient.call({
            op: "file_metadata_start",
            file: open.special,
            path: open.path,
          }),
          (metadata: Dynamic) =>
            metadata.ok
              ? Err({
                  tag: "Other",
                  message: `seek requires a regular File, got ${metadata.value.kind.tag}`,
                })
              : metadata,
        );
      }
      try {
        if (open.kind === undefined) {
          open.kind = entryKind(fstatSync(open.fd, { bigint: true }));
        }
        const kind = open.kind;
        if (kind !== "File") {
          return Err({ tag: "Other", message: `seek requires a regular File, got ${kind}` });
        }
        let target: bigint;
        switch (from.tag) {
          case "Start":
            target = BigInt(from.position);
            break;
          case "End":
            target = fstatSync(open.fd, { bigint: true }).size + BigInt(from.offset);
            break;
          case "Current":
            target = open.at + BigInt(from.offset);
            break;
          default:
            throw new TypeError("invalid seek origin");
        }
        // OS file offsets are signed 64-bit; reject without losing bits.
        if (target < 0n || BigInt.asIntN(64, target) !== target) {
          throw new RangeError("seek position is outside the host file offset range");
        }
        open.at = target;
        return Ok(target);
      } catch (error) {
        return Err(ioError(error, `seek: ${(error as Error).message}`));
      }
    },
    "File.metadata": (file: number) => {
      const open = files.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if ("special" in open) {
        return waitFile(
          fsClient,
          fsClient.call({
            op: "file_metadata_start",
            file: open.special,
            path: open.path,
          }),
        );
      }
      return metadataOpen(open.fd, open.path);
    },
    "File.set_times": (file: number, times: FileTimesInput) =>
      control(file, "set_times", 0n, times),
    "File.set_len": (file: number, length: bigint) =>
      control(file, "set_len", BigInt.asUintN(64, length)),
    "File.sync_all": (file: number) => control(file, "sync_all"),
    "File.sync_data": (file: number) => control(file, "sync_data"),
    "File.flush": (file: number) => (files.has(file) ? Ok(undefined) : Err({ tag: "Closed" })),
    // `dispose!` closes an open file; disposing a closed one does
    // nothing. A special file's pending reads answer `Closed`.
    "File.dispose": (file: number) => {
      const open = files.get(file);
      if (open === undefined) {
        return;
      }
      files.delete(file);
      if ("special" in open) {
        // A release, so it runs past the run's deadline too.
        fsClient.cancel({ op: "file_dispose", file: open.special });
      } else {
        closeSync(open.fd);
      }
    },
  };
}

// `create` and the `FileWriter` methods (std-fs.create.decl): a regular
// file is written inline, one `writeSync` loop per chunk; a special
// file's chunk goes to the helper child that holds it, as its reads do.
// cost: one host call per chunk, and `writeSync` calls for its bytes.
function writerMethods(
  writes: DynamicRecord,
  writers: Map<number, { fd: number } | { special: number }>,
  issueWriter: (file: { fd: number } | { special: number }) => Dynamic,
  { flush, fsClient }: DynamicRecord,
): DynamicRecord {
  return {
    // A regular file opens inline; a special file's open is pending in
    // the file worker, and its handle is issued when the program takes it.
    create: (path: string) => {
      const opened = writes.create(path);
      return opened.ok === true && typeof opened.value === "number"
        ? issueWriter({ fd: opened.value })
        : opened;
    },
    "FileWriter.write": (file: number, bytes: Uint8Array) => {
      flush();
      const open = writers.get(file);
      if (open === undefined) {
        return Err({ tag: "Closed" });
      }
      if ("special" in open) {
        const started = fsClient.call({ op: "write_start", file: open.special, bytes });
        return waitFile(fsClient, started);
      }
      try {
        writeAll(open.fd, bytes);
        return Ok(undefined);
      } catch (error) {
        return Err(ioError(error, `write: ${(error as Error).message}`));
      }
    },
    // A write returns once the OS has its bytes, so there is nothing to
    // flush, as for Rust's `File`.
    "FileWriter.flush": (file: number) =>
      writers.has(file) ? Ok(undefined) : Err({ tag: "Closed" }),
    "FileWriter.dispose": (file: number) => {
      const open = writers.get(file);
      if (open === undefined) {
        return;
      }
      writers.delete(file);
      if ("special" in open) {
        fsClient.cancel({ op: "file_dispose", file: open.special });
      } else {
        closeSync(open.fd);
      }
    },
  };
}
