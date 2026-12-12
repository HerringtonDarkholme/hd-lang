export default {
  bytes(data: Uint8Array): Uint8Array {
    return Uint8Array.from([...data, data.length]);
  },
  numbers(data: bigint[]): bigint[] {
    return data.map((value) => value * 2n);
  },
  words(data: string[]): string[] {
    return [...data].reverse();
  },
  nested(data: number[][]): number[][] {
    return [...data, [data.length]];
  },
  table(data: Map<string, number[]>): Map<string, number[]> {
    const out = new Map(data);
    out.set("y", [data.size + 40]);
    return out;
  },
};
