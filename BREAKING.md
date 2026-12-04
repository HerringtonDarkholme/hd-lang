# Breaking Changes

Changes to hd that can make existing hd code, an `hd.toml`, an `hd`
command line or a program's output stop working or change meaning.
APIs of the Rust crates under `crates/` do not count.

The newest version is first, and `Unreleased` is what main has since the
last release. Each entry says what breaks, shows before and after where
code changes, and how to migrate.

## What Counts

- **Language:** syntax, typing, ownership or evaluation rules, and new
  limits.
- **Standard library:** a removed or renamed item, a changed signature,
  or a changed behaviour or message that callers can observe.
- **Command line and packages:** flags, exit statuses, output formats,
  `hd.toml` keys, and package or cache layouts a user keeps.

A bug fix counts only when correct code could rely on the old
behaviour. A spec rule that moves or gets a new ID without a behaviour
change does not count.

## Adding An Entry

A commit that makes a breaking change adds its entry under `Unreleased`
in the same commit. A commit that retires a spec rule without breaking
anything says so with a `Breaking: none (<reason>)` trailer.

## Unreleased

### Repository web-build tooling runs through hd (#2514)

- **Breaks:** direct invocations or imports of the removed
  `scripts/build-web-compiler.ts`.
- **Before:** `node scripts/build-web-compiler.ts`.
- **After:** `bash scripts/hd-tools.sh build-web-compiler`, using an existing
  Wasmtime-enabled hd SDK (CI pins v0.0.8). `pnpm run build:web-compiler`
  remains the package entry point.
- **Migrate:** use the hd task for builds. Asset paths and gzip-size helpers
  used by the browser tests are exported by `host/web-build.ts`.

### A const string is limited to 64 KiB (50042540f2)

- **Breaks:** a constant whose string value is longer than 65,536 bytes
  now fails to compile with `const-evaluation-failed`, "the value is
  longer than 65536 bytes". This includes a value built by `+` from
  other constants.
- **Migrate:** keep long text out of constants, for example by reading
  it from a file at run time.

### `TimeError.OutOfRange` has a new message (0e1d582ce8)

- **Breaks:** code or tests that compare the error's text.
- **Before:** "timestamp is outside the i64 millisecond range"
- **After:** "the value is outside the supported range"
- **Migrate:** match on the `TimeError.OutOfRange` variant, not on its
  text.

### Module path case folding follows Rust std (d54e05c5b4)

- **Breaks:** only module names that differ by Unicode case in ways
  where the full case-folding table and
  `to_lowercase().to_uppercase().to_lowercase()` disagree. Two such
  names may now collide where they did not, or the reverse.
- **Migrate:** rename one of two module paths that `hd check` reports
  as a case collision.

## v0.0.8 — 2026-12-03

This file started after v0.0.8. Only that release's clearest breaking
change is listed here; CHANGELOG.md lists every spec rule it retired.

### `split`, `lines` and `split_whitespace` return iterators (#2539)

- **Breaks:** code that indexes, measures or mutates the result as a
  list: `.len()`, `[i]`, `.get(i)`, `.pop()`, `.iter()`, or a
  `List[string]` annotation.
- **Before:** `parts := line.split(",")` gave a `List[string]`.
- **After:** it gives an iterator (`Split`, `Lines`, `SplitWhitespace`).
- **Migrate:** collect where a list is needed:

  ```hd
  parts := line.split(",").collect::[List[string]]()
  ```

  A `for` loop over the result, `.enumerate()`, `.map(...)`, `.count()`
  and `.take(n)` work unchanged without the `.iter()`.
