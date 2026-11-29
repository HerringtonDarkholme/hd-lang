// Ordered executable search shared by lookup and command starts. Callers supply
// directories/extensions: this module chooses no implicit search locations.
// Follow Go os/exec's ordered probes, preserving OS traversal of symlink/.. .
const { win32, sep } = process.getBuiltinModule("node:path");
type Probe = (path: string) => Promise<boolean>;

const code = (error: unknown): string | undefined =>
  typeof error === "object" && error !== null && "code" in error && typeof error.code === "string"
    ? error.code
    : undefined;
const permission = (error: unknown): boolean => ["EACCES", "EPERM"].includes(code(error) ?? "");
function join(base: string, tail: string, windows: boolean): string {
  if (base === "" || base.endsWith("/") || (windows && base.endsWith("\\"))) {
    return base + tail;
  }
  return base + (windows ? "\\" : "/") + tail;
}

interface SearchOptions {
  extensions?: readonly string[];
  windows?: boolean;
  probe?: Probe;
}

function anchor(path: string, cwd: string, windows: boolean): string {
  if (!windows) {
    return path.startsWith("/") ? path : join(cwd, path, false);
  }
  if (/^[A-Za-z]:/.test(path) && !/^[A-Za-z]:[\\/]/.test(path)) {
    const root = win32.parse(cwd).root;
    const drive = /^(?:\\\\\?\\)?([A-Za-z]:)/.exec(root)?.[1];
    return drive?.toUpperCase() === path.slice(0, 2).toUpperCase()
      ? join(cwd, path.slice(2), true)
      : path;
  }
  if (/^[\\/]{2}/.test(path) || /^[A-Za-z]:[\\/]/.test(path)) {
    return path;
  }
  if (/^[\\/]/.test(path)) {
    return win32.resolve(cwd, path);
  }
  return join(cwd, path, true);
}

async function executable(path: string, windows: boolean): Promise<boolean> {
  const fs = process.getBuiltinModule("node:fs");
  try {
    const metadata = await fs.promises.stat(path);
    if (!metadata.isFile()) {
      throw Object.assign(new Error("not an executable file"), { code: "EACCES" });
    }
    if (!windows) {
      await fs.promises.access(path, fs.constants.X_OK);
    }
    return true;
  } catch (error) {
    if (["ENOENT", "ENOTDIR"].includes(code(error) ?? "")) {
      return false;
    }
    throw error;
  }
}

/** One probe per consumed directory/extension; stop at the first success.
 * No directory listing, environment scan, recursion, or retained lookup state.
 */
export async function findExecutable(
  program: string,
  cwd: string,
  directories: Iterable<string>,
  options: SearchOptions = {},
): Promise<string | null> {
  const extensions = options.extensions ?? [];
  const windows = options.windows ?? process.platform === "win32";
  const probe = options.probe ?? ((path: string) => executable(path, windows));
  if (program === "") {
    return null;
  }
  if (program.includes("\0")) {
    throw Object.assign(new Error("program name contains a NUL byte"), { code: "EINVAL" });
  }
  const candidate = async (path: string): Promise<string | null> => {
    const separator = Math.max(
      path.lastIndexOf("/"),
      path.lastIndexOf("\\"),
      path.lastIndexOf(":"),
    );
    const hasExtension = path.lastIndexOf(".") > separator;
    let denied: unknown;
    const check = async (path: string): Promise<boolean> => {
      try {
        return await probe(path);
      } catch (error) {
        if (!permission(error)) {
          throw error;
        }
        denied = error;
        return false;
      }
    };
    if ((!windows || hasExtension || extensions.length === 0) && (await check(path))) {
      return path;
    }
    if (windows) {
      for (const extension of extensions) {
        if (await check(path + extension)) {
          return path + extension;
        }
      }
    }
    if (denied !== undefined) {
      throw denied;
    }
    return null;
  };
  if (program.includes("/") || (windows && /[\\:]/.test(program))) {
    return candidate(anchor(program, cwd, windows));
  }
  let denied: unknown;
  for (const directory of directories) {
    try {
      const found = await candidate(anchor(join(directory, program, windows), cwd, windows));
      if (found !== null) {
        return found;
      }
    } catch (error) {
      if (!permission(error)) {
        throw error;
      }
      denied = error;
    }
  }
  if (denied !== undefined) {
    throw denied;
  }
  return null;
}

// Rust std::env::split_paths conventions: Windows unquotes components and
// keeps semicolons inside quotes. Yield lazily, so later PATH entries are
// neither parsed nor probed after a successful lookup.
export function* executableDirectories(value: string, windows: boolean): Generator<string> {
  if (value === "") {
    return;
  }
  let start = 0;
  let quoted = false;
  const entry = (end: number) => {
    const text = value.slice(start, end);
    return windows ? text.replaceAll('"', "") : text;
  };
  for (let i = 0; i < value.length; i++) {
    if (windows && value[i] === '"') {
      quoted = !quoted;
    }
    if (value[i] === (windows ? ";" : ":") && !quoted) {
      yield entry(i);
      start = i + 1;
    }
  }
  yield entry(value.length);
}

// Read exactly the two search variables from the already selected child
// environment. Empty PATH has no candidates; embedded empty entries use cwd.
export function executableSearch(
  program: string,
  cwd: string,
  environment: NodeJS.ProcessEnv,
): Promise<string | null> {
  const windows = sep === "\\";
  const variable = (name: string): string | undefined => {
    if (!windows) {
      return environment[name];
    }
    const key = Object.keys(environment).find((key) => key.toUpperCase() === name);
    return key === undefined ? undefined : environment[key];
  };
  const path = variable("PATH");
  const extensions = windows ? (variable("PATHEXT") ?? "").split(";").filter(Boolean) : [];
  return findExecutable(program, cwd, executableDirectories(path ?? "", windows), {
    windows,
    extensions,
  });
}
