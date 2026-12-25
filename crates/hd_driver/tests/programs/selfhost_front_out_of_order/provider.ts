// The stage's provider outside the compiler, which has no job.
export default {
  ask(_request: Uint8Array): number {
    return 0;
  },
  bytes(_tag: number, _column: Uint8Array): void {},
};
