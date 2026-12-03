// Byte-stream error categories, shared by file, stdin and child-pipe adapters.
// Rust ErrorKind names; unknown/platform-specific categories retain Other.
import type { TaggedValue } from "./wire.ts";

const { getSystemErrorName } = process.getBuiltinModule("node:util");
const categories = {
  ENOENT: "NotFound",
  EACCES: "PermissionDenied",
  EPERM: "PermissionDenied",
  EINTR: "Interrupted",
  EAGAIN: "WouldBlock",
  EWOULDBLOCK: "WouldBlock",
  ETIMEDOUT: "TimedOut",
  EOF: "UnexpectedEof",
} as const;

// An input worker retains a libuv errno; ordinary operations retain Error.code.
// Cost: constant work on an error path; no filesystem lookup or errno scan.
export function ioError(error: unknown, message?: string): TaggedValue {
  const detail =
    typeof error === "object" && error !== null
      ? (error as { code?: unknown; errno?: unknown; message?: unknown })
      : {};
  const number = typeof error === "number" ? error : detail.errno;
  let code = typeof detail.code === "string" ? detail.code : "";
  if (
    code === "" &&
    typeof number === "number" &&
    Number.isInteger(number) &&
    number < 0 &&
    number >= -2147483648
  ) {
    // Node accepts only negative signed 32-bit errno values.
    code = getSystemErrorName(number);
  }
  const tag = categories[code as keyof typeof categories] ?? "Other";
  return tag === "UnexpectedEof"
    ? { tag }
    : {
        tag,
        message: message ?? String(detail.message ?? error),
      };
}
