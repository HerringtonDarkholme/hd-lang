// Adapter for AWFY benchmarks/JavaScript/json.js at
// 715573ac44d59a449eea593ceb3709fcb6b0cbf1 (MIT).
// Upstream parser and SOM Vector remain byte-for-byte unchanged in upstream/.
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const { newInstance } = require("./upstream/json.js");
const iterations = Number(process.argv[2] ?? 1);
const benchmark = newInstance();
let checksum = 0;
for (let iteration = 0; iteration < iterations; iteration += 1) {
  const result = benchmark.benchmark();
  if (!benchmark.verifyResult(result)) {
    throw new Error("AWFY Json verification failed");
  }
  checksum += result.asObject().get("operations").asArray().size();
}
console.log(checksum);
