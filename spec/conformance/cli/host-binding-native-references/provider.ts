// Each lent reference arrives as a typed array over guest memory: one
// element for a number, and the list's elements for a list. The `&mut`
// ones are written in place.
export default {
  read(n: BigInt64Array): bigint {
    return n[0] * 2n;
  },
  bump(n: Uint16Array): void {
    n[0] += 1;
  },
  sum(data: Uint8Array): number {
    return data.reduce((total, byte) => total + byte, 0);
  },
  fill(into: Int32Array): void {
    into[0] = into.length;
    into[1] = -1;
  },
  total(words: Uint32Array): number {
    return words.reduce((total, word) => total + word, 0);
  },
  double(values: Float64Array): void {
    for (let i = 0; i < values.length; i++) values[i] *= 2;
  },
};
