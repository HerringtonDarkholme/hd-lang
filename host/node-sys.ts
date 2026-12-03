// Node's Sys provider. Native launcher facts come from the embedding hd runner.
import { Err, Ok } from "./wire.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;
const { arch: osArch, hostname, platform } = process.getBuiltinModule("node:os");
// std.host's names; other platform and architecture names pass through.
const OS_NAMES: Record<string, string> = { darwin: "macos", win32: "windows" };
const ARCH_NAMES: Record<string, string> = { x64: "x86_64", arm64: "aarch64", ia32: "x86" };

// The host system's reads (std-host.sys.*). The grant covers each by
// its method's name (cli.cap.scope.sys-method-name); a refused or unanswerable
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
  const absolute = (path: string): Dynamic => {
    if (!grant.coversName("Sys", "absolute")) {
      return Err({ tag: "NotGranted", subject: "absolute" });
    }
    if (path.length === 0) {
      return Err({ tag: "Other", message: "cannot make an empty path absolute" });
    }
    try {
      if (platform() === "win32") {
        // Rust's std::path::absolute on Windows: verbatim and device paths
        // stay as written; others resolve as GetFullPathNameW does, which
        // path.win32.resolve follows, including a drive's own cwd for
        // `C:foo`. A trailing separator is kept, as GetFullPathNameW keeps it.
        // cost: one linear scan of the path; no filesystem lookup.
        if (path.startsWith("\\\\?\\") || path.startsWith("\\\\.\\")) {
          return Ok(path);
        }
        const { win32 } = process.getBuiltinModule("node:path");
        const resolved = win32.resolve(path);
        const trailing = /[\\/]$/.test(path) && !/[\\/]$/.test(resolved);
        return Ok(trailing ? resolved + "\\" : resolved);
      }
      // Rust std::path::absolute normalizes dots/separators, keeps parents,
      // and preserves the leading-double-slash and trailing separator facts.
      // Cost: one linear component scan and one join; no filesystem lookup.
      const input = path.startsWith("/") ? path : `${process.cwd()}/${path}`;
      const doubleRoot = input.startsWith("//") && !input.startsWith("///");
      const trailing = input.endsWith("/");
      const parts = input.split("/").filter((part) => part !== "" && part !== ".");
      let result = (doubleRoot ? "//" : "/") + parts.join("/");
      if (trailing && parts.length > 0) {
        result += "/";
      }
      return Ok(result);
    } catch (error) {
      return Err({ tag: "Other", message: String(error) });
    }
  };
  return {
    absolute,
    os: () => sysRead("os", () => OS_NAMES[platform()] ?? platform()),
    arch: () => sysRead("arch", () => ARCH_NAMES[osArch()] ?? osArch()),
    hostname: () => sysRead("hostname", () => hostname()),
    cpu_count: () => sysRead("cpu_count", cpuCount),
    current_dir: () => sysRead("current_dir", () => process.cwd()),
    current_exe: () => {
      if (!grant.coversName("Sys", "current_exe")) {
        return Err({ tag: "NotGranted", subject: "current_exe" });
      }
      const executable = env.nativeExecutable ?? env.processLauncher;
      return executable ? Ok(executable) : Err({ tag: "Unsupported", name: "current_exe" });
    },
  };
}
