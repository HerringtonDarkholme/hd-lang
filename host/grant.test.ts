import assert from "node:assert/strict";
import { test } from "node:test";
import { createGrant } from "./core.ts";

test("explicit true grants are unrestricted across every resource matcher", () => {
  const grant = createGrant({ Http: true, Net: true, Env: true, Process: true, FsRead: true });
  for (const key of ["Http", "Net", "Env", "Process", "FsRead"]) {
    assert.equal(grant.allows(key), true);
    assert.equal(grant.limited(key), false);
  }
  assert.equal(grant.coversHost("Http", "example.test", 443), true);
  assert.equal(grant.coversHostName("Net", "example.test"), true);
  assert.equal(grant.coversName("Env", "NAME"), true);
  assert.equal(grant.coversName("Process", "tool"), true);
  assert.equal(grant.coversPath("FsRead", "/any/file", "/"), true);
});

test("total denials and scoped grants remain limited", () => {
  const grant = createGrant({ Http: false, Env: ["PUBLIC_*"], Net: ["example.test:443"] });
  assert.equal(grant.allows("Http"), false);
  assert.equal(grant.limited("Http"), true);
  assert.equal(grant.coversHost("Http", "example.test", 443), false);
  assert.equal(grant.coversName("Env", "PUBLIC_NAME"), true);
  assert.equal(grant.coversName("Env", "PRIVATE_NAME"), false);
  assert.equal(grant.coversHost("Net", "example.test", 443), true);
  assert.equal(grant.coversHost("Net", "example.test", 80), false);
  assert.equal(grant.limited("Clock"), false);
});

// cli.cap.scope.host.port: the same table as hd_run's
// `an_entry_with_a_malformed_port_covers_nothing`.
test("an entry with a malformed port covers nothing, not every port", () => {
  for (const entry of ["db:99999", "db:+80", "db:", "db:80x", "[::1]:99999", "[::1]x"]) {
    const host = entry.startsWith("[") ? "::1" : "db";
    const grant = createGrant({ Net: [entry] });
    for (const port of [null, 80, 99, 34463]) {
      assert.equal(grant.coversHost("Net", host, port), false, `${entry} covers ${port}`);
    }
    assert.equal(grant.coversHostName("Net", host), false, entry);
  }
  const grant = createGrant({ Net: ["db:+80", "db:0080"] });
  assert.equal(grant.coversHost("Net", "db", 80) && !grant.coversHost("Net", "db", 81), true);
  assert.equal(grant.coversHostName("Net", "db"), true);
});

// cli.cap.scope.host.case: the same table as hd_run's
// `a_host_matches_ignoring_ascii_case_only`.
test("a host matches ignoring ASCII case only, as the Rust host does", () => {
  const grant = createGrant({ Net: ["\u212Aiwi.example", "Fig.Example"] });
  assert.equal(grant.coversHost("Net", "kiwi.example", 80), false);
  assert.equal(grant.coversHostName("Net", "kiwi.example"), false);
  assert.equal(grant.coversHost("Net", "\u212Aiwi.example", 80), true);
  assert.equal(grant.coversHost("Net", "fig.example", 80), true);
  assert.equal(grant.coversHostName("Net", "FIG.EXAMPLE"), true);
  // A wildcard's ending compares the same way.
  const wild = createGrant({ Net: ["*.Example.com", "*.\u212Aiwi"] });
  assert.equal(wild.coversHost("Net", "one.EXAMPLE.com", 80), true);
  assert.equal(wild.coversHostName("Net", "a.b.example.COM"), true);
  assert.equal(wild.coversHostName("Net", "EXAMPLE.com"), false);
  assert.equal(wild.coversHostName("Net", "one.kiwi"), false);
});

// #1901: an unrestricted grant or a total deny answers without resolving
// the path; a scoped grant resolves it once, however many names it has.
test("coversPath resolves a path only under a scoped grant, once per call", () => {
  let resolved = 0;
  const counting = (path: string) => {
    resolved += 1;
    return path;
  };
  for (const names of [8, 80]) {
    const path = `/${Array.from({ length: names }, (_, i) => `d${i}`).join("/")}`;
    for (const [limits, covered, calls] of [
      [{}, true, 0],
      [{ FsRead: true }, true, 0],
      [{ FsRead: false }, false, 0],
      [{ FsRead: ["/d0"] }, true, 1],
      [{ FsRead: ["/elsewhere"] }, false, 1],
    ] as [Record<string, boolean | string[]>, boolean, number][]) {
      resolved = 0;
      const grant = createGrant(limits, counting);
      assert.equal(grant.coversPath("FsRead", path, "/"), covered, JSON.stringify(limits));
      assert.equal(resolved, calls, `${names} names under ${JSON.stringify(limits)}`);
    }
  }
});

test("temp path scopes expand at setup and do not affect other resource names", () => {
  let calls = 0;
  const grant = createGrant(
    { FsRead: ["temp"], FsWrite: ["temp"], Process: ["temp"] },
    (path) => path,
    "/",
    () => {
      calls += 1;
      return "/os-temporary";
    },
  );
  const initial = calls;
  assert.equal(grant.coversPath("FsRead", "/os-temporary/file"), true);
  assert.equal(grant.coversPath("FsWrite", "/os-temporary/file"), true);
  assert.equal(grant.coversPath("FsWrite", "/package/temp/file"), false);
  assert.equal(grant.coversName("Process", "temp"), true);
  assert.equal(calls, initial);
  assert.ok(initial > 0);
});

test("environment names and prefixes follow the host dialect without changing other grants", () => {
  for (const sep of ["/", "\\"]) {
    const grant = createGrant(
      { Env: ["Path", "App_*"], Process: ["Tool"], Sys: ["Os"] },
      (path) => path,
      sep,
    );
    assert.equal(grant.coversName("Env", "Path"), true);
    assert.equal(grant.coversName("Env", "PATH"), sep === "\\");
    assert.equal(grant.coversName("Env", "path"), sep === "\\");
    assert.equal(grant.coversName("Env", "App_MODE"), true);
    assert.equal(grant.coversName("Env", "APP_MODE"), sep === "\\");
    assert.equal(grant.coversName("Env", "APP"), false);
    assert.equal(grant.coversName("Env", "PATH_EXTRA"), false);
    assert.equal(grant.coversName("Process", "TOOL"), false);
    assert.equal(grant.coversName("Sys", "OS"), false);
  }
});

// cli.cap.scope.server.*: the same table as hd_run's
// `server_listen_address_follows_the_grant_and_the_port_variable`.
test("listenAddress follows the HttpServer grant and HD_SERVER_PORT as the Rust host does", () => {
  const at = (scope: boolean | string[] | null, port?: string) => {
    const result = createGrant(scope === null ? {} : { HttpServer: scope }).listenAddress(port);
    if (!result.ok) {
      return result.error;
    }
    return result.host.includes(":")
      ? `[${result.host}]:${result.port}`
      : `${result.host}:${result.port}`;
  };
  const refused = (address: string) => ({ tag: "NotGranted", address });
  assert.equal(at(null), "127.0.0.1:8080");
  assert.equal(at(true), "127.0.0.1:8080");
  assert.equal(at(null, "0"), "127.0.0.1:0");
  assert.equal(at(["0.0.0.0:9000"]), "0.0.0.0:9000");
  assert.equal(at(["0.0.0.0:9000"], "9000"), "0.0.0.0:9000");
  assert.deepEqual(at(["0.0.0.0:9000"], "9001"), refused("0.0.0.0:9001"));
  assert.equal(at(["[::1]"]), "[::1]:8080");
  assert.equal(at(["[::1]"], "3000"), "[::1]:3000");
  const two = ["127.0.0.1:8080", "0.0.0.0:9000", "10.0.0.1"];
  assert.equal(at(two), "127.0.0.1:8080");
  assert.equal(at(two, "9000"), "0.0.0.0:9000");
  assert.equal(at(two, "7"), "10.0.0.1:7");
  assert.deepEqual(at([]), refused("127.0.0.1:8080"));
  assert.deepEqual(at([], "80"), refused("127.0.0.1:80"));
  assert.deepEqual(at(false), refused("127.0.0.1:8080"));
  for (const text of ["", "+80", "65536", "8080 ", "http"]) {
    assert.deepEqual(at(null, text), {
      tag: "Listen",
      address: `127.0.0.1:${text}`,
      message: "HD_SERVER_PORT is no port number",
    });
  }
  const bad = ["0.0.0.0:99999", "127.0.0.1"];
  assert.equal(at(bad, "3000"), "127.0.0.1:3000");
  assert.deepEqual(at(["0.0.0.0:+80"], "80"), refused("0.0.0.0:80"));
  assert.deepEqual(at(bad), {
    tag: "Listen",
    address: "0.0.0.0:99999",
    message: "the HttpServer entry's port is no port number",
  });
  for (const entry of ["localhost:8080", "127.0.0.01:8080", "[fe80::1%en0]:8080"]) {
    const result = createGrant({ HttpServer: [entry] }).listenAddress();
    assert.equal(!result.ok && result.error.tag, "Listen", entry);
  }
});
