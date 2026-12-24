// The stub stage's provider outside the compiler: an empty source, and
// no use for the columns.
export default {
  source_len(): number {
    return 0;
  },
  source(_into: Uint8Array): void {},
  bytes(_tag: number, _column: Uint8Array): void {},
  halves(_tag: number, _column: Uint16Array): void {},
  words(_tag: number, _column: Uint32Array): void {},
};
