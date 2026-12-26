// The environment that the JS host gives a test case (`tests/test_env.hd`):
// `node case_host.ts NODE_TS PACKAGE CASE_DIRECTORY`.
import { existsSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [node, pkg, dir] = process.argv.slice(2) as [string, string, string];
const { createHost } = await import(pathToFileURL(node).href);
const sink = { out() {}, err() {} };
const host = createHost(sink, {
  args: [],
  program: "tests/export.hd",
  tempDir: dir,
  seed: 7,
  grants: {
    FsRead: [pkg, dir],
    FsWrite: [dir],
    Console: false,
    Env: ["HOME", "APP_*"],
    Http: ["*.example.com", "localhost:8080", "[::1]:9"],
  },
});
const checks: [string, boolean][] = [
  ["no arguments", host.args.length === 0],
  ["program", host.program === "tests/export.hd"],
  ["seed", host.seed === 7],
  ["lazy", !existsSync(dir)],
  ["made", host.tempDir() === dir && existsSync(dir)],
  ["same", host.tempDir() === dir],
  ["read fixture", host.grant.coversPath("FsRead", "fixtures/orders.csv", pkg)],
  ["read temp", host.grant.coversPath("FsRead", dir + "/out.csv", pkg)],
  ["no escape", !host.grant.coversPath("FsRead", "../secret", pkg)],
  ["no sibling", !host.grant.coversPath("FsRead", pkg + "-other/a", pkg)],
  ["write temp", host.grant.coversPath("FsWrite", dir + "/out.csv", pkg)],
  ["no write in package", !host.grant.coversPath("FsWrite", "out.csv", pkg)],
  ["deny", !host.grant.allows("Console") && !host.grant.coversName("Console", "x")],
  ["no limit", host.grant.allows("Clock") && host.grant.coversName("Sys", "os")],
  ["env prefix", host.grant.coversName("Env", "APP_MODE") && !host.grant.coversName("Env", "PATH")],
  [
    "wildcard",
    host.grant.coversHost("Http", "api.example.com") &&
      !host.grant.coversHost("Http", "example.com"),
  ],
  [
    "port",
    host.grant.coversHost("Http", "localhost", 8080) &&
      !host.grant.coversHost("Http", "localhost", 80),
  ],
  ["v6", host.grant.coversHost("Http", "::1", 9)],
];
const failed = checks.filter(([, ok]) => !ok).map(([name]) => name);
console.log(failed.length ? "failed: " + failed.join(", ") : "ok");
