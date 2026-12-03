import assert from "node:assert/strict";
import { test } from "node:test";
import { setTimeout } from "node:timers/promises";
import { netHost, fixture } from "./node-test-support.ts";
import { writeFileSync } from "node:fs";
import { join } from "node:path";

test(
  "Child.try_wait preserves stdin and output, repeats status, and leaves wait usable",
  { timeout: 10000 },
  async (context) => {
    const { host, call, take } = netHost(context, "hd:Process", { grants: { Process: true } });
    const command = {
      program: process.execPath,
      args: [
        "-e",
        "process.stdin.resume();process.stdin.on('end',()=>{process.stdout.write('out');process.stderr.write('err');process.exitCode=7})",
      ],
      env: [],
      env_cleared: false,
      current_dir: null,
      stdin: "",
      stdin_bytes: null,
      input: { tag: "Piped" },
      stdout: { tag: "Piped" },
      stderr: { tag: "Piped" },
    };
    const spawned = take("spawn", call("spawn", command));
    assert.equal(spawned.ok, true);
    const child = spawned.value;
    const poll = () => take("ChildProcess.try_wait", call("ChildProcess.try_wait", child));
    assert.deepEqual(poll(), { ok: true, value: null });
    assert.deepEqual(poll(), { ok: true, value: null });
    const stdin = take("ChildProcess.take_stdin", call("ChildProcess.take_stdin", child));
    assert.notEqual(stdin, null);
    assert.equal(
      take(
        "ChildStdin.write",
        call("ChildStdin.write", stdin, new TextEncoder().encode("still open")),
      ).ok,
      true,
    );
    host.imports["hd:Process"]["ChildStdin.close"](stdin);
    const deadline = performance.now() + 4000;
    let ended = poll();
    while (ended.ok && ended.value === null && performance.now() < deadline) {
      await setTimeout(2);
      ended = poll();
    }
    assert.deepEqual(ended, { ok: true, value: 7 });
    host.imports["hd:Process"]["ChildProcess.kill"](child);
    assert.deepEqual(poll(), ended);
    const output = take("ChildProcess.wait", call("ChildProcess.wait", child));
    assert.equal(output.ok, true);
    assert.deepEqual(
      [output.value.stdout, output.value.stderr, output.value.status],
      ["out", "err", 7],
    );
  },
);

test(
  "Child.try_wait remembers a signal exit before wait",
  { skip: process.platform === "win32", timeout: 10000 },
  async (context) => {
    const { host, call, take } = netHost(context, "hd:Process", { grants: { Process: true } });
    const spawned = take(
      "spawn",
      call("spawn", {
        program: process.execPath,
        args: ["-e", "setInterval(()=>{},1000)"],
        env: [],
        env_cleared: false,
        current_dir: null,
        stdin: "",
        stdin_bytes: null,
        input: { tag: "Null" },
        stdout: { tag: "Piped" },
        stderr: { tag: "Piped" },
      }),
    );
    assert.equal(spawned.ok, true);
    const child = spawned.value;
    host.imports["hd:Process"]["ChildProcess.kill"](child);
    const poll = () => take("ChildProcess.try_wait", call("ChildProcess.try_wait", child));
    const deadline = performance.now() + 4000;
    let ended = poll();
    while (ended.ok && ended.value === null && performance.now() < deadline) {
      await setTimeout(2);
      ended = poll();
    }
    assert.deepEqual(ended, { ok: true, value: 137 });
    assert.deepEqual(poll(), ended);
    const output = take("ChildProcess.wait", call("ChildProcess.wait", child));
    assert.equal(output.ok, true);
    assert.deepEqual([output.value.status, output.value.signal], [137, 9]);
  },
);

test(
  "Child.try_wait observes exit before inherited output reaches EOF",
  { timeout: 10000 },
  async (context) => {
    const root = fixture(context, {});
    const release = join(root, "release");
    const grandchild = `const fs=require('node:fs');const end=Date.now()+2500;const timer=setInterval(()=>{if(fs.existsSync(${JSON.stringify(release)})){clearInterval(timer);process.stdout.write('released')}else if(Date.now()>end){clearInterval(timer);process.stdout.write('timed out')}},5)`;
    const script = `const child=require('node:child_process').spawn(process.execPath,['-e',${JSON.stringify(grandchild)}],{stdio:['ignore','inherit','inherit']});child.unref()`;
    const { call, take } = netHost(context, "hd:Process", { grants: { Process: true } });
    const spawned = take(
      "spawn",
      call("spawn", {
        program: process.execPath,
        args: ["-e", script],
        env: [],
        env_cleared: false,
        current_dir: null,
        stdin: "",
        stdin_bytes: null,
        input: { tag: "Null" },
        stdout: { tag: "Piped" },
        stderr: { tag: "Piped" },
      }),
    );
    assert.equal(spawned.ok, true);
    const child = spawned.value;
    const poll = () => take("ChildProcess.try_wait", call("ChildProcess.try_wait", child));
    const deadline = performance.now() + 4000;
    let ended = poll();
    while (ended.ok && ended.value === null && performance.now() < deadline) {
      await setTimeout(2);
      ended = poll();
    }
    assert.deepEqual(ended, { ok: true, value: 0 });
    writeFileSync(release, "release output holder");
    const output = take("ChildProcess.wait", call("ChildProcess.wait", child));
    assert.equal(output.ok, true);
    assert.deepEqual([output.value.stdout, output.value.status], ["released", 0]);
  },
);
