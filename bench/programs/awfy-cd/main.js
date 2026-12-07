// Adapter for pinned AWFY CD; algorithm sources in upstream/ are unchanged.
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const benchmark = require("./upstream/cd.js").newInstance();
const aircraft = Number(process.argv[2] ?? 250);
const collisions = benchmark.cd(aircraft);
if (!benchmark.verifyResult(collisions, aircraft)) {
  throw new Error("AWFY CD verification failed");
}
console.log(collisions);
