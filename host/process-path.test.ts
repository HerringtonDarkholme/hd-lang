import assert from "node:assert/strict";
import { test } from "node:test";
import { findExecutable, executableDirectories } from "./process-path.ts";
import { chmodSync, mkdirSync, symlinkSync, linkSync, copyFileSync } from "node:fs";
import { join } from "node:path";
import { netHost, fixture } from "./node-test-support.ts";

test("executable search stops at the first candidate and scales with supplied directories", async () => {
  for (const width of [100, 1000]) {
    let calls = 0;
    const found = await findExecutable(
      "tool",
      "/root",
      Array.from({ length: width }, (_, i) => `dir-${i}`),
      {
        windows: false,
        probe: async () => {
          calls++;
          return false;
        },
      },
    );
    assert.equal(found, null);
    assert.equal(calls, width);
  }
  let calls = 0;
  const found = await findExecutable("tool", "/root", ["one", "two", "three", "four"], {
    windows: false,
    probe: async () => ++calls === 3,
  });
  assert.equal(calls, 3);
  assert.equal(found, "/root/three/tool");
});

test("explicit executable names bypass PATH and keep symlink parent traversal", async () => {
  const directories = {
    [Symbol.iterator](): Iterator<string> {
      throw new Error("searched PATH");
    },
  };
  assert.equal(
    await findExecutable("linked/../tool", "/root", directories, {
      windows: false,
      probe: async (path) => {
        assert.equal(path, "/root/linked/../tool");
        return true;
      },
    }),
    "/root/linked/../tool",
  );
});

test("Windows candidates keep PATHEXT order, drive-relative bases, UNC and verbatim paths", async () => {
  const cases = [
    ["tool", "C:\\guest", ["bin"], "C:\\guest\\bin\\tool.CMD"],
    ["C:tool", "C:\\guest", [], "C:\\guest\\tool.CMD"],
    ["D:tool", "C:\\guest", [], "D:tool.CMD"],
    ["\\tool", "C:\\guest", [], "C:\\tool.CMD"],
    ["\\\\server\\share\\tool", "C:\\guest", [], "\\\\server\\share\\tool.CMD"],
    ["\\\\?\\C:\\linked\\..\\tool", "C:\\guest", [], "\\\\?\\C:\\linked\\..\\tool.CMD"],
  ] as const;
  for (const [program, cwd, directories, expected] of cases) {
    const seen: string[] = [];
    assert.equal(
      await findExecutable(program, cwd, directories, {
        extensions: [".CMD", ".EXE"],
        windows: true,
        probe: async (path) => {
          seen.push(path);
          return path === expected;
        },
      }),
      expected,
    );
    assert.deepEqual(seen, [expected]);
  }
  const seen: string[] = [];
  assert.equal(
    await findExecutable("tool.cmd", "C:\\guest", ["bin"], {
      extensions: [".EXE"],
      windows: true,
      probe: async (path) => {
        seen.push(path);
        return path.endsWith(".EXE");
      },
    }),
    "C:\\guest\\bin\\tool.cmd.EXE",
  );
  assert.deepEqual(seen, ["C:\\guest\\bin\\tool.cmd", "C:\\guest\\bin\\tool.cmd.EXE"]);
});

test("inaccessible candidates are skipped, but genuine I/O failures propagate", async () => {
  const denied = Object.assign(new Error("denied"), { code: "EACCES" });
  assert.equal(
    await findExecutable("tool", "/root", ["one", "two"], {
      windows: false,
      probe: async (path) => {
        if (path.includes("one")) {
          throw denied;
        }
        return true;
      },
    }),
    "/root/two/tool",
  );
  await assert.rejects(
    findExecutable("tool", "/root", ["one"], {
      windows: false,
      probe: async () => {
        throw denied;
      },
    }),
    denied,
  );
  const io = Object.assign(new Error("device error"), { code: "EIO" });
  await assert.rejects(
    findExecutable("tool", "/root", ["one", "two"], {
      windows: false,
      probe: async () => {
        throw io;
      },
    }),
    io,
  );
});

test(
  "real executable probes skip non-executable files and preserve symlink parent traversal",
  { skip: process.platform === "win32" },
  async (context) => {
    const root = fixture(context, {
      "blocked/tool": "not executable",
      "later/tool": "#!/bin/sh\nexit 0\n",
      "actual/tool": "#!/bin/sh\nexit 0\n",
    });
    chmodSync(join(root, "blocked/tool"), 0o644);
    chmodSync(join(root, "later/tool"), 0o755);
    chmodSync(join(root, "actual/tool"), 0o755);
    assert.equal(
      await findExecutable("tool", root, ["blocked", "later"]),
      join(root, "later/tool"),
    );
    await assert.rejects(findExecutable("tool", root, ["blocked"]), { code: "EACCES" });
    mkdirSync(join(root, "search"));
    mkdirSync(join(root, "actual/inner"));
    symlinkSync(join(root, "actual/inner"), join(root, "search/linked"));
    const raw = join(root, "search") + "/linked/../tool";
    assert.equal(await findExecutable("linked/../tool", join(root, "search"), []), raw);
  },
);

test("real Process lookup uses its grant without Env or Sys authority", (context) => {
  const { call, take } = netHost(context, "hd:Process", {
    grants: { Process: true, Env: false, Sys: false },
  });
  assert.deepEqual(take("which", call("which", process.execPath)), {
    ok: true,
    value: process.execPath,
  });
  assert.deepEqual(take("which", call("which", "")), { ok: true, value: null });
  assert.deepEqual(take("which", call("which", "bad\0name")), {
    ok: false,
    error: { tag: "Other", message: "program name contains a NUL byte" },
  });
  const denied = netHost(context, "hd:Process", { grants: { Process: false } });
  assert.deepEqual(denied.take("which", denied.call("which", "bad\0name")), {
    ok: false,
    error: { tag: "NotGranted" },
  });
});

test(
  "real Process run and spawn share ordered search and do not add cwd",
  {
    skip: process.platform === "win32" && !process.env.HD_PROCESS_LAUNCHER,
  },
  (context) => {
    const root = fixture(context, {});
    const name = "hd-which-fixture";
    const executable = join(root, process.platform === "win32" ? name + ".EXE" : name);
    try {
      linkSync(process.execPath, executable);
    } catch {
      copyFileSync(process.execPath, executable);
    }
    const { call, take } = netHost(context, "hd:Process", {
      grants: { Process: true },
      processLauncher: process.env.HD_PROCESS_LAUNCHER,
    });
    const command = {
      program: name,
      args: ["--help"],
      env: [
        ["PATH", "missing-directory"],
        ["PATH", root],
        ["PATHEXT", ".EXE"],
      ],
      env_cleared: false,
      current_dir: root,
      stdin: "",
      stdin_bytes: null,
      stdout: { tag: "Null" },
      stderr: { tag: "Null" },
      input: null,
    };
    const ran = take("run", call("run", command));
    assert.equal(ran.ok, true);
    assert.equal(ran.value.status, 0);
    const spawned = take("spawn", call("spawn", command));
    assert.equal(spawned.ok, true);
    const waited = take("ChildProcess.wait", call("ChildProcess.wait", spawned.value));
    assert.equal(waited.ok, true);
    assert.equal(waited.value.status, 0);
    const missing = { ...command, env: [["PATH", ""]] };
    assert.deepEqual(take("run", call("run", missing)), {
      ok: false,
      error: { tag: "NotFound", program: name },
    });
    const removed = {
      ...command,
      env: [
        ["PATH", root],
        ["PATH", null],
        ["PATHEXT", ".EXE"],
      ],
    };
    for (const method of ["run", "spawn"]) {
      assert.deepEqual(take(method, call(method, removed)), {
        ok: false,
        error: { tag: "NotFound", program: name },
      });
    }
    const relative = {
      ...command,
      env: [
        ["PATH", "."],
        ["PATHEXT", ".EXE"],
      ],
    };
    assert.equal(take("run", call("run", relative)).value.status, 0);
  },
);

test("PATH components preserve empty entries and Windows quoted semicolons", () => {
  assert.deepEqual([...executableDirectories("", false)], []);
  assert.deepEqual([...executableDirectories(":one::", false)], ["", "one", "", ""]);
  assert.deepEqual(
    [...executableDirectories('"C:\\bin; space";;D:\\tools;', true)],
    ["C:\\bin; space", "", "D:\\tools", ""],
  );
  assert.deepEqual([...executableDirectories('"literal":tail', false)], ['"literal"', "tail"]);
});
