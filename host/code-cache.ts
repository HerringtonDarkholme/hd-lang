// What `hd` has Node load first (`--require`): it keeps V8's code of the
// host's modules between runs. Each run has the host in a directory of its
// own, whose link `code` goes to one place in the cache of `hd`. A portable
// cache names a module by its path from there, so the next run finds it,
// and Node checks the module's text. Without the link nothing is kept.
import { existsSync } from "node:fs";
import { enableCompileCache } from "node:module";
import { join } from "node:path";

const directory = join(import.meta.dirname, "code");
if (existsSync(directory)) {
  // One that cannot be written is no error.
  enableCompileCache({ directory, portable: true });
}
