import assert from "node:assert/strict";
import { test } from "node:test";
import { clockProvider, httpSettings } from "./core.ts";
import { millisecondsNanos, pointNanos, timePoint, timerMilliseconds } from "./time.ts";

test("clock conversion scales the exact IEEE value and keeps normalized negative fractions", () => {
  assert.equal(millisecondsNanos(1.125), 1_125_000n);
  assert.equal(millisecondsNanos(1 / 1024), 976n);
  assert.equal(millisecondsNanos(-1 / 1024), -977n);
  assert.deepEqual(timePoint(-1n), { seconds: -1n, nanos: 999_999_999 });
  for (const value of [
    -(1n << 63n) * 1_000_000_000n,
    -1n,
    0n,
    ((1n << 63n) - 1n) * 1_000_000_000n + 999_999_999n,
  ]) {
    assert.equal(pointNanos(timePoint(value)), value);
  }
  assert.throws(() => timePoint((1n << 63n) * 1_000_000_000n), RangeError);
  assert.throws(() => timePoint(-(1n << 63n) * 1_000_000_000n - 1n), RangeError);
});

test("submillisecond timers stay nonzero and larger bounds round upward", () => {
  for (const [nanos, millis] of [
    [0n, 0],
    [1n, 1],
    [999_999n, 1],
    [1_000_000n, 1],
    [1_000_001n, 2],
  ] as const) {
    assert.equal(timerMilliseconds(nanos), millis);
  }
  assert.equal(httpSettings({ connect_timeout: { nanos: 1n } }).connectTimeout, 1);
});

test("both Clock reads return canonical time points", () => {
  const clock = clockProvider();
  for (const read of [clock.now!, clock.monotonic!]) {
    const value = read();
    assert.equal(typeof value.seconds, "bigint");
    assert(Number.isInteger(value.nanos) && value.nanos >= 0 && value.nanos < 1_000_000_000);
  }
});
