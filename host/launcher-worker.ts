// A worker of a command of the program `hd` (`launcher.ts` `Crew`): one more
// instance of the program, which takes its jobs through its provider
// (`Jobs`). Its end tells the command.
import { runHere } from "./run-here.ts";

const { workerData } = process.getBuiltinModule("node:worker_threads");
const { writeSync } = process.getBuiltinModule("node:fs");
const { module, config } = workerData;

try {
  await runHere({
    module,
    config,
    args: ["--worker"],
    sink: {
      // At once: this thread's streams end with it.
      out: (text: string) => void writeSync(1, text),
      err: (text: string) => void writeSync(2, text),
    },
  });
} finally {
  process.exit();
}
