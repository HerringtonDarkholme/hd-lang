import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { resolvePath } from "./node-files.ts";
import { fileURLToPath, pathToFileURL } from "node:url";
import { test } from "node:test";
import net from "node:net";
import type { Socket } from "node:net";
import type { TestContext } from "node:test";
import { Err, Ok } from "./wire.ts";
import { syncClient } from "./node.ts";
import { netHost, readPid, signalProcess } from "./node-test-support.ts";

type Dynamic = ReturnType<typeof JSON.parse>;

test("Process signals reject empty readiness files and invalid pids", (testContext) => {
  const root = fixture(testContext);
  const ready = join(root, "pid");
  const signals: [number, NodeJS.Signals | number | undefined][] = [];
  testContext.mock.method(process, "kill", (pid: number, signal?: NodeJS.Signals | number) => {
    signals.push([pid, signal]);
    return true;
  });
  for (const text of ["", " ", "0", "-42", "NaN", "Infinity", "1.5", "9007199254740992"]) {
    writeFileSync(ready, text);
    for (const signal of [0, "SIGKILL"] as const) {
      assert.throws(() => signalProcess(readPid(ready), signal), /positive process id/);
    }
  }
  assert.deepEqual(signals, [], "no invalid target reaches process.kill");
  writeFileSync(ready, "123\n");
  signalProcess(readPid(ready), 0);
  signalProcess(readPid(ready), "SIGKILL");
  assert.deepEqual(signals, [
    [123, 0],
    [123, "SIGKILL"],
  ]);
});

test("Process readiness waits for PID contents after file creation", async (testContext) => {
  const root = fixture(testContext);
  const ready = join(root, "pid");
  writeFileSync(ready, "");
  setImmediate(() => writeFileSync(ready, String(process.pid)));
  await testContext.waitFor(() => assert.equal(readPid(ready), process.pid), { timeout: 1000 });
});

// Run the existing ABI test with an inherited directory whose metadata probe
// never completes. Its own fixture-local search must bypass that directory.
test("Process negative lookup ignores an unresponsive runner search path", (testContext) => {
  const root = fixture(testContext);
  const inheritedPath = join(root, "runner-path");
  const preload = join(root, "hold-path-lookup.mjs");
  const intercepted = join(root, "process-worker-started");
  const processWorker = new URL("./process.ts", import.meta.url).href;
  const heldLookup = `const fs = process.getBuiltinModule('node:fs');
    const stat = fs.promises.stat;
    fs.promises.stat = function(path, ...args) {
      if (String(path).startsWith(${JSON.stringify(inheritedPath)})) {
        return new Promise(() => {});
      }
      return stat.call(this, path, ...args);
    };
    await import(${JSON.stringify(processWorker)});`;
  writeFileSync(
    preload,
    `const threads = process.getBuiltinModule('node:worker_threads');
    const fs = process.getBuiltinModule('node:fs');
    const NativeWorker = threads.Worker;
    threads.Worker = class extends NativeWorker {
      constructor(file, options) {
        if (String(file) === ${JSON.stringify(processWorker)}) {
          fs.writeFileSync(${JSON.stringify(intercepted)}, 'started');
          const source = ${JSON.stringify(heldLookup)};
          file = new URL('data:text/javascript,' + encodeURIComponent(source));
        }
        super(file, options);
      }
    };`,
  );
  // cost: O(1): one bounded runner, one ABI test and one Process worker.
  const result = spawnSync(
    process.execPath,
    [
      "--import",
      pathToFileURL(preload).href,
      "--test",
      "--test-name-pattern=^Process missing program, grant and malformed commands keep typed errors$",
      fileURLToPath(new URL("./node.test.ts", import.meta.url)),
    ],
    {
      env: { ...process.env, PATH: inheritedPath, PATHEXT: ".EXE", NODE_TEST_CONTEXT: undefined },
      encoding: "utf8",
      timeout: 10_000,
    },
  );
  assert.equal(result.error, undefined);
  assert.ok(existsSync(intercepted), "the production Process worker was intercepted");
  assert.match(
    result.stdout,
    /Process missing program, grant and malformed commands keep typed errors/,
  );
  assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
});

// Exercise the Windows worker branch on every OS without changing the
// production worker's API or loading a replacement process implementation.
function windowsWorker(testContext: TestContext): Dynamic {
  const root = mkdtempSync(join(tmpdir(), "hd-process-job-"));
  const entry = join(root, "entry.ts");
  writeFileSync(
    entry,
    `Object.defineProperty(process,'platform',{value:'win32'});process.env.HD_PROCESS_TEST_ROOT=${JSON.stringify(root)};await import(${JSON.stringify(new URL("./process.ts", import.meta.url).href)});`,
  );
  const client = syncClient(() => pathToFileURL(entry), "close");
  const call = (request: Dynamic): Dynamic => {
    const deadline = performance.now() + 10_000;
    return client.call(request, () => deadline - performance.now());
  };
  testContext.after(() => {
    call({ op: "close" });
    client.stop();
    rmSync(root, { recursive: true, force: true });
  });
  return {
    root,
    call,
    start: (more = {}) =>
      call({
        op: "wait_start",
        program: process.execPath,
        args: ["one two", "'", "λ"],
        cwd: root,
        env: { ONLY: "value" },
        input: "line\nλ",
        timeout: Infinity,
        ...more,
      }).ok,
    helper: (source: string, interpreter = process.execPath) => {
      const path = join(root, "helper");
      writeFileSync(path, `#!${interpreter}\n${source}`);
      chmodSync(path, 0o755);
      return path;
    },
  };
}

test("Windows processLauncher refuses absence and startup failure explicitly", async (testContext) => {
  const { root, call, start } = windowsWorker(testContext);
  const missing = start();
  await testContext.waitFor(
    () =>
      assert.deepEqual(call({ op: "wait_poll", operation: missing }), {
        error: {
          code: undefined,
          message: "Windows Process requires an explicit processLauncher path",
        },
      }),
    { timeout: 10000 },
  );
  call({ op: "wait_finish", operation: missing });
  const invalid = start({ launcher: join(root, "missing-executable") });
  await testContext.waitFor(
    () => {
      const result = call({ op: "wait_poll", operation: invalid });
      assert.equal(result.error?.code, undefined, "launcher failure is Other, not guest NotFound");
      assert.match(result.error?.message ?? "", /cannot start Windows processLauncher/);
    },
    { timeout: 10000 },
  );
  call({ op: "wait_finish", operation: invalid });
});

// These protocol controls use a POSIX shebang fixture; the real Windows
// executable is exercised by the CLI's Node Process wrapper, never skipped.
const protocol = { skip: process.platform === "win32" };
test(
  "Windows processLauncher preserves protocol fields and an open lifetime pipe",
  protocol,
  async (testContext) => {
    const { root, call, start, helper } = windowsWorker(testContext);
    const state = join(root, "protocol-state.json");
    const requestPath = join(root, "protocol-request.json");
    const launcher = helper(
      `state="$HD_PROCESS_TEST_ROOT/protocol-state.json"
request="$HD_PROCESS_TEST_ROOT/protocol-request.json"
mark() { printf '{"stage":"%s","pid":%s}' "$1" "$$" > "$state"; }
mark started
IFS= read -r line
printf '%s' "$line" > "$request"
mark request-read
printf '%s\\n' '{"ok":{"stdout":"complete","stderr":"err","status":23}}'
mark reply-flushed`,
      "/bin/sh",
    );
    const operation = start({ launcher });
    let result: Dynamic;
    await testContext.waitFor(
      () => {
        result = call({ op: "wait_poll", operation });
        const launcherState = existsSync(state) ? readFileSync(state, "utf8") : "not-started";
        assert.ok(result.ok, `poll=${JSON.stringify(result)} launcher=${launcherState}`);
      },
      { timeout: 10000 },
    );
    assert.equal(result.ok.status, 23);
    assert.equal(result.ok.stderr, "err");
    assert.equal(result.ok.stdout, "complete");
    const request = JSON.parse(readFileSync(requestPath, "utf8"));
    assert.deepEqual(
      [request.program, request.args, request.cwd, request.env, request.input],
      [process.execPath, ["one two", "'", "λ"], root, { ONLY: "value" }, "line\nλ"],
    );
    assert.equal(JSON.parse(readFileSync(state, "utf8")).stage, "reply-flushed");
    call({ op: "wait_finish", operation });
  },
);

test(
  "Windows processLauncher timeout closes its lifetime pipe and reaps before reporting",
  protocol,
  async (testContext) => {
    const { root, call, start, helper } = windowsWorker(testContext);
    const marker = join(root, "cancelled");
    const launcher = helper(
      `process.stdin.resume();process.stdin.on('end',()=>{require('node:fs').writeFileSync(${JSON.stringify(marker)},'closed');process.exit(130);});`,
    );
    const operation = start({ launcher, timeout: 100 });
    await testContext.waitFor(
      () => assert.deepEqual(call({ op: "wait_poll", operation }), { timeout: true }),
      { timeout: 10000 },
    );
    assert.ok(existsSync(marker));
    call({ op: "wait_finish", operation });
  },
);

test(
  "Windows processLauncher rejects malformed results without leaking protocol output",
  protocol,
  async (testContext) => {
    const { call, start, helper } = windowsWorker(testContext);
    const launcher = helper(`process.stdout.write('private malformed protocol');process.exit(0);`);
    const operation = start({ launcher });
    await testContext.waitFor(
      () =>
        assert.deepEqual(call({ op: "wait_poll", operation }), {
          error: { code: undefined, message: "invalid Windows processLauncher result" },
        }),
      { timeout: 10000 },
    );
    call({ op: "wait_finish", operation });
  },
);

test(
  "Windows processLauncher result does not wait for inherited protocol pipes",
  protocol,
  async (testContext) => {
    const { root, call, start, helper } = windowsWorker(testContext);
    const ready = join(root, "grandchild"),
      release = join(root, "release");
    const script = `const fs=require('node:fs');fs.writeFileSync(${JSON.stringify(ready)},String(process.pid));const timer=setInterval(()=>{if(fs.existsSync(${JSON.stringify(release)})){clearInterval(timer);}},10);setTimeout(()=>process.exit(3),15000).unref();`;
    const launcher = helper(
      `const child=require('node:child_process').spawn(process.execPath,['-e',${JSON.stringify(script)}],{stdio:['ignore','inherit','inherit']});child.unref();process.stdout.write(JSON.stringify({ok:{stdout:'complete',stderr:'',status:0}})+'\\n');`,
    );
    testContext.after(() => {
      if (existsSync(ready)) {
        try {
          signalProcess(readPid(ready), "SIGKILL");
        } catch {}
      }
    });
    const operation = start({ launcher });
    await testContext.waitFor(() => assert.ok(readPid(ready)), { timeout: 5000 });
    await testContext.waitFor(
      () =>
        assert.deepEqual(call({ op: "wait_poll", operation }), {
          ok: { stdout: "complete", stderr: "", status: 0 },
        }),
      { timeout: 5000 },
    );
    signalProcess(readPid(ready), 0);
    call({ op: "wait_finish", operation });
    writeFileSync(release, "");
  },
);

function fixture(testContext: TestContext): string {
  const root = mkdtempSync(join(tmpdir(), "hd-job-descendant-"));
  testContext.after(() => rmSync(root, { recursive: true, force: true }));
  return root;
}

function processHost(testContext: TestContext, method = "run", env: Dynamic = {}): Dynamic {
  const api = netHost(testContext, "hd:Process", {
    processLauncher: process.env.HD_PROCESS_LAUNCHER,
    ...env,
  });
  return {
    ...api,
    run: (script: string, options: Dynamic = {}) =>
      api.call(method, {
        program: process.execPath,
        args: ["-e", script],
        env: [],
        env_cleared: false,
        current_dir: null,
        stdin: "",
        stdin_bytes: null,
        stdout: null,
        stderr: null,
        input: null,
        ...options,
      }),
  };
}

// The maintained fixture is also driven by the CLI wrapper on Windows,
// with the exact CARGO_BIN_EXE_hd launcher supplied explicitly.
for (const [method, phase] of [
  ["run", "running"],
  ["run", "leader-exited"],
  ["run", "detached"],
  ["status", "running"],
  ["status", "detached"],
]) {
  test(
    `Process Job ${method} ${phase} preserves cancellation and normal completion`,
    { skip: method === "status" && !process.env.HD_PROCESS_LAUNCHER },
    async (testContext) => {
      const root = join(fixture(testContext), "descendant");
      let peer: Socket | undefined;
      const server = net.createServer((socket) => {
        peer = socket;
        socket.on("error", () => {});
      });
      await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
      testContext.after(() => {
        peer?.destroy();
        server.close();
      });
      const { host, run, take } = processHost(testContext, method);
      host.core.st.deadline = performance.now() + 20_000;
      const child = run("", {
        args: [
          fileURLToPath(new URL("./fixtures/process-descendant.ts", import.meta.url)),
          phase,
          root,
          String((server.address() as net.AddressInfo).port),
        ],
      });
      await testContext.waitFor(
        () => {
          assert.ok(peer);
          assert.ok(readPid(root + ".awake"));
          assert.ok(readPid(root + ".parent"));
        },
        { timeout: 10_000 },
      );
      const pid = readPid(root + ".awake");
      testContext.after(() => {
        try {
          signalProcess(pid, "SIGKILL");
        } catch {}
      });
      const parentPid = readPid(root + ".parent");
      if (method === "status" && phase === "running" && process.platform !== "win32") {
        // Signal 0 only probes this positively validated helper's own group.
        assert.doesNotThrow(() => process.kill(-readPid(root + ".helper"), 0));
      }
      if (phase !== "running") {
        await testContext.waitFor(() => assert.throws(() => signalProcess(parentPid, 0)), {
          timeout: 5000,
        });
      }
      if (phase === "detached") {
        assert.deepEqual(
          take(method, child),
          Ok(
            method === "status"
              ? 0
              : { stdout: "", stderr: "", status: 0, signal: null, program: process.execPath },
          ),
        );
        // A normally completed call does not kill detached descendants.
        signalProcess(pid, 0);
        peer!.write("release");
        await testContext.waitFor(() => assert.ok(existsSync(root + ".released")), {
          timeout: 5000,
        });
      } else {
        assert.equal(host.core.st.ops.get(child.operation).completed, false);
        const closed = new Promise<void>((resolve) => peer!.once("close", resolve));
        host.imports["hd:rt"].abort(child.operation);
        await closed;
        assert.equal(existsSync(root + ".released"), false);
        await testContext.waitFor(() => assert.throws(() => signalProcess(pid, 0)), {
          timeout: 5000,
        });
        // Cancellation does not poison a sibling/successor command.
        const next = take(
          method,
          run(method === "status" ? "process.exit(9)" : "process.stdout.write('next')"),
        ).value;
        assert.equal(method === "status" ? next : next.stdout, method === "status" ? 9 : "next");
      }
    },
  );
}

test(
  "Process standalone Windows host refuses a missing launcher as Other",
  {
    skip: process.platform !== "win32",
  },
  (testContext) => {
    const api = netHost(testContext, "hd:Process");
    const child = api.call("run", {
      program: process.execPath,
      args: ["-e", "process.exit(99)"],
      env: [],
      env_cleared: false,
      current_dir: null,
      stdin: "",
      stdin_bytes: null,
      stdout: null,
      stderr: null,
      input: null,
    });
    assert.deepEqual(
      api.take("run", child),
      Err({ tag: "Other", message: "Windows Process requires an explicit processLauncher path" }),
    );
  },
);

test("Process cancellation immediately after start leaves the worker usable", (testContext) => {
  const { host, run, take } = processHost(testContext);
  host.core.st.deadline = performance.now() + 20_000;
  for (let i = 0; i < 8; i++) {
    const child = run("setInterval(()=>{},1000)");
    assert.equal(typeof child.operation, "number");
    host.imports["hd:rt"].abort(child.operation);
  }
  assert.equal(
    take("run", run("process.stdout.write('after startup aborts')")).value.stdout,
    "after startup aborts",
  );
});

test(
  "captured Process cancellation after helper startup closes its lifetime pipe",
  protocol,
  async (context) => {
    const { root, call, start, helper } = windowsWorker(context);
    const ready = join(root, "lookup-started");
    const closed = join(root, "lookup-closed");
    const launcher = helper(
      `const fs=require('node:fs');fs.writeFileSync(${JSON.stringify(ready)},'ready');process.stdin.resume();process.stdin.on('end',()=>{fs.writeFileSync(${JSON.stringify(closed)},'closed');process.exit(0);});`,
    );
    const operation = start({ launcher });
    await context.waitFor(() => assert.equal(readFileSync(ready, "utf8"), "ready"), {
      timeout: 5000,
    });
    assert.deepEqual(call({ op: "wait_poll", operation }), { pending: true });
    call({ op: "wait_abort", operation });
    await context.waitFor(() => assert.equal(readFileSync(closed, "utf8"), "closed"), {
      timeout: 5000,
    });
  },
);

test(
  "Windows inherited Process separates its Job protocol from standard streams",
  protocol,
  async (context) => {
    const { root, call, start, helper } = windowsWorker(context);
    const requestFile = join(root, "inherited-request.json");
    const launcher = helper(
      `const fs=require('node:fs');const socket=require('node:net').connect(process.argv[3]);let text='';socket.on('data',bytes=>{text+=bytes; if(text.includes('\\n')) { fs.writeFileSync(${JSON.stringify(requestFile)},text);socket.write(JSON.stringify({ok:{stdout:'',stderr:'',status:17}})+'\\n',()=>process.exit(0)); }});`,
    );
    for (const options of [
      { inherit: true },
      { inherit: false, stdout: { tag: "Inherit" } },
      { inherit: false, stderr: { tag: "Inherit" } },
    ]) {
      const operation = start({ launcher, ...options });
      await context.waitFor(
        () =>
          assert.deepEqual(call({ op: "wait_poll", operation }), {
            ok: { stdout: "", stderr: "", status: 17 },
          }),
        { timeout: 5000 },
      );
      const request = JSON.parse(readFileSync(requestFile, "utf8"));
      for (const [key, value] of Object.entries(options)) {
        assert.deepEqual(request[key], value);
      }
      call({ op: "wait_finish", operation });
    }
  },
);

test(
  "Windows inherited Process cancellation closes its separate lifetime pipe",
  protocol,
  async (context) => {
    const { root, call, start, helper } = windowsWorker(context);
    const marker = join(root, "inherited-cancelled");
    const launcher = helper(
      `const socket=require('node:net').connect(process.argv[3]);socket.resume();socket.on('end',()=>{require('node:fs').writeFileSync(${JSON.stringify(marker)},'closed');process.exit(130);});`,
    );
    const operation = start({ launcher, inherit: true, timeout: 250 });
    await context.waitFor(
      () => assert.deepEqual(call({ op: "wait_poll", operation }), { timeout: true }),
      { timeout: 5000 },
    );
    assert.equal(readFileSync(marker, "utf8"), "closed");
    call({ op: "wait_finish", operation });
  },
);

test(
  "Process inherited status preserves signal exits",
  { skip: process.platform === "win32" || !process.env.HD_PROCESS_LAUNCHER },
  (context) => {
    const { run, take } = processHost(context, "status");
    assert.deepEqual(take("status", run("process.kill(process.pid,'SIGTERM')")), Ok(143));
  },
);

for (const [label, out, err, expectedOut, expectedErr] of [
  ["stdout", "Append", null, "", "E"],
  ["stderr", null, "Append", "O", ""],
  ["null", "Null", "Null", "", ""],
  ["inherit", "Inherit", null, "", "E"],
] as const) {
  test(`Process output destinations ${label} preserve unredirected capture`, async (testContext) => {
    const root = fixture(testContext);
    const log = join(root, "log");
    const destination = (tag: string | null) => {
      if (tag === "Append") {
        return { tag, path: log };
      }
      return tag === null ? null : { tag };
    };
    const { run, take } = processHost(testContext);
    const started = run(
      `require('fs').writeSync(1,${JSON.stringify(out === "Inherit" ? "" : "O")});require('fs').writeSync(2,'E');process.exitCode=7`,
      {
        stdout: destination(out),
        stderr: destination(err),
      },
    );
    assert.deepEqual(
      take("run", started),
      Ok({
        stdout: expectedOut,
        stderr: expectedErr,
        status: 7,
        signal: null,
        program: process.execPath,
      }),
    );
    if (out === "Append" || err === "Append") {
      assert.equal(readFileSync(log, "utf8"), out === "Append" ? "O" : "E");
    }
  });
}

test("Process output destinations append a live combined log in write order", async (testContext) => {
  const root = fixture(testContext);
  const log = join(root, "log"),
    release = join(root, "release");
  writeFileSync(log, "prior:");
  const { run, take } = processHost(testContext);
  const started = run(
    `const fs=require('fs');fs.writeSync(1,'A');const timer=setInterval(()=>{if(fs.existsSync(${JSON.stringify(release)})){clearInterval(timer);fs.writeSync(2,'B');fs.writeSync(1,'C');process.exitCode=7}},5)`,
    {
      stdout: { tag: "Append", path: log },
      stderr: { tag: "Append", path: log },
    },
  );
  await testContext.waitFor(() => assert.equal(readFileSync(log, "utf8"), "prior:A"), {
    timeout: 3000,
  });
  writeFileSync(release, "");
  assert.deepEqual(
    take("run", started),
    Ok({ stdout: "", stderr: "", status: 7, signal: null, program: process.execPath }),
  );
  assert.equal(readFileSync(log, "utf8"), "prior:ABC");
});

test("Process output destinations refuse both grants before opening or starting", (testContext) => {
  const root = fixture(testContext);
  const allowed = join(root, "allowed"),
    denied = join(root, "denied"),
    marker = join(root, "started");
  const { run, take } = processHost(testContext, "run", {
    grants: { FsWrite: [resolvePath(allowed)] },
  });
  const script = `require('fs').writeFileSync(${JSON.stringify(marker)},'started')`;
  for (const stdout of [allowed, join(root, "denied-first")]) {
    const started = run(script, {
      stdout: { tag: "Append", path: stdout },
      stderr: { tag: "Append", path: denied },
    });
    assert.deepEqual(
      take("run", started),
      Err({ tag: "OutputNotGranted", path: stdout === allowed ? denied : stdout }),
    );
  }
  assert.equal(existsSync(allowed), false);
  assert.equal(existsSync(marker), false);
});

test("Process output destinations report open failures as Other with the path", (testContext) => {
  const root = fixture(testContext),
    path = join(root, "missing", "log");
  const { run, take } = processHost(testContext);
  const result = take("run", run("process.exit(99)", { stdout: { tag: "Append", path } }));
  assert.equal(result.ok, false);
  assert.equal(result.error.tag, "Other");
  assert.ok(result.error.message.includes(path));
});

test(
  "Process environment removes inherited values and preserves its parent",
  { skip: process.platform === "win32" && !process.env.HD_PROCESS_LAUNCHER },
  (context) => {
    const before = process.env.PATH;
    const { run, take } = processHost(context);
    const result = take(
      "run",
      run(
        "process.stdout.write(JSON.stringify({path:Object.hasOwn(process.env,'PATH'),value:process.env.HD_PROCESS_ENV_EDIT}))",
        {
          env: [
            ["PATH", null],
            ["HD_PROCESS_ENV_EDIT", "first"],
            ["HD_PROCESS_ENV_EDIT", null],
            ["HD_PROCESS_ENV_EDIT", "last"],
          ],
          env_cleared: false,
        },
      ),
    );
    assert.equal(result.ok, true);
    assert.equal(result.value.stdout, '{"path":false,"value":"last"}');
    assert.equal(result.value.status, 0);
    assert.equal(process.env.PATH, before);
  },
);

test(
  "Process environment clear does not inherit the parent",
  { skip: process.platform === "win32" && !process.env.HD_PROCESS_LAUNCHER },
  (context) => {
    const before = process.env.PATH;
    const { run, take } = processHost(context);
    const result = take(
      "run",
      run(
        "process.stdout.write(JSON.stringify({path:Object.hasOwn(process.env,'PATH'),only:process.env.ONLY}))",
        {
          env: [["ONLY", "child"]],
          env_cleared: true,
        },
      ),
    );
    assert.equal(result.ok, true);
    assert.equal(result.value.stdout, '{"path":false,"only":"child"}');
    assert.equal(result.value.status, 0);
    assert.equal(process.env.PATH, before);
  },
);

test(
  "Windows launcher protocol carries raw input and output bytes",
  { skip: process.platform === "win32", timeout: 10000 },
  async (context) => {
    const { helper, start, call } = windowsWorker(context);
    const launcher = helper(
      `require('node:readline').createInterface({input:process.stdin}).once('line',line=>{const request=JSON.parse(line);process.stdout.write(JSON.stringify({ok:{stdout:request.input,stderr:[255,0,128],status:7}})+'\\n');process.exit(0)})`,
    );
    const input = Uint8Array.from([0, 255, 128, 195, 169]);
    const operation = start({ launcher, input, capture_bytes: true });
    let result: Dynamic;
    await context.waitFor(
      () => {
        result = call({ op: "wait_poll", operation });
        assert.equal(result.pending, undefined);
      },
      { timeout: 5000 },
    );
    assert.deepEqual(result.ok.stdout, input);
    assert.deepEqual(result.ok.stderr, Uint8Array.from([255, 0, 128]));
    assert.equal(result.ok.status, 7);
    call({ op: "wait_finish", operation });
  },
);

test(
  "Windows launcher protocol captures bytes through the real native helper",
  { skip: process.platform === "win32" || !process.env.HD_PROCESS_LAUNCHER, timeout: 10000 },
  async (context) => {
    const { start, call } = windowsWorker(context);
    const input = Uint8Array.from([0, 255, 128, 195, 169]);
    const operation = start({
      launcher: process.env.HD_PROCESS_LAUNCHER,
      input,
      capture_bytes: true,
      env: process.env,
      args: [
        "-e",
        "process.stdin.on('data',b=>process.stdout.write(b));process.stdin.on('end',()=>{process.stderr.write(Buffer.from([255,0,128]));process.exitCode=7})",
      ],
    });
    let result: Dynamic;
    await context.waitFor(
      () => {
        result = call({ op: "wait_poll", operation });
        assert.equal(result.pending, undefined);
      },
      { timeout: 5000 },
    );
    assert.deepEqual(result.ok.stdout, input);
    assert.deepEqual(result.ok.stderr, Uint8Array.from([255, 0, 128]));
    assert.equal(result.ok.status, 7);
    call({ op: "wait_finish", operation });
  },
);
