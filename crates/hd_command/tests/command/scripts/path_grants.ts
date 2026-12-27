// The paths that a grant of the JS host covers (`tests/test_env.hd`):
// `node path_grants.ts CORE_TS`.
import { pathToFileURL } from "node:url";

const { createGrant } = await import(pathToFileURL(process.argv[2]!).href);
const resolved = (path: string) => path;
const win = createGrant({ FsRead: ["D:\\w\\out\\sub", "D:\\"] }, resolved, "\\");
const sub = createGrant({ FsRead: ["D:\\w\\out\\sub"] }, resolved, "\\");
const posix = createGrant({ FsRead: ["/w/out/sub"] }, resolved);
const checks: [string, boolean][] = [
  ["entry itself", sub.coversPath("FsRead", "D:\\w\\out\\sub")],
  ["file below", sub.coversPath("FsRead", "D:\\w\\out\\sub\\a.txt")],
  ["deep below", sub.coversPath("FsRead", "D:\\w\\out\\sub\\x\\y")],
  ["prefix collision", !sub.coversPath("FsRead", "D:\\w\\out\\subX\\a.txt")],
  ["sibling", !sub.coversPath("FsRead", "D:\\w\\out\\other")],
  ["parent", !sub.coversPath("FsRead", "D:\\w\\out")],
  ["drive root", win.coversPath("FsRead", "D:\\w\\any")],
  ["other drive", !win.coversPath("FsRead", "E:\\w\\out\\sub\\a")],
  ["posix below", posix.coversPath("FsRead", "/w/out/sub/a.txt")],
  ["posix collision", !posix.coversPath("FsRead", "/w/out/subX")],
  ["posix backslash is a name", !posix.coversPath("FsRead", "/w/out/sub\\a")],
];
const failed = checks.filter(([, ok]) => !ok).map(([name]) => name);
console.log(failed.length ? "failed: " + failed.join(", ") : "ok");
