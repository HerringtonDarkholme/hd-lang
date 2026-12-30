import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { test } from "node:test";

// The writer opens its output as a stream, so that the pipe does not block,
// and says so on standard error once it is full. Only then does this read.
test("a write waits for a full pipe that does not block", async () => {
  const program = `
    import { writeSync } from "node:fs";
    import { writeWhole } from ${JSON.stringify(new URL("./pipe.ts", import.meta.url).href)};
    process.stdout._handle.setBlocking?.(false);
    let sent = 0;
    try { for (;;) { sent += writeSync(1, "x".repeat(4096)); } }
    catch (error) { writeSync(2, error.code + " " + sent); }
    writeWhole(1, Buffer.alloc(300000, "y"));
  `;
  const child = spawn(process.execPath, ["--input-type=module", "-e", program]);
  const [said] = await once(child.stderr, "data");
  const [code, sent] = String(said).split(" ");
  assert.equal(code, "EAGAIN");
  let read = "";
  child.stdout.on("data", (part) => {
    read += part;
  });
  const [status] = await once(child, "close");
  assert.equal(status, 0);
  assert.equal(read.length, Number(sent) + 300000);
  assert.equal(read.replace(/^x*/, ""), "y".repeat(300000));
});
