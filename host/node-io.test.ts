import assert from "node:assert/strict";
import { test } from "node:test";
import { ioError } from "./node-io.ts";

const { getSystemErrorMap } = process.getBuiltinModule("node:util");

test("byte-stream errors retain native categories and contextual messages", () => {
  for (const [code, tag] of [
    ["ENOENT", "NotFound"],
    ["EACCES", "PermissionDenied"],
    ["EPERM", "PermissionDenied"],
    ["EINTR", "Interrupted"],
    ["EAGAIN", "WouldBlock"],
    ["EWOULDBLOCK", "WouldBlock"],
    ["ETIMEDOUT", "TimedOut"],
    ["EBADF", "Other"],
    ["EPIPE", "Other"],
    ["UNKNOWN", "Other"],
  ]) {
    const error = Object.assign(new Error("detail"), { code });
    assert.deepEqual(ioError(error, "read: detail"), { tag, message: "read: detail" });
    assert.deepEqual(ioError(error), { tag, message: "detail" });
  }
  assert.deepEqual(ioError({ code: "EOF" }), { tag: "UnexpectedEof" });
  assert.deepEqual(ioError("control failure"), { tag: "Other", message: "control failure" });
});

test("stdin's libuv errno values use the same categories as Error.code", () => {
  for (const [number, [code]] of getSystemErrorMap()) {
    const error = { code, message: "input failure" };
    assert.deepEqual(ioError(number, error.message), ioError(error));
    assert.deepEqual(ioError({ errno: number }, error.message), ioError(error));
  }
  for (const invalid of [0, -0.5, -2147483649, Number.MIN_SAFE_INTEGER, NaN, Infinity]) {
    assert.deepEqual(ioError(invalid, "input failure"), { tag: "Other", message: "input failure" });
  }
});
