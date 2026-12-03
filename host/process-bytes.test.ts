import assert from "node:assert/strict";
import { test } from "node:test";
import { netHost } from "./node-test-support.ts";

test(
  "Process byte capture keeps raw stdin and invalid UTF-8 output while text capture decodes",
  { skip: process.platform === "win32" && !process.env.HD_PROCESS_LAUNCHER, timeout: 10000 },
  (context) => {
    const { call, take } = netHost(context, "hd:Process", {
      grants: { Process: true },
      processLauncher: process.env.HD_PROCESS_LAUNCHER,
    });
    const input = Uint8Array.from([0, 255, 128, 195, 169, 13, 10]);
    const error = Uint8Array.from([255, 0, 128, 10]);
    const command = {
      program: process.execPath,
      args: [
        "-e",
        "process.stdin.on('data',b=>process.stdout.write(b));process.stdin.on('end',()=>{process.stderr.write(Buffer.from([255,0,128,10]));process.exitCode=7})",
      ],
      env: [],
      env_cleared: false,
      current_dir: null,
      stdin: "ignored",
      stdin_bytes: input,
      input: null,
      stdout: null,
      stderr: null,
    };
    const raw = take("output_bytes", call("output_bytes", command));
    assert.equal(raw.ok, true);
    assert.deepEqual(raw.value.stdout, input);
    assert.deepEqual(raw.value.stderr, error);
    assert.equal(raw.value.status, 7);
    assert.equal(raw.value.signal, null);
    assert.equal(raw.value.program, process.execPath);
    const text = take("run", call("run", command));
    assert.equal(text.ok, true);
    assert.equal(text.value.stdout, new TextDecoder().decode(input));
    assert.equal(text.value.stderr, new TextDecoder().decode(error));
    assert.equal(text.value.status, 7);
  },
);

test(
  "Process byte capture handles empty input, pipe-sized chunks, and start refusals",
  { skip: process.platform === "win32" && !process.env.HD_PROCESS_LAUNCHER, timeout: 10000 },
  (context) => {
    const { call, take } = netHost(context, "hd:Process", {
      grants: { Process: true },
      processLauncher: process.env.HD_PROCESS_LAUNCHER,
    });
    const command = {
      program: process.execPath,
      args: ["-e", "process.stdin.pipe(process.stdout)"],
      env: [],
      env_cleared: false,
      current_dir: null,
      stdin: "",
      stdin_bytes: new Uint8Array(0),
      input: null,
      stdout: null,
      stderr: null,
    };
    for (const size of [0, 131072]) {
      const bytes = Uint8Array.from({ length: size }, (_, i) => i % 256);
      const output = take("output_bytes", call("output_bytes", { ...command, stdin_bytes: bytes }));
      assert.equal(output.ok, true);
      assert.deepEqual(output.value.stdout, bytes);
      assert.equal(output.value.stderr.length, 0);
      assert.equal(output.value.status, 0);
    }
    assert.deepEqual(take("output_bytes", call("output_bytes", { ...command, program: "" })), {
      ok: false,
      error: { tag: "NotFound", program: "" },
    });
  },
);
