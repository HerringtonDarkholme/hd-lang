// V8 host capability only; fixture choices and allocation accounting live in hd.
import { writeFileSync } from "node:fs";
import v8 from "node:v8";
v8.setFlagsFromString("--trace-gc-nvp");
const out = process.env.HD_METRICS_HEAP_FILE;
process.on("exit", () => {
  if (out) {
    writeFileSync(`${out}.${process.pid}`, JSON.stringify(v8.getHeapStatistics()));
  }
});
