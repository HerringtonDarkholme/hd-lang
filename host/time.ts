// Rust's normalized Timespec representation. All arithmetic here has fixed
// IEEE-754/i64 width; no history or input-sized loop is visited.
export interface TimePoint {
  seconds: bigint;
  nanos: number;
}
const billion = 1_000_000_000n;
const bits = new DataView(new ArrayBuffer(8));

// Scale the actual IEEE value, then floor once in integer arithmetic. A
// floating-point multiplication by 10^6 would introduce a second rounding.
export function millisecondsNanos(value: number): bigint {
  if (!Number.isFinite(value)) {
    throw new RangeError("clock milliseconds must be finite");
  }
  bits.setFloat64(0, value);
  const raw = bits.getBigUint64(0);
  const exponent = Number((raw >> 52n) & 2047n);
  const fraction = raw & ((1n << 52n) - 1n);
  const mantissa = exponent === 0 ? fraction : fraction | (1n << 52n);
  const shift = exponent === 0 ? -1074 : exponent - 1075;
  const scaled = (raw >> 63n ? -mantissa : mantissa) * 1_000_000n;
  return shift >= 0 ? scaled << BigInt(shift) : scaled >> BigInt(-shift);
}

export function timePoint(total: bigint): TimePoint {
  const remainder = total % billion;
  const seconds = total / billion - (remainder < 0n ? 1n : 0n);
  if (seconds < -(1n << 63n) || seconds >= 1n << 63n) {
    throw new RangeError("timestamp exceeds the i64 seconds range");
  }
  return { seconds, nanos: Number(remainder < 0n ? remainder + billion : remainder) };
}

export function pointNanos(point: TimePoint): bigint {
  if (!Number.isInteger(point.nanos) || point.nanos < 0 || point.nanos >= 1_000_000_000) {
    throw new RangeError("timestamp nanoseconds are not normalized");
  }
  if (point.seconds < -(1n << 63n) || point.seconds >= 1n << 63n) {
    throw new RangeError("timestamp exceeds the i64 seconds range");
  }
  return point.seconds * billion + BigInt(point.nanos);
}

// Host timers have integral milliseconds. Round positive durations upwards:
// a nonzero timeout must never turn into the host's zero/disabled timeout.
export function timerMilliseconds(nanos: bigint): number {
  return Number(nanos <= 0n ? 0n : (nanos + 999_999n) / 1_000_000n);
}
