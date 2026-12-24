// The echo stage's provider outside the compiler: no source and no
// columns.
export default {
  source_len(): number {
    return 0;
  },
  source(_into: Uint8Array): void {},
  bytes(_tag: number, _column: Uint8Array): void {},
  halves(_tag: number, _column: Uint16Array): void {},
  words(_tag: number, _column: Uint32Array): void {},
  input_len(_tag: number): number {
    return 0;
  },
  input_bytes(_tag: number, _into: Uint8Array): void {},
  input_halves(_tag: number, _into: Uint16Array): void {},
  input_words(_tag: number, _into: Uint32Array): void {},
};
