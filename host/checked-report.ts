import { address } from "./core.ts";

// What the collector of a checked build that counts it freed: `id:count` of each
// descriptor with one, for the suites to word (`selfhost/src/suites/freed.hd`).
export function cycleReport(instance: WebAssembly.Instance): string | null {
  const view = counterView(instance, "hd.cycles");
  if (view === null) {
    return null;
  }
  const freed: string[] = [];
  for (let id = 0; id < view.length; id++) {
    const count = view.counters.getBigUint64(view.pointer + id * 8, true);
    if (count !== 0n) {
      freed.push(`${id}:${count}`);
    }
  }
  return `cycles freed: ${freed.join(" ")}\n`;
}

export interface CountPairRow {
  function: string;
  file: string;
  line: number;
  count: string;
  reason: string;
}

// Full-width counts stay decimal strings in JSON reports. The metadata and
// counter bounds are checked independently before accessing guest memory.
export function countPairRows(
  module: unknown,
  instance: WebAssembly.Instance,
): CountPairRow[] | null {
  if (!(module instanceof WebAssembly.Module)) {
    return null;
  }
  const sections = WebAssembly.Module.customSections(module, "hd.count.sites");
  if (sections.length !== 1) {
    return null;
  }
  const bytes = new Uint8Array(sections[0]);
  if (bytes[0] !== 1) {
    return null;
  }
  const counter = counterView(instance, "hd.count.pairs");
  if (counter === null) {
    return null;
  }
  const { counters, pointer, length } = counter;
  const metadata = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 1;
  const u32 = (): number => {
    if (at + 4 > bytes.length) {
      throw new RangeError("count site metadata");
    }
    const value = metadata.getUint32(at, true);
    at += 4;
    return value;
  };
  const text = (): string => {
    const size = u32();
    if (size > bytes.length - at) {
      throw new RangeError("count site string");
    }
    const value = new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(at, at + size));
    at += size;
    return value;
  };
  const seen = new Set<number>();
  const totals = new Map<string, CountPairRow>();
  if (length > 0 && counters.getBigUint64(pointer, true) !== 0n) {
    totals.set("unattributed", {
      function: "<unattributed>",
      file: "<runtime>",
      line: 0,
      reason: "instrumentation gap",
      count: String(counters.getBigUint64(pointer, true)),
    });
  }
  try {
    while (at < bytes.length) {
      const id = u32();
      const fn = text();
      const file = text();
      const line = u32();
      const reason = text();
      if (id === 0 || seen.has(id)) {
        return null;
      }
      seen.add(id);
      const count = id < length ? counters.getBigUint64(pointer + id * 8, true) : 0n;
      if (count === 0n) {
        continue;
      }
      const key = JSON.stringify([fn, file, line, reason]);
      const row = totals.get(key);
      if (row) {
        row.count = String(BigInt(row.count) + count);
      } else {
        totals.set(key, { function: fn, file, line, reason, count: String(count) });
      }
    }
  } catch {
    return null;
  }
  return rankCountPairs([...totals.values()]);
}

function rankCountPairs(rows: CountPairRow[]): CountPairRow[] {
  return rows.sort((left, right) => {
    const difference = BigInt(right.count) - BigInt(left.count);
    if (difference < 0n) {
      return -1;
    }
    if (difference > 0n) {
      return 1;
    }
    return (
      left.function.localeCompare(right.function) ||
      left.file.localeCompare(right.file) ||
      left.line - right.line ||
      left.reason.localeCompare(right.reason)
    );
  });
}

// The u64 counters whose address and number the exports of `name` answer, or null
// where the module has none or they are not in its heap.
function counterView(
  instance: WebAssembly.Instance,
  name: string,
): { counters: DataView; pointer: number; length: number } | null {
  const ex = instance.exports;
  const [at, size] = [ex[`${name}.pointer`], ex[`${name}.length`]];
  if (
    !(ex["hd.heap"] instanceof WebAssembly.Memory) ||
    typeof at !== "function" ||
    typeof size !== "function"
  ) {
    return null;
  }
  const pointer = address(at());
  const length = address(size());
  const heap = ex["hd.heap"].buffer;
  if (pointer > heap.byteLength || length > (heap.byteLength - pointer) / 8) {
    return null;
  }
  return { counters: new DataView(heap), pointer, length };
}
