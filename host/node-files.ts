// Node-specific path, host-name and file-operation helpers. This module is
// deliberately below `node.ts`: capability workers import it without
// evaluating the host that starts those workers.
import { pointNanos, timePoint } from "./time.ts";
import type { TimePoint } from "./time.ts";
import { FsError, METHODS, Path } from "./gen/abi.ts";
import { ioError } from "./node-io.ts";
import { Err, Ok, variant } from "./wire.ts";
import type { Result, TaggedValue } from "./wire.ts";
import type { BigIntStats } from "node:fs";

const {
  appendFileSync,
  chmodSync,
  closeSync,
  copyFileSync,
  constants,
  existsSync,
  fstatSync,
  ftruncateSync,
  futimesSync,
  fsyncSync,
  fdatasyncSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  readSync,
  realpathSync,
  renameSync,
  rmdirSync,
  rmSync,
  statSync,
  symlinkSync,
  linkSync,
  unlinkSync,
  writeFileSync,
  writeSync,
} = process.getBuiltinModule("node:fs");
const { basename, dirname, isAbsolute, join, parse, resolve, sep } =
  process.getBuiltinModule("node:path");

export const pathSeparator = sep;
const { tmpdir } = process.getBuiltinModule("node:os");
export const temporaryRoot = (): string => resolvePath(tmpdir());

// Python TemporaryDirectory restores access before walking an owned tree. Keep
// the traversal iterative.
// cost: O(entries + total path bytes), O(entries) stored names and O(depth) frames.
export function removeTemporaryDirectory(path: string): void {
  type Frame = { path: string; names: string[]; next: number };
  const enter = (path: string): Frame | undefined => {
    let info;
    try {
      info = lstatSync(path);
    } catch (error) {
      if (errorLike(error).code === "ENOENT") {
        return;
      }
      throw error;
    }
    if (info.isSymbolicLink()) {
      rmSync(path, { force: true });
      return;
    }
    if (!info.isDirectory()) {
      const error = new Error("temporary path is not a directory");
      Object.assign(error, { code: "ENOTDIR", path });
      throw error;
    }
    if ((info.mode & 0o700) !== 0o700) {
      chmodSync(path, info.mode | 0o700);
    }
    return { path, names: readdirSync(path), next: 0 };
  };
  const first = enter(path);
  if (!first) {
    return;
  }
  const stack = [first];
  while (stack.length) {
    const frame = stack[stack.length - 1];
    if (frame.next === frame.names.length) {
      rmdirSync(frame.path);
      stack.pop();
      continue;
    }
    const child = join(frame.path, frame.names[frame.next++]);
    const info = lstatSync(child);
    if (info.isDirectory() && !info.isSymbolicLink()) {
      const next = enter(child);
      if (next) {
        stack.push(next);
      }
    } else {
      // Windows prevents unlinking read-only files; POSIX needs only the
      // parent's write/search permission. Never chmod a symbolic link.
      if (process.platform === "win32" && !info.isSymbolicLink() && !(info.mode & 0o200)) {
        chmodSync(child, info.mode | 0o200);
      }
      rmSync(child, { force: true });
    }
  }
}

// A path resolved as the OS resolves it, so no path escapes a granted
// directory (cli.cap.scope.path.resolved); `hd_run::resolve_path` on the
// Rust side. The longest existing prefix goes to the OS, then each further
// name follows a symbolic link there (even one whose target does not
// exist) before the `..` after it, as a write or `create_dir_all` would. A
// name that does not exist is kept as it is, and a `..` after it removes
// it. Windows resolves every `..` by its text before it follows any link,
// so there the path is made lexical first. A relative path is from `cwd`.
// `realpathSync.native`, like Rust's canonicalize, asks the OS, so on Windows
// both expand 8.3 short names (RUNNER~1) and agree on the drive letter case.
export function resolvePath(path: string, cwd = process.cwd(), links = 0): string {
  let full: string;
  if (sep === "\\") {
    full = resolve(cwd, path);
  } else {
    full = isAbsolute(path) ? path : `${cwd}/${path}`;
  }
  const { root } = parse(full);
  const parts = full
    .slice(root.length)
    .split(sep)
    .filter((part) => part !== "" && part !== ".");
  let start = parts.length;
  let out: string | null = realOf(root + parts.join(sep));
  if (out === null) {
    // The longest prefix the OS resolves, by binary search (#1901): a
    // prefix resolves only when every shorter one does, since the OS walks
    // each name's directory before the name. Invariant: prefix `start`
    // resolves (to `found`, or is the root), prefix `end` does not.
    // cost: O(log n) realpath calls, each O(n), for n names.
    let end = parts.length;
    let found: string | null = null;
    start = 0;
    while (end - start > 1) {
      const mid = (start + end) >>> 1;
      const real = realOf(root + parts.slice(0, mid).join(sep));
      if (real === null) {
        end = mid;
      } else {
        [start, found] = [mid, real];
      }
    }
    out = found ?? realOf(root) ?? root;
  }
  // How many names at the end of `out` do not exist.
  let missing = 0;
  for (const name of parts.slice(start)) {
    if (name === "..") {
      out = dirname(out);
      missing = Math.max(0, missing - 1);
      continue;
    }
    const next = join(out, name);
    const resolved = missing === 0 ? linkStep(next, links) : null;
    if (resolved === null) {
      missing += 1;
    }
    out = resolved ?? next;
  }
  return out;
}

// Where an operation on `path` acts: where a link at the last name leads, or
// that link itself when the operation does not `follow` it
// (cli.cap.scope.path.resolved). A relative path is from `cwd`.
export function resolveTarget(path: string, cwd = process.cwd(), follow = true): string {
  // Windows resolves every `..` by its text first, so the last name is that of
  // the lexical path.
  const own = follow || sep !== "\\" ? path : resolve(cwd, path);
  const name = basename(own);
  return follow || name === "" || name === "." || name === ".."
    ? resolvePath(path, cwd)
    : join(resolvePath(dirname(own), cwd), name);
}

// How many symbolic links one resolution follows before it stops, as the
// OS does with `ELOOP`; the access then fails on its own.
const MAX_LINKS = 40;

// `path` resolved by the OS, or `null` when it does not exist.
function realOf(path: string): string | null {
  try {
    return realpathSync.native(path);
  } catch {
    return null;
  }
}

// `path`, whose parent is resolved, resolved by the OS, or through the
// symbolic link it names when the link's target does not exist; `null`
// when no such file or link exists.
function linkStep(path: string, links: number): string | null {
  const real = realOf(path);
  if (real !== null || links >= MAX_LINKS) {
    return real;
  }
  let target;
  try {
    target = readlinkSync(path);
  } catch {
    return null;
  }
  return resolvePath(target, dirname(path), links + 1);
}

// Whether `host` is a name or an IP address
// (std-net.error.invalid-address).
export function validHost(host: string): boolean {
  const name =
    /^(?=.{1,253}$)[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?)*\.?$/;
  return process.getBuiltinModule("node:net").isIP(host) !== 0 || name.test(host);
}

export interface FileOpenOptions {
  read_access: boolean;
  write_access: boolean;
  append_access: boolean;
  truncate_file: boolean;
  create_file: boolean;
  create_new_file: boolean;
}

// Rust OpenOptions::get_access_mode/get_creation_mode, before touching a path.
export function openOptionsError(options: FileOpenOptions): string | null {
  const writable = options.write_access || options.append_access;
  if (!options.read_access && !writable) {
    return "OpenOptions requires read, write or append access";
  }
  if (!writable && (options.create_file || options.create_new_file || options.truncate_file)) {
    return "creating or truncating requires write or append access";
  }
  if (options.append_access && options.truncate_file && !options.create_new_file) {
    return "append and truncate require create_new";
  }
  return null;
}

function openConfigured(path: string, options: FileOpenOptions): number {
  const invalid = openOptionsError(options);
  if (invalid !== null) {
    throw new Error(invalid);
  }
  const writable = options.write_access || options.append_access;
  let flags = constants.O_WRONLY;
  if (options.read_access) {
    flags = writable ? constants.O_RDWR : constants.O_RDONLY;
  }
  if (options.append_access) {
    flags |= constants.O_APPEND;
  }
  if (options.create_new_file) {
    flags |= constants.O_CREAT | constants.O_EXCL;
  } else {
    if (options.create_file) {
      flags |= constants.O_CREAT;
    }
    if (options.truncate_file) {
      flags |= constants.O_TRUNC;
    }
  }
  return opening(path, () => openSync(path, flags));
}

// The `FsError` variant of a failed file operation's error code.
const FS_CODES = {
  ENOENT: "NotFound",
  EACCES: "PermissionDenied",
  EPERM: "PermissionDenied",
  EEXIST: "AlreadyExists",
  ENOTDIR: "NotADirectory",
  EISDIR: "IsADirectory",
} as const;

type FsTag = (typeof FS_CODES)[keyof typeof FS_CODES] | "InvalidUtf8" | "NotGranted";
interface ErrorLike {
  code?: string;
  message?: unknown;
}

const errorLike = (error: unknown): ErrorLike =>
  typeof error === "object" && error !== null ? (error as ErrorLike) : {};

// `.Err(FsError)` of the variant `tag` for a file operation on `path`.
export const fsErr = (path: string, tag: FsTag): Result<never, TaggedValue> =>
  Err(variant(FsError, tag, path));
const fsFail = (path: string, error: unknown): Result<never, TaggedValue> => {
  const detail = errorLike(error);
  const tag = FS_CODES[detail.code as keyof typeof FS_CODES];
  return tag === undefined
    ? Err({ tag: "Other", message: String(detail.message ?? error) })
    : fsErr(path, tag);
};

const belowFile = (path: string): boolean => {
  for (let up = dirname(path); ; up = dirname(up)) {
    try {
      return !statSync(up).isDirectory();
    } catch {
      if (dirname(up) === up) {
        return false;
      }
    }
  }
};

// Windows reports a path below a file as ENOENT, or as ENOTDIR on some
// libuv paths, so the code is not stable there. A failed open whose nearest
// existing ancestor is not a directory is `NotADirectory`
// (std-fs.memory.error.not-directory); a missing ancestor chain stays
// `NotFound`. The Rust host's `below_a_file` walks the same way.
const opening = <Value>(path: string, open: () => Value): Value => {
  try {
    return open();
  } catch (error) {
    const detail = errorLike(error);
    if ((detail.code === "ENOENT" || detail.code === "ENOTDIR") && belowFile(path)) {
      throw Object.assign(error as object, { code: "ENOTDIR" });
    }
    throw error;
  }
};

// The `FsError` variant for `path` when a name before one of its `..` is
// not an existing directory, as in `data/missing/../a.txt`: NotFound, or
// NotADirectory for a file; `undefined` otherwise. Unix fails such a path
// itself, but Windows resolves `..` as text and skips the missing name, so
// the host checks it on every OS (cli.engine.same-behavior, #277). The
// prefix is joined by hand: `path.join` would resolve the `..` away.
export const beforeDotDot = (path: string): "NotFound" | "NotADirectory" | undefined => {
  const parts = path.split(/[\\/]/);
  let prefix = parts[0];
  for (const part of parts.slice(1)) {
    if (part === ".." && prefix !== "" && prefix !== ".") {
      let st;
      try {
        st = statSync(prefix);
      } catch {
        return "NotFound";
      }
      if (!st.isDirectory()) {
        return "NotADirectory";
      }
    }
    prefix = `${prefix}/${part}`;
  }
  return undefined;
};

// One decoder for every `read_text!` (#1901): a fatal decoder throws on
// invalid UTF-8, and `decode` without `stream` keeps no state between calls.
// A byte order mark is text like any other (`ignoreBOM` keeps it).
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

// `left` before `right` in the byte order of their UTF-8 encodings, without
// encoding them (#1901). UTF-8 orders as code points; UTF-16 code units
// order the same except that a surrogate (a code point from U+10000) must
// sort after U+E000..U+FFFF, so where both differing units are at or past
// U+D800 they are moved: U+E000..U+FFFF down by 0x800, surrogates up by
// 0x2000. This is ICU's code point order fix-up (`u_strCompare`).
// cost: O(the common prefix), no allocation.
export const byteOrder = (left: string, right: string): number => {
  const shorter = Math.min(left.length, right.length);
  for (let i = 0; i < shorter; i++) {
    let mine = left.charCodeAt(i);
    let theirs = right.charCodeAt(i);
    if (mine !== theirs) {
      if (mine >= 0xd800 && theirs >= 0xd800) {
        mine += mine >= 0xe000 ? -0x800 : 0x2000;
        theirs += theirs >= 0xe000 ? -0x800 : 0x2000;
      }
      return mine - theirs;
    }
  }
  return left.length - right.length;
};

// Preserve metadata’s established signed millisecond resolution. The
// normalized record shares Clock’s shape, while Clock keeps full precision.
// Unavailable or unrepresentable metadata stays absent. Cost: O(1).
const timestamp = (nanos: bigint | undefined): TimePoint | null => {
  if (typeof nanos !== "bigint") {
    return null;
  }
  try {
    return timePoint((nanos / 1_000_000n) * 1_000_000n);
  } catch (error) {
    if (error instanceof RangeError) {
      return null;
    }
    throw error;
  }
};

// libuv reports a native birth time on these platforms. Its fallback on
// other platforms can be ctime or epoch, and Linux statx's availability
// bit is not exposed by Node. Ambiguous values stay unknown, never ctime.
const nativeBirthtime = ["win32", "darwin", "freebsd", "netbsd"].includes(process.platform);
const creationTime = (st: BigIntStats): TimePoint | null => {
  if (!nativeBirthtime && (st.birthtimeNs === 0n || st.birthtimeNs === st.ctimeNs)) {
    return null;
  }
  return timestamp(st.birthtimeNs);
};

export const entryKind = (st: BigIntStats): string => {
  let kind = "Other";
  if (st.isFile()) {
    kind = "File";
  } else if (st.isSymbolicLink()) {
    kind = "Symlink";
  } else if (st.isDirectory()) {
    kind = "Directory";
  } else if (st.isFIFO()) {
    kind = "Fifo";
  } else if (st.isSocket()) {
    kind = "Socket";
  } else if (st.isBlockDevice()) {
    kind = "BlockDevice";
  } else if (st.isCharacterDevice()) {
    kind = "CharDevice";
  }
  return kind;
};

// An Entry's change time is ctime, never birthtime.
export const entry = (path: string, st: BigIntStats, name = basename(path)) => {
  const kind = entryKind(st);
  return {
    path,
    kind: { tag: kind },
    size: kind === "Directory" ? 0n : st.size,
    modified: timestamp(st.mtimeNs),
    accessed: timestamp(st.atimeNs),
    created: creationTime(st),
    readonly: (st.mode & 0o222n) === 0n,
    mode: modeBits(st, kind === "Directory"),
    name,
    changed: process.platform === "win32" ? null : timestamp(st.ctimeNs),
    // Node exposes signed OS fields (notably macOS dev_t) as signed BigInts.
    // Match Rust MetadataExt's u64 casts without losing any identity bits.
    // Cost: two fixed-width conversions of this same metadata result.
    file_id: { volume: BigInt.asUintN(64, st.dev), index: BigInt.asUintN(64, st.ino) },
  };
};

// The permission bits (std-fs.entry.mode); on Windows the bits Go
// synthesizes from the read-only attribute, as the Rust host does:
// `0o444` or `0o666`, plus `0o111` on a directory.
const modeBits = (st: BigIntStats, directory: boolean): number => {
  if (process.platform === "win32") {
    return ((st.mode & 0o200n) === 0n ? 0o444 : 0o666) | (directory ? 0o111 : 0);
  }
  return Number(st.mode & 0o7777n);
};

// `stat` or `lstat` of `path` by `how`: its `Entry`, or `null` when
// nothing is there.
const statOf = (path: string, how: typeof statSync): Result<unknown, TaggedValue> => {
  let stats: BigIntStats;
  try {
    stats = how(path, { bigint: true });
  } catch (error) {
    const detail = errorLike(error);
    if (detail.code === "ENOENT" || detail.code === "ENOTDIR") {
      return Ok(null);
    }
    throw error;
  }
  return Ok(entry(path, stats));
};

// `path`'s bytes. `size` is a regular file's size from the stat the
// provider just made (#1901): the read then opens, reads and closes, and
// makes no second stat, as readFileSync's fstat would. Like readFileSync it
// reads `size` bytes, stops at the end of a file that shrank, and reads to
// the end when the size is 0, as a Linux /proc file reports. Without
// `size` (the special-file helper) it is readFileSync.
// Node reads at most 2 GiB - 1 bytes in one call (readFileSync's
// kIoMaxLength); past it readFileSync rejects from the stat with
// "File size (N) is greater than 2 GiB", reading nothing, which the
// wasmtime host matches (core_parity::filesystem_sparse_file_size_bound).
const IO_MAX_LENGTH = 2 ** 31 - 1;

const readBytes = (path: string, size?: number): Uint8Array => {
  if (size === undefined || size === 0 || size > IO_MAX_LENGTH) {
    return opening(path, () => readFileSync(path));
  }
  const fd = opening(path, () => openSync(path, "r"));
  try {
    const bytes = Buffer.allocUnsafeSlow(size);
    let filled = 0;
    // cost: one read call for a file that keeps its size.
    while (filled < size) {
      const read = readSync(fd, bytes, filled, size - filled, null);
      if (read === 0) {
        return bytes.subarray(0, filled);
      }
      filled += read;
    }
    return bytes;
  } finally {
    closeSync(fd);
  }
};

// The most bytes one `readSync` of an open file asks for; a read of more
// makes more calls, so a chunk is never allocated ahead of its bytes.
const READ_CHUNK = 65536;

// `File.read`: the next bytes of the open file `fd`, at most `max`,
// all that are left when fewer, as the Rust host reads a regular file.
// cost: one host call per chunk, ceil(n / READ_CHUNK) `readSync` calls,
// and O(n) memory for the n bytes read.
export interface FilePosition {
  at: bigint;
  append: boolean;
}

export const readOpen = (fd: number, max: number, position?: FilePosition): Uint8Array => {
  const parts: Buffer[] = [];
  let left = max;
  while (left > 0) {
    // No byte can exist beyond the largest signed OS offset. Clamp the
    // request before Node validates position + length, preserving EOF.
    const remaining = position ? 9_223_372_036_854_775_807n - position.at : BigInt(READ_CHUNK);
    if (remaining === 0n) {
      break;
    }
    const size = Math.min(left, READ_CHUNK, Number(remaining));
    const chunk = Buffer.allocUnsafe(size);
    const count = readSync(fd, chunk, 0, chunk.length, position?.at ?? null);
    if (count === 0) {
      break;
    }
    parts.push(chunk.subarray(0, count));
    left -= count;
    if (position) {
      position.at += BigInt(count);
    }
  }
  return parts.length === 1 ? parts[0]! : Buffer.concat(parts);
};

// `File.read_at`: at most `max` bytes of the open file `fd` from
// `offset`, fewer only at its end, with positioned reads that leave the
// file's position where it was (std-fs.open.read-at).
// cost: one host call, ceil(n / READ_CHUNK) `readSync` calls, and O(n)
// memory for the n bytes read.
export const readOpenAt = (fd: number, offset: bigint, max: number): Uint8Array => {
  const parts: Buffer[] = [];
  let left = max;
  let at = offset;
  while (left > 0) {
    const chunk = Buffer.allocUnsafe(Math.min(left, READ_CHUNK));
    const count = readSync(fd, chunk, 0, chunk.length, at);
    if (count === 0) {
      break;
    }
    parts.push(chunk.subarray(0, count));
    left -= count;
    at += BigInt(count);
  }
  return parts.length === 1 ? parts[0]! : Buffer.concat(parts);
};

// `File.read` of a special file `fd` (std-fs.open.special-file): one
// `readSync`, which waits for any bytes and returns those it has, at most
// `max` and at most READ_CHUNK, or none at the end (libuv retries an
// interrupted read). It runs on a thread of the helper child that holds
// the file (fs.ts), as the Rust host's `read_once` runs on its blocking
// pool. A short read is copied out, since posting a view would copy its
// whole buffer. cost: one system call and O(min(max, READ_CHUNK)) memory.
export const readSpecial = (fd: number, max: number): Result<Uint8Array, TaggedValue> => {
  const chunk = new Uint8Array(Math.min(max, READ_CHUNK));
  try {
    const count = readSync(fd, chunk, 0, chunk.length, null);
    return Ok(count === chunk.length ? chunk : chunk.slice(0, count));
  } catch (error) {
    // ConsoleInput's inherited-descriptor helper also retains its OS code.
    return Err({
      ...ioError(error, `read: ${(error as Error).message}`),
      errno: (error as NodeJS.ErrnoException).errno,
    });
  }
};

// `FileWriter.write`: every byte of `bytes` to the open file `fd`, as
// Rust's `write_all` writes them; a short `writeSync` writes the rest.
// cost: one `writeSync` per chunk the OS takes, and no copy.
export const writeAll = (fd: number, bytes: Uint8Array): void => {
  let written = 0;
  while (written < bytes.length) {
    written += writeSync(fd, bytes, written, bytes.length - written);
  }
};

// Positioned writes share one logical cursor with reads and seeks. Append
// descriptors retain the OS append flag; querying their end is necessary
// because Node exposes no lseek/current-position query.
export const writeOpen = (fd: number, bytes: Uint8Array, position: FilePosition): void => {
  let written = 0;
  while (written < bytes.length) {
    const at = Number(position.at);
    if (!position.append && BigInt(at) !== position.at) {
      throw new RangeError("file position cannot be represented by the Node filesystem API");
    }
    const count = writeSync(
      fd,
      bytes,
      written,
      bytes.length - written,
      position.append ? null : at,
    );
    if (count === 0) {
      throw new Error("write made no progress");
    }
    written += count;
    position.at = position.append
      ? fstatSync(fd, { bigint: true }).size
      : position.at + BigInt(count);
  }
};

export const metadataOpen = (fd: number, path: string) => {
  try {
    return Ok(entry(path, fstatSync(fd, { bigint: true })));
  } catch (error) {
    return Err(ioError(error, `metadata: ${(error as Error).message}`));
  }
};

export interface FileTimesInput {
  accessed: TimePoint | null;
  modified: TimePoint | null;
}

// Validate the exact IEEE-754 value's whole-millisecond bucket. Fixed
// 64-bit decomposition; no magnitude-dependent loop or arbitrary limit.
const timeBits = new DataView(new ArrayBuffer(8));
function doubleMillis(seconds: number): bigint {
  if (seconds === 0) {
    return 0n;
  }
  timeBits.setFloat64(0, seconds);
  const raw = timeBits.getBigUint64(0);
  const mantissa = (raw & ((1n << 52n) - 1n)) | (1n << 52n);
  const shift = Number((raw >> 52n) & 2047n) - 1075;
  const scaled = mantissa * 1000n;
  const magnitude = shift >= 0 ? scaled << BigInt(shift) : scaled >> BigInt(-shift);
  return raw >> 63n ? -magnitude : magnitude;
}

export function fileTimeSeconds(millis: bigint): string {
  const nominal = Number(millis) / 1000;
  timeBits.setFloat64(0, nominal);
  // One representable step away from zero avoids truncating an exact
  // requested millisecond into the preceding bucket in libuv.
  if (nominal !== 0) {
    timeBits.setBigUint64(0, timeBits.getBigUint64(0) + 1n);
  }
  const seconds = timeBits.getFloat64(0);
  if (!Number.isFinite(seconds) || doubleMillis(seconds) !== millis) {
    throw new RangeError("timestamp cannot be represented by the Node filesystem API");
  }
  // Numeric strings bypass Node's negative-number => current-time path.
  return String(seconds);
}

// Preserve the established exact whole-millisecond path. Fractional
// values use all precision the Node filesystem API can carry (libuv's
// uv__fs_to_timespec); the filesystem may have coarser timestamp precision.
function pointFileSeconds(point: TimePoint): string {
  const nanos = pointNanos(point);
  if (nanos % 1_000_000n === 0n) {
    return fileTimeSeconds(nanos / 1_000_000n);
  }
  return String(Number(point.seconds) + point.nanos / 1_000_000_000);
}

function setOpenTimes(fd: number, times: FileTimesInput): void {
  if (times.accessed === null && times.modified === null) {
    return;
  }
  const previous =
    times.accessed === null || times.modified === null ? fstatSync(fd, { bigint: true }) : null;
  const accessed = pointFileSeconds(
    times.accessed ?? timePoint((previous!.atimeNs / 1_000_000n) * 1_000_000n),
  );
  const modified = pointFileSeconds(
    times.modified ?? timePoint((previous!.mtimeNs / 1_000_000n) * 1_000_000n),
  );
  futimesSync(fd, accessed, modified);
}

export type FileControl = "set_len" | "sync_all" | "sync_data" | "set_times";

// Rust File's length/sync operations. No content read, temporary buffer or
// lossy integer conversion; the Node API reports its own platform limits.
export const controlOpen = (
  fd: number,
  method: FileControl,
  length = 0n,
  times?: FileTimesInput,
) => {
  try {
    switch (method) {
      case "set_times":
        if (times === undefined) {
          throw new TypeError("missing FileTimes");
        }
        setOpenTimes(fd, times);
        break;
      case "set_len": {
        const size = Number(length);
        if (BigInt(size) !== length) {
          throw new RangeError("file length cannot be represented by the Node filesystem API");
        }
        ftruncateSync(fd, size);
        break;
      }
      case "sync_all":
        fsyncSync(fd);
        break;
      case "sync_data":
        fdatasyncSync(fd);
        break;
    }
    return Ok(undefined);
  } catch (error) {
    return Err(ioError(error, `${method}: ${(error as Error).message}`));
  }
};

export const fileOperations = {
  "hd:FsRead": {
    // A file opened for reading: its descriptor, which `File.dispose`
    // closes (std-fs.open.dispose-access). A directory is `IsADirectory`, as its
    // read would be.
    open: (path: string) => {
      const fd = opening(path, () => openSync(path, "r"));
      if (fstatSync(fd).isDirectory()) {
        closeSync(fd);
        return fsErr(path, "IsADirectory");
      }
      return Ok(fd);
    },
    read_bytes: (path: string, size?: number) => Ok(readBytes(path, size)),
    read_text: (path: string, size?: number) => {
      const bytes = readBytes(path, size);
      try {
        return Ok(utf8.decode(bytes));
      } catch {
        return fsErr(path, "InvalidUtf8");
      }
    },
    // The entries in the byte order of their names; each path is the
    // directory's, `/`, and the name (as `MemoryFs` lists them).
    list_dir: (path: string) => {
      // cost: O(n log n) comparisons for n names, none allocating.
      const names = opening(path, () => readdirSync(path)).sort(byteOrder);
      const under = path.endsWith("/") ? path : `${path}/`;
      const found = [];
      for (const count of names) {
        try {
          found.push(entry(under + count, lstatSync(under + count, { bigint: true }), count));
        } catch {
          // Gone since the listing.
        }
      }
      return Ok(found);
    },
    // `stat` follows a final link and `lstat` reports it (std-fs.read.lstat);
    // a dangling link is `.None` to `stat`, as nothing is there.
    stat: (path: string) => statOf(path, statSync),
    lstat: (path: string) => statOf(path, lstatSync),
    // std-fs.read.canonicalize: the OS's realpath, as the Rust host's
    // `fs::canonicalize`; `.native` returns a plain `C:\...` on Windows.
    canonicalize: (path: string) => Ok(opening(path, () => realpathSync.native(path))),
    // A path that is not a link, or where nothing is, is `.None`
    // (std-fs.read.read-link).
    read_link: (path: string) => {
      try {
        return Ok(readlinkSync(path));
      } catch (error) {
        const { code } = errorLike(error);
        if (code === "EINVAL" || code === "ENOENT" || code === "ENOTDIR" || code === "UNKNOWN") {
          return Ok(null);
        }
        throw error;
      }
    },
  },
  "hd:FsWrite": {
    open_options: (path: string, options: FileOpenOptions) => Ok(openConfigured(path, options)),
    create_temp_dir: (prefix: string) => {
      if (
        prefix.includes("/") ||
        (sep === "\\" && prefix.includes("\\")) ||
        prefix.includes("\0")
      ) {
        return Err({
          tag: "Other",
          message: "temporary-directory prefix contains a path separator or NUL",
        });
      }
      const root = temporaryRoot();
      const base = root.endsWith(sep) ? root : root + sep;
      return Ok(mkdtempSync(base + prefix));
    },
    remove_temp_dir: (path: string) => {
      removeTemporaryDirectory(path);
      return Ok(undefined);
    },
    remove_dir_all: (path: string) => {
      try {
        const entry = lstatSync(path);
        if (!entry.isDirectory() && !entry.isSymbolicLink()) {
          return fsErr(path, "NotADirectory");
        }
      } catch (error) {
        if (errorLike(error).code !== "ENOENT") {
          throw error;
        }
      }
      rmSync(path, { recursive: true, force: true });
      return Ok(undefined);
    },
    write_bytes: (path: string, bytes: Uint8Array) =>
      Ok(opening(path, () => writeFileSync(path, bytes))),
    // A file created, or emptied, and opened for writing: its descriptor,
    // which `FileWriter.dispose` closes (std-fs.create.decl). A directory
    // is `IsADirectory`, as a write to it is.
    create: (path: string) => {
      if (existsSync(path) && statSync(path).isDirectory()) {
        return fsErr(path, "IsADirectory");
      }
      return Ok(opening(path, () => openSync(path, "w")));
    },
    write_text: (path: string, text: string) => Ok(opening(path, () => writeFileSync(path, text))),
    append_text: (path: string, text: string) =>
      Ok(opening(path, () => appendFileSync(path, text))),
    append_bytes: (path: string, bytes: Uint8Array) =>
      Ok(opening(path, () => appendFileSync(path, bytes))),
    create_dir: (path: string) => Ok(opening(path, () => mkdirSync(path))),
    remove_file: (path: string) => Ok(opening(path, () => unlinkSync(path))),
    remove_dir: (path: string) => Ok(opening(path, () => rmdirSync(path))),
    create_dir_all: {
      run: (path: string) => {
        if (existsSync(path) && !statSync(path).isDirectory()) {
          return fsErr(path, "NotADirectory");
        }
        mkdirSync(path, { recursive: true });
        return Ok(undefined);
      },
      create: true,
    },
    remove: (path: string) => {
      if (lstatSync(path).isDirectory()) {
        rmdirSync(path);
      } else {
        unlinkSync(path);
      }
      return Ok(undefined);
    },
    // std-fs.write.symlink: the target is stored as it is and need not
    // exist; on Windows Node picks a directory link for a directory.
    symlink: (target: string, link: string) => Ok(opening(link, () => symlinkSync(target, link))),
    hard_link: (original: string, link: string) => Ok(linkSync(original, link)),
    set_readonly: (path: string, readonly: boolean) =>
      Ok(
        opening(path, () => {
          const mode = statSync(path, { bigint: true }).mode & 0o7777n;
          chmodSync(path, Number(readonly ? mode & ~0o222n : mode | 0o222n));
        }),
      ),
    // std-fs.write.set-permissions: `chmod`, which follows a link; Node
    // on Windows changes only the read-only attribute, by `0o200`.
    set_permissions: (path: string, mode: number) => Ok(opening(path, () => chmodSync(path, mode))),
    // cli.cap.scope.rename: the grant covers both paths.
    rename: (from: string, to: string) => Ok(renameSync(from, to)),
    copy: (from: string, to: string) => {
      // Validate the source as a read before attributing destination errors.
      try {
        if (opening(from, () => statSync(from)).isDirectory()) {
          return fsErr(from, "IsADirectory");
        }
        closeSync(opening(from, () => openSync(from, "r")));
      } catch (err) {
        return fsFail(from, err);
      }
      if (existsSync(to) && statSync(to).isDirectory()) {
        return fsErr(to, "IsADirectory");
      }
      return Ok(opening(to, () => copyFileSync(from, to)));
    },
  },
};

// Shared by the inline provider and its isolated special-file helper;
// checks stay in the provider, and both paths keep the same result/errors.
type FileOperation = ((...args: unknown[]) => unknown) | { run: (...args: unknown[]) => unknown };

export interface FileJob {
  module: string;
  name: string;
  args: unknown[];
}

export function fileOperation(module: string, name: string, args: unknown[]): unknown {
  const modules = fileOperations as unknown as Record<string, Record<string, FileOperation>>;
  const op = modules[module]![name]!;
  try {
    return (typeof op === "function" ? op : op.run)(...args);
  } catch (error) {
    const methods = METHODS as unknown as Record<string, Record<string, { params: unknown[] }>>;
    const method = methods[module]?.[name];
    const paths = args.filter((_, index) => method?.params[index] === Path) as string[];
    return fsFail(name === "create_temp_dir" ? temporaryRoot() : paths[paths.length - 1]!, error);
  }
}
