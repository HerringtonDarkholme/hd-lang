// Node's Sys provider. Native launcher facts come from the embedding hd runner.
import { Err, Ok } from "./wire.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;
const { arch: osArch, hostname, platform } = process.getBuiltinModule("node:os");
// std.host's names; other platform and architecture names pass through.
const OS_NAMES: Record<string, string> = { darwin: "macos", win32: "windows" };
const ARCH_NAMES: Record<string, string> = { x64: "x86_64", arm64: "aarch64", ia32: "x86" };

// The host system's reads (std-host.sys.*). The grant covers each by
// its method's name (cli.cap.scope.sys); a refused or unanswerable
// read is `.Err` with that name (std-host.sys.not-granted, .unsupported).
export function sysProvider({ grant, env, cpuCount }: DynamicRecord): DynamicRecord {
  // `Result[T, HostError]` of the read `name`: `.Ok` of what `value`
  // returns, `.Err(.NotGranted(name))` outside the grant, or
  // `.Err(.Unsupported(name))` when the host cannot answer it.
  const sysRead = (name: string, value: () => Dynamic): Dynamic => {
    if (!grant.coversName("Sys", name)) {
      return Err({ tag: "NotGranted", subject: name });
    }
    try {
      return Ok(value());
    } catch {
      return Err({ tag: "Unsupported", name });
    }
  };
  return {
    os: () => sysRead("os", () => OS_NAMES[platform()] ?? platform()),
    arch: () => sysRead("arch", () => ARCH_NAMES[osArch()] ?? osArch()),
    hostname: () => sysRead("hostname", () => hostname()),
    cpu_count: () => sysRead("cpu_count", cpuCount),
    current_dir: () => sysRead("current_dir", () => process.cwd()),
    current_exe: () => {
      if (!grant.coversName("Sys", "current_exe")) {
        return Err({ tag: "NotGranted", subject: "current_exe" });
      }
      return env.processLauncher
        ? Ok(env.processLauncher)
        : Err({ tag: "Unsupported", name: "current_exe" });
    },
  };
}
