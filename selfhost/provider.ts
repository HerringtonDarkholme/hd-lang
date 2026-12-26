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
  // `host.Launcher`'s, which `crates/hd_command/src/launcher.rs` provides.
  version(): string {
    return "";
  },
  default_engine(): string {
    return "node";
  },
  default_jobs(): number {
    return 1;
  },
  async send(): Promise<null> {
    return null;
  },
  async next(): Promise<null> {
    return null;
  },
  async compile(): Promise<{ ok: false; error: string }> {
    return { ok: false, error: "no compiler" };
  },
  async prompt(): Promise<{ ok: false; error: string }> {
    return { ok: false, error: "no terminal" };
  },
  async lock_file(): Promise<{ ok: false; error: string }> {
    return { ok: false, error: "no launcher" };
  },
  async existing_lock_file(): Promise<{ ok: false; error: string }> {
    return { ok: false, error: "no launcher" };
  },
  // `host.Page`'s.
  async ready(): Promise<void> {},
};
