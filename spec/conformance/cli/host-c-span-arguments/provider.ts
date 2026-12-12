export default {
  sum(data: Uint8Array): number {
    return data.reduce((a, b) => a + b, 0) * 10 + data.length;
  },
  fill(into: Int32Array, big: bigint): boolean {
    into[0] = Number(big / 1000000000n);
    into[1] = into.length;
    return true;
  },
};
