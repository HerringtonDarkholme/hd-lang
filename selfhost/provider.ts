// The stages' `host.Compiler` outside the compiler, which provides it
// natively when `HD_SELFHOST` runs a stage: an empty source, and no use
// for the columns. It lets `hd check` see a provider file.
export default {
  source_len(): number {
    return 0;
  },
  source(_into: Uint8Array): void {},
  ask(_request: Uint8Array): number {
    return 0;
  },
  answer(_into: Uint8Array): void {},
  bytes(_tag: number, _column: Uint8Array): void {},
  halves(_tag: number, _column: Uint16Array): void {},
  next(): Uint8Array {
    return new Uint8Array(0);
  },
  words(_tag: number, _column: Uint32Array): void {},
  // `host.Page`'s.
  async ready(): Promise<void> {},
};
