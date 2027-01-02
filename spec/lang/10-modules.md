# Modules

Status: language specification draft.

This chapter defines modules, packages, the prelude, program initialization,
entry points, and the Wasm boundary.

1. r[module.kind.module] Modules organize names by source path.
2. r[module.kind.package] Packages organize compilation, dependencies, and Wasm artifacts.

```hd complete
fn demo(text: string) -> List[string]:
    text.trim().split(" ").collect()   # names resolve through modules
```

## Package Manifest

An hd-lang package has an `hd.toml` manifest:

```toml
[package]
name = "my_app"

[source]
root = "src"

[dependencies]
billing = "github.com/acme/billing@1.2.0"
```

1. r[module.manifest.file] An hd-lang package has an `hd.toml` manifest.
2. r[module.manifest.source-root] The default source root is `src`.
3. r[module.manifest.dependency] The language-level use model assumes that the manifest maps each dependency name to one resolved package.
4. r[module.manifest.no-registry] There is no package registry. A dependency is fetched from the version control repository that its host path names.
5. r[module.manifest.targets] A package may have a library, executables, or both.
6. r[module.manifest.no-features] A manifest declares no optional features, and source has no conditional compilation.
7. r[module.manifest.no-user-flags] A manifest declares no user-defined build flags. A configured callable instead checks both bodies by [`annot.cfg.checked`](14-annotations.md#r-annot.cfg.checked).

`@cfg` is not source exclusion or a package feature. Both declarations remain
present and checked, and the closed build profile selects one body only after
checking.

> **Why.** Source never names where a dependency comes from, so moving to
> version control hosts changes no `use` line. One build per package
> version keeps one interface per version.

See also: [Tooling, ABI, And Unsupported Extensions](#tooling-abi-and-unsupported-extensions),
[Command Line](../cli/command-line.md) for executables, tasks, and package mode.

### Dependency Requirements

A **dependency requirement** maps a dependency key to a host path and a
minimum version:

```toml
[dependencies]
json = "github.com/acme/json@2.1.0"
json_v1 = "github.com/acme/json@1.9.0"
lint = "github.com/acme/tools/lint@2.3.0"
billing = "git.example.com/shop/billing.git@0.4.2"
pdf = "github.com/acme/pdf@0.4.1-0.20260912081500-3f2c9e1a7b6d"
```

1. r[module.dep.key-name] Each key of `[dependencies]` and `[dev-dependencies]` names one dependency, which source writes as `dep.NAME`. `NAME` is the key with each `-` replaced by `_`, so the key `my-app` is `dep.my_app`.
2. r[module.dep.key-name.collision] Two keys of one manifest whose `NAME`s are equal, such as `my-app` and `my_app`, are an error. Error: `invalid-requirement`.
3. r[module.dep.requirement-form] Each value is a dependency requirement `PATH@VERSION`, or a [path requirement](#r-module.path-dep.form) on a local package. A dependency requirement is a host path, `@`, and a version or pseudo-version without a leading `v`.
4. r[module.dep.path-manifest-only] A host path appears only in the manifest. Source names a dependency only through its key.
5. r[module.dep.identity] A resolved package's identity is its host path and its [compatibility line](#r-module.version.line).
6. r[module.dep.no-self-path] A manifest does not state its own host path. A fetched package's host path is the one that the dependency requirement which fetched it names.
7. r[module.dep.two-lines] Two compatibility lines of one host path are two dependencies with two keys, as `json` and `json_v1` above.
8. r[module.dep.one-key-per-line] Two keys of one manifest that name the same host path and compatibility line are an error, since one package would then have two names. Error: `invalid-requirement`.
9. r[module.dep.no-major-suffix] A host path carries no major-version suffix such as `/v2`.

> **Why.** Go puts `/v2` in the path because its imports repeat the path.
> In hd, source says `dep.json`, so a second key tells two lines apart, and
> a major upgrade edits one manifest line.

### Host Paths

A host path names a repository, and optionally a package directory inside
it:

| Host | Repository part | Example |
| --- | --- | --- |
| `github.com` | the host, an owner, and a repository segment | `github.com/acme/json` |
| any other host | the path up to a segment that ends in `.git` | `git.example.com/shop/billing.git` |

1. r[module.repo.github] `github.com` is the one known host. On it, the first three segments, the host, an owner, and a repository, name the repository.
2. r[module.repo.git-suffix] On any other host, the repository part must end with a segment that ends in `.git`.
3. r[module.repo.no-discovery] The toolchain never fetches a web page to discover a repository, as Go's `go-import` meta tag does.
4. r[module.repo.subdirectory] Segments after the repository part name the directory that holds the package. One repository may hold several packages this way.
5. r[module.repo.credentials] A private repository is fetched with git's own credentials, such as its credential helpers and SSH keys.
6. r[module.repo.no-stored-credentials] The toolchain stores no credentials.

```toml
[dependencies]
json = "github.com/acme/json@2.3.0"
billing = { path = "../billing" }
```

### Versions

A package's versions are the git tags of its repository:

| Package | Tag | Version in a dependency requirement |
| --- | --- | --- |
| at the repository root | `v2.3.0` | `2.3.0` |
| in the subdirectory `lint` | `lint/v2.3.0` | `2.3.0` |
| an untagged commit after `v0.4.0` | none | `0.4.1-0.20260912081500-3f2c9e1a7b6d` |

1. r[module.version.tag] A version is a git tag `vMAJOR.MINOR.PATCH`, with an optional SemVer 2.0.0 pre-release suffix.
2. r[module.version.tag-prefix] A package in a subdirectory uses tags prefixed with that subdirectory's path and `/`, such as `lint/v2.3.0`.
3. r[module.version.tag-only] The tag is the only version. A manifest does not state its own package's version.
4. r[module.version.pseudo] A **pseudo-version** names one untagged commit. Its form depends on the closest earlier tag of the package, as the table below shows. The closest earlier tag is the greatest version tag, with the package's tag prefix, among the commit's ancestors, as Go chooses it.
5. r[module.version.pseudo.commit] In a pseudo-version, `TIME` is the commit's UTC time as `yyyymmddhhmmss`, and `HASH` is the first 12 hexadecimal digits of the commit hash.
6. r[module.version.order] Versions, pseudo-versions included, are ordered by SemVer 2.0.0 precedence.
7. r[module.version.line] The **compatibility line** of a version is its major number when the major is at least 1, and `0.MINOR` when the major is 0.
8. r[module.version.pseudo.release] A tagged version's manifest may require a pseudo-version.
9. r[module.version.no-bare-path-release] A tagged version's manifest must not hold a path requirement that carries no version. Fetching such a version is an error, and the toolchain does not tag one. Error: `invalid-requirement`.
10. r[module.version.tag-missing] A dependency requirement whose version is not a pseudo-version, and whose package has no tag for that version, is an error. So `lint = "github.com/acme/tools/lint@2.4.1"` is an error when the repository has no tag `lint/v2.4.1`. Error: `unknown-version`.
11. r[module.version.no-fallback] The toolchain never falls back to an untagged commit or to a nearby version in place of a missing tag.
12. r[module.version.pseudo-missing] A pseudo-version whose `HASH` names no commit of the package's repository, or whose `TIME` is not that commit's time, is an error. A missing tag is an error too. Error: `unknown-version`.
13. r[module.version.pseudo-missing.no-fallback] The toolchain never falls back to another commit or version in place of such a pseudo-version.

Pseudo-versions take Go's three forms:

| Closest earlier tag | Pseudo-version |
| --- | --- |
| none | `0.0.0-TIME-HASH` |
| a release `vX.Y.Z` | `X.Y.(Z+1)-0.TIME-HASH` |
| a pre-release `vX.Y.Z-PRE` | `X.Y.Z-PRE.0.TIME-HASH` |

> **Note.** A pseudo-version is a pre-release, so it orders below the
> release it precedes, and pseudo-versions of one base order by time.

> **Why.** A requirement names one exact release, so a typo or a deleted
> tag fails the build rather than silently choosing other code. Go reports
> the same case as `unknown revision`, and rejects a pseudo-version that
> does not match its commit. The error is `unknown-version`, by
> [`cli.dep.unknown-version`](../cli/command-line.md#r-cli.dep.unknown-version).

```sh
git tag v2.3.0        # version 2.3.0 at the repository root
git tag lint/v2.3.0   # version 2.3.0 of the package in lint/
```

### Version Selection

Selection is **minimal version selection**: each dependency requirement is
a minimum, and the build uses the largest minimum stated for each package:

| Manifest | Requires |
| --- | --- |
| the root package | `json@2.1.0`, `billing@1.4.2` |
| `billing` 1.4.2 | `json@2.3.0` |
| selected | `json` 2.3.0, `billing` 1.4.2 |

1. r[module.select.minimum] A dependency requirement states a minimum. Its version, or any later version in the same compatibility line, satisfies it.
2. r[module.select.reach] Selection starts at the root package, or at every member of a workspace, and reads the manifest of each version that a dependency requirement reaches.
3. r[module.select.dev-dependencies] Selection reads the dev dependencies of the root package or workspace members only. A dependency's dev dependencies are never read.
4. r[module.select.largest] For each host path and compatibility line, the selected version is the largest minimum that any reached manifest states.
5. r[module.select.one-per-line] A package graph therefore holds at most one version per compatibility line. Two lines of one host path may coexist as two packages.
6. r[module.select.no-lock] The manifests alone determine the selection. There is no lockfile of versions.
7. r[module.select.path] Selection also reads the manifest of each package that a [path requirement](#r-module.path-dep.form) reaches, from the root package, a member, or another such package. Its dependency requirements join the selection.

> **Note.** A package that a path requirement reaches is a dependency. So
> its dev dependencies are never read, by
> [`module.select.dev-dependencies`](#r-module.select.dev-dependencies),
> unless it is also a member of the workspace.

> **Why.** Selection reads only the manifests of versions someone names,
> which needs no registry index. A new tag reaches no build until some
> manifest names it.

```toml
[dependencies]
json = "github.com/acme/json@2.1.0"   # a minimum: 2.3.0 may be selected
```

### Integrity

A committed `hd.sum` file is what makes a fetched dependency trusted.

1. r[module.sum.records] A root package or workspace has an `hd.sum` file beside its manifest, recording selected source trees, manifests, and downloaded release assets.
2. r[module.sum.committed] `hd.sum` is kept under version control with the manifest.
3. r[module.sum.mismatch] A fetched tree whose hash differs from its `hd.sum` entry is an error. It is never only a warning. Error: `sum-mismatch`.
4. r[module.sum.only] `hd.sum` is the only integrity source. A build must not require a checksum log, a proxy, or any service besides the repository hosts.
5. r[module.sum.path] `hd.sum` holds no line for a package that a path requirement reaches, neither for its tree nor for its manifest. Its files are local and are never fetched.

6. r[module.sum.asset-line] An asset line is `HOST_PATH@VERSION/native/ASSET sha256:HASH`, where HASH is the asset's SHA-256 as 64 lowercase hexadecimal digits.
7. r[module.sum.asset-name] ASSET is one nonempty filename of ASCII letters, digits, `.`, `_`, and `-`, excluding `.` and `..`.
8. r[module.sum.asset-first] The first release download trusts its `SHA256SUMS` entry and records the verified asset hash in the consumer's `hd.sum`.
9. r[module.sum.asset-pinned] Every later download must match that asset's existing `hd.sum` entry. Error: `sum-mismatch`.
10. r[module.sum.asset-diagnostic] An asset hash mismatch names the asset in its diagnostic.
11. r[module.sum.asset-order] Within a package version, asset lines follow its tree and manifest lines, ordered lexicographically by asset filename.

> **Why.** hd runs no paid servers. A checksum log or a caching proxy may
> be added later only if it needs no infrastructure, or reuses free public
> infrastructure.

```sh
hd fetch     # fetch every selected version the cache lacks
cat hd.sum   # one hash per selected version; a mismatch is rejected
```

### Workspaces

A workspace builds several packages of one repository as one graph.

1. r[module.workspace.definition] A **workspace** is a set of packages that one workspace manifest, an `hd.toml` at the workspace root, lists as members.
2. r[module.workspace.committed] The workspace manifest may be kept under version control, so every checkout builds the same graph.
3. r[module.workspace.selection] Selection runs once for the whole workspace, so all members use the same selected versions.
4. r[module.workspace.sum] A workspace has one `hd.sum`, beside its workspace manifest.
5. r[module.workspace.no-host-path] A member does not require another member by host path.
6. r[module.workspace.fetched-member] A fetched package may require a member's host path. Selection then treats that host path as any other and fetches the selected version, which is a package separate from the local member.
7. r[module.workspace.fetched-member.two] The build then holds two packages, the local member and the fetched version. Neither stands in for the other.

> **Note.** A workspace is optional. It shares one selection and one
> `hd.sum` among its members; a [path requirement](#path-requirements)
> works with or without one.

> **Why.** A member states no host path
> ([`module.dep.no-self-path`](#r-module.dep.no-self-path)), so nothing
> ties it to a fetched version of the same repository. Cargo likewise
> treats a path source and a git source of one crate as two packages.

```toml
[workspace]
members = ["libs/ui", "libs/shared"]
```

### Path Requirements

A path requirement names a local package by its directory, in a workspace
or outside one:

```toml
[dependencies]
billing = { path = "../billing" }
ui = { path = "../ui", version = "0.4.2" }
json = "github.com/acme/json@2.1.0"
```

1. r[module.path-dep.form] A **path requirement**, `{ path = "DIR" }`, names the package in the directory `DIR`, relative to the requiring manifest's directory.
2. r[module.path-dep.any-package] `DIR` may hold any local package. It need not be a member of the requiring package's workspace, and neither package needs a workspace.
3. r[module.path-dep.no-package] A path requirement whose `DIR` holds no manifest that declares a package is an error. Error: `invalid-requirement`.
4. r[module.path-dep.root-selection] The selection and `hd.sum` of the root package, or of its workspace, hold for every package that a path requirement reaches. That package's own `hd.sum` and workspace are not read.
5. r[module.workspace.path-version] A path requirement may also carry a version, as in `{ path = "../ui", version = "0.4.2" }`.
6. r[module.workspace.path-version.locally] When the requiring package is built from local files, such a requirement names the package at its path. This covers a build in its workspace or in a checkout of its repository. The requirement's version is not used.
7. r[module.workspace.path-version.fetched-version] In a fetched version of the requiring package, `path` is ignored, and the requirement is a dependency requirement on `version`.
8. r[module.workspace.path-version.fetched-host] Its host path comes from the host path by which the requiring package was fetched, as [`module.dep.no-self-path`](#r-module.dep.no-self-path) gives every fetched package its host path.
9. r[module.path-dep.fetched-outside] In a fetched version, a path requirement whose `DIR` lies outside the repository is an error, since no host path names that directory. Error: `invalid-requirement`.

> **Note.** A package whose path requirements all carry a version is
> released without a manifest edit, by
> [`module.version.no-bare-path-release`](#r-module.version.no-bare-path-release),
> as Cargo's
> [multiple locations](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html#multiple-locations)
> allow. A package with a bare path requirement must name the other package
> by dependency requirement in its release manifest.

> **Why.** A path requirement is for local development, as Cargo's
> [path dependencies](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html#specifying-path-dependencies)
> are. Cargo records no checksum for a path dependency, and builds it with
> the root's lockfile, never its own. A workspace only adds a shared
> selection and `hd.sum`.

### Toolchain Version

A manifest states which toolchain versions can build its package.

1. r[module.toolchain.minimum] A manifest may state a minimum toolchain version, which is also its minimum `std` version.
2. r[module.toolchain.graph-minimum] A build whose toolchain is older than the minimum of any package in the selected graph is an error. Error: `toolchain-too-old`.
3. r[module.toolchain.pin] Only a root manifest may pin one exact toolchain version.
4. r[module.toolchain.no-editions] There are no language editions.

```toml
[package]
name = "shop"
hd = "0.2.0"   # the minimum toolchain that builds this package
```

## Path-Inferred Modules

A source file's path relative to the source root determines its module name:

```text filesystem-layout
src/user/types.hd    # user.types
src/user/service.hd  # user.service
```

1. r[module.path.name] A source file's path relative to the source root determines its module name.
2. r[module.path.no-declaration] There is no `module` or `package` declaration in source.

### Directory Modules

A directory is itself a module only when it contains `mod.hd`:

```text filesystem-layout
src/user/mod.hd      # user
src/user/types.hd    # user.types
```

1. r[module.path.directory] A directory is itself a module only when it contains `mod.hd`.
2. r[module.path.mod-file] `mod.hd` is the directory module's source file and public index.
3. r[module.path.no-child-import] Child modules are not brought automatically into the parent.
4. r[module.path.no-parent-scope] Parent declarations are not implicitly visible in children.
5. r[module.path.no-std-child-import] `std` follows the same rule. A std module that wants to expose a child module's items re-exports them with `pub use`. After `use std.testing`, the path `testing.arbitrary.x` is an error. Error: `unknown-import`.

```text mixed lang/modules/path-inferred-modules/std-child-path-through-parent.hd
use std.testing

fn make(x: testing.arbitrary.With) -> i32:  # error: unknown-import
    0
```

### Root Files

Two files directly under the source root have fixed roles:

| File | Role |
| --- | --- |
| `src/lib.hd` | the package root module, which `pkg` names |
| `src/main.hd` | the [default executable](../cli/command-line.md#r-cli.exe.default-main)'s entry, its own program |

1. r[module.path.lib-file] `lib.hd` directly under the source root, `src/lib.hd`, is the package root module. Its public declarations are what `pkg.{X}` names, and what a dependent names through its dependency key.
2. r[module.path.lib-index] `src/lib.hd` is the root's public index, as a directory's `mod.hd` is the directory's.
3. r[module.path.main-file] `main.hd` directly under the source root, `src/main.hd`, is an entry module and its own program, never part of the package's library.
4. r[module.path.main-no-use] A use of `src/main.hd` from another module is an error. Error: `unknown-module`.
5. r[module.path.lib-only-root] `src/lib.hd` is the only root file of a package's library; the source root itself is never a directory module.
6. r[module.path.no-root-mod] A `mod.hd` directly under the source root, `src/mod.hd`, is an error, and its message suggests renaming it `src/lib.hd`. Error: `reserved-module-name`.
7. r[module.path.lib-target] A package has a library exactly when it has `src/lib.hd`.
8. r[module.path.executable-only] A package without `src/lib.hd` is executable-only: no dependent can use its modules.
9. r[module.path.no-lib-dependency] Depending on a package that has no library is an error. Error: `invalid-requirement`.
10. r[module.path.reserved-pkg] A module named `pkg` directly under the source root, as `src/pkg.hd` or `src/pkg/mod.hd`, is an error. `pkg` names the root module. Error: `reserved-module-name`.

```text filesystem-layout
src/lib.hd     # the package root module
src/mod.hd     # invalid: rename it src/lib.hd
src/pkg.hd     # invalid: pkg names the package root module
```

> **Note.** `src/main.hd` reaches the library's declarations through
> `pkg` or `self`, as in `use self.{Config}`.

> **Why.** One root file per role, as in Cargo: `src/lib.rs` makes the
> library, and `src/main.rs` the default binary. `pkg` is reserved as
> Rust reserves `crate`, so a module never shares the root's name.

### Module Identity

1. r[module.path.unique] Two files must not map to the same module identity. Error: `duplicate-module-name`.
2. r[module.path.case-source] Case sensitivity of module paths is defined by the source language rather than the host filesystem, by the rules below.
3. r[module.path.identifier] Every non-`mod.hd` path component used in a module identity must be an NFC Unicode identifier under the source identifier rules. Error: `invalid-module-path`.
4. r[module.path.case-sensitive] Module identities are case-sensitive.
5. r[module.path.case-collision] Reject a package if two source paths collide after the following transformation of each module path component. Convert to lowercase, then uppercase, then lowercase again, then normalize to NFC. This holds even when the host filesystem could distinguish the paths. Error: `duplicate-module-name`.
6. r[module.path.suffix] The final `.hd` suffix and the special filename `mod.hd` are lowercase and case-sensitive.
7. r[module.path.unicode-version] The compiler applies the declared Unicode data version from the lexical rules to path validation. The case conversion of the collision check uses the Unicode version of the toolchain the compiler is built with.

> **Why.** Checking paths this way rejects ambiguous module names before
> host filesystem case behavior can change the module graph.

```text filesystem-layout
src/user/types.hd    # user.types
src/User/types.hd    # a different module: identities are case-sensitive
```

### Test Modules

A file whose name ends in `_test.hd` is a test module, and the test root
holds integration tests:

```text filesystem-layout
src/billing.hd         # billing
src/billing_test.hd    # billing_test, a test module
tests/checkout.hd      # an integration test program, with no module path
tests/common/mod.hd    # a shared test module, reached as self.common
```

1. r[module.test.module] A source file whose name ends in `_test.hd` is a **test module**, such as `src/billing_test.hd`, whose module is `billing_test`.
2. r[module.test.integration] An **integration test module** is a module under the package's test root, which is `tests` by default.
3. r[module.test.code] **Test code** is a package's `tests:` blocks, test modules, and integration test modules. Only a test build, such as `hd test` makes, compiles it.
4. r[module.test.code.doc] The package's [doc tests](#doc-tests) are test code too.
5. r[module.test.module.view] A test module is otherwise an ordinary module of its package: it sees public declarations package-wide and may use other test modules.
6. r[module.test.module.import] Seeing a public declaration means a test module may import it: the declaration is in its scope only through a `use`, as for any module.
6. r[module.test.integration.view] An integration test module sees the package as a dependent package does: its public declarations, built without its test code.
7. r[module.test.integration.program] Each file directly under the test root, such as `tests/checkout.hd`, is an **integration test program**. Its test cases see only the modules it uses, and each runs in a fresh program instance ([`module.testing.instance`](#r-module.testing.instance)). No integration test program sees another's state.
8. r[module.test.integration.shared] A module in a subdirectory of the test root, such as `tests/common/mod.hd`, is a **shared test module**. Every integration test program of the package may use it.
9. r[module.test.integration.beside-directory] A file directly under the test root beside a directory of the same name, such as `tests/common.hd` beside `tests/common/`, is an error. It has no fix-it, and its message names the file's target, `tests/common/mod.hd`. Error: `duplicate-module-name`.
10. r[module.test.integration.program-use] A use of an integration test program from another module is an error. Error: `unknown-module`.
11. r[module.test.integration.shared-copy] Each integration test program gets its own copy of the shared test modules it uses, so their top-level statements run once per program.
12. r[module.test.integration.shared-unused.lint] Lint reports an unused shared-test declaration only when no integration test program uses that declaration.
13. r[module.test.integration.pkg-root] In an integration test module, the `pkg` root names the package's library modules, each with only its public declarations.
14. r[module.test.integration.self-shared] An integration test program uses a shared test module through `self`, as in `use self.common` for `tests/common/mod.hd`.
15. r[module.test.no-tests-root] There is no `tests` use root: test code reaches the test root only through `self` and `super`. A use path that starts with `tests` is an error. Error: `unknown-module`.
15. r[module.test.integration.no-path] Integration test programs and shared test modules are not modules of the package. They have no module path, so a library module such as `src/tests/checkout.hd` never clashes with `tests/checkout.hd`.
16. r[module.test.no-tests-block] A test module or an integration test module must not contain a `tests:` block. Error: `misplaced-tests-block`.
17. r[module.test.dev-dependency] A **dev dependency** is a dependency that the manifest declares in `[dev-dependencies]`. Test code may use it, and a dependent package never sees it.
18. r[module.test.non-test-use.test-module] Non-test code that uses a test module is an error. Error: `test-only-use`.
19. r[module.test.non-test-use.dev-dependency] Code under the source root, other than test code, that uses a dev dependency is an error. Error: `test-only-use`.
20. r[module.test.cyclic-dev-unit] A dev dependency that itself depends on the package must not be used from a `tests:` block or a test module. Error: `cyclic-test-dependency`.
21. r[module.test.cyclic-dev-allowed] Integration test modules and [tasks](../cli/command-line.md#tasks) may use such a dev dependency.
22. r[module.test.dev-dependency.in-tests] A use inside a `tests:` block may name a dev dependency that does not depend on the package.

```hd fragment
# src/lib.hd of package shop, whose dev-dependency fx supplies sample data
fn order_count(lines: List[string]) -> usize:
    lines.len()

tests:
    use dep.fx.{sample_orders}
    use std.testing.assert_equal

    it("counts the sample orders"):
        assert_equal(order_count(sample_orders()), 2)
```

> **Why.** Each integration test program builds on its own, as each Cargo
> integration test is its own crate. So helpers go in a subdirectory such
> as `tests/common/`. A dev dependency that depends back would give a unit
> test a second copy of the package, whose types differ from the ones
> under test. An integration test sees only the one normal build. A test
> module is already test code throughout, so it holds its test cases at
> top level rather than in a `tests:` block.

> **Note.** A [task](../cli/command-line.md#tasks) may also use dev
> dependencies, and the `tasks` directory shares modules as the test root
> does, through `self`.

See also: [Test Blocks](02-grammar.md#test-blocks),
[Standard Testing](#standard-testing).

#### Doc Tests

A fenced `hd` block in a documentation comment is a test of its own, which
`hd test` compiles and runs:

```text complete lang/modules/path-inferred-modules/doc-test-passes.hd
# src/text.hd
## Turns a title into a URL slug: each space becomes a hyphen.
##
## ```hd
## use pkg.text.{slugify}
## use std.testing.assert_equal
##
## assert_equal(slugify("Ship It Now"), "Ship-It-Now")
## ```
pub fn slugify(title: string) -> string:
    let slug = ""
    for letter in title.chars():
        if letter == ' ':
            slug = "${slug}-"
        else:
            slug = "${slug}${letter}"
    slug
```

1. r[module.test.doc.block] Each fenced code block whose info string is `hd`, inside a [documentation comment](01-lexical-structure.md#documentation-comments) of a module under the source root, is a **doc test**.
2. r[module.test.doc.fence] A fence with any other info string, such as `text`, is not a doc test, and no build compiles its contents.
3. r[module.test.doc.program] Each doc test compiles as its own program, separately from the package's other test code. It holds one test case of its own, beside the cases of its `tests:` blocks.
4. r[module.test.doc.uses] A doc test's `use` declarations must come first in its block, and they are the uses of its program.
5. r[module.test.doc.body] The rest of the block, apart from its top-level declarations and `tests:` blocks, is the body of that test case. This works like a trailing block given to `it`.
6. r[module.test.doc.declarations] Top-level declarations in a doc test belong to its program's module. They are outside the test case's local scope. This holds for `struct`, `enum`, `trait`, `impl`, `fn` and `type` declarations, with their decorators.
7. r[module.test.doc.tests-block] A `tests:` block at the top level of a doc test's block is not an error. Its use declarations, declarations and test cases belong to the top level of the doc test's program, which is [test position](#r-module.testing.test-position). Its cases run with the doc test.
8. r[module.test.doc.misplaced-case] A test case registered in the body of a doc test's case is not in test position. Error: `misplaced-test-case`.
9. r[module.test.doc.view] A doc test sees the package as an integration test module does, by [`module.test.integration.view`](#r-module.test.integration.view) and [`module.test.integration.pkg-root`](#r-module.test.integration.pkg-root).
10. r[module.test.doc.relative] A use path in a doc test that starts with `self` or `super` is an error. Error: `unknown-module`.
11. r[module.test.doc.not-integration] A doc test is not an integration test module, and a rule for those applies to it only where this section cites the rule.
12. r[module.test.doc.requirements] The runner binds a doc test's requirements by [`module.testing.integration-row`](#r-module.testing.integration-row) and [`module.testing.integration-row.unbound`](#r-module.testing.integration-row.unbound), as for an integration test case.
13. r[module.test.doc.private-items] The documentation comment of a private declaration or member holds doc tests too, and they still see only the package's public declarations.
14. r[module.test.doc.compile-fail] A doc test that holds a line comment `# error: CODE` is a compile-fail doc test. It never runs, and it passes only when compiling it reports `CODE`.
15. r[module.test.doc.compile-fail.fails] A compile-fail doc test whose compilation reports no diagnostic with that code fails, including when it compiles.
16. r[module.test.doc.hidden] A line of a doc test whose first character is `\` is a **hidden line**. It compiles as the rest of the line after the `\` and one space, and [`hd doc`](../cli/command-line.md#r-cli.doc.example.hidden) hides it in HTML. A line that is only `\` is a hidden blank line.
17. r[module.test.doc.hidden.declaration] The rules above read a hidden line as the code it compiles as. Thus a hidden declaration is a declaration of the program's module by [`module.test.doc.declarations`](#r-module.test.doc.declarations).
18. r[module.test.doc.no-attributes] A doc test has no other attributes: no ignore option, and no comparison of its output.

A hidden line keeps setup out of the rendered example while the doc test still runs it, as `## \ fs := MemoryFs::new()` does. `\` is no hd token, so no hd line starts with it.

A compile-fail doc test shows a misuse that the compiler rejects:

```text complete lang/modules/path-inferred-modules/doc-test-compile-fail.hd
# src/slug.hd
## A URL slug. Its text is private, so every slug comes from `make_slug`.
##
## ```hd
## use pkg.slug.{make_slug}
##
## slug := make_slug("Ship It")
## _ := slug.text  # error: private-member
## ```
pub struct Slug:
    text: string

pub fn make_slug(title: string) -> Slug:
    let text = ""
    for letter in title.chars():
        if letter == ' ':
            text = "${text}-"
        else:
            text = "${text}${letter}"
    Slug { text: text }
```

> **Note.** A doc test is test code, so it may use the package's dev
> dependencies, by [`module.test.dev-dependency`](#r-module.test.dev-dependency).
> It checks output with `snapshot`, as in
> `snapshot(slugify("Ship It"), expect="Ship-It")`.

> **Note.** `hd_run!(command)` takes a `std.process.Command` and runs only in an integration test module
> ([`std-testing.hd-run.integration-only`](../std/testing.md#r-std-testing.hd-run.integration-only)),
> so a doc test that calls it is a `test-only-use` error.

> **Why.** A doc test checks an example as a reader would copy it, so it
> sees only what a dependent sees. Blocks on private items run too, as
> rustdoc runs them, so internal docs stay true. `snapshot` already
> compares output, so a block needs no output attribute.

See also: [Test Runs](../cli/command-line.md#test-runs), for how `hd test`
names, filters, and reports doc tests.

## Use Roots

Every absolute use path begins with one of these roots:

| Root | Names |
| --- | --- |
| `pkg` | the current package |
| `std` | the standard library |
| `dep.<name>` | a manifest dependency |

1. r[module.root.absolute] Every absolute use path begins with one of the roots in the table.
2. r[module.root.manifest] The package manifest distinguishes standard library, current package, and external dependency namespaces.
3. r[module.root.dep-prefix] Source syntax does not require a different prefix for each dependency beyond `dep.<name>`.
4. r[module.root.use-only] Only a use declaration may begin a path with a root. Only a use brings a module name into scope.
5. r[module.root.use-only.error] So an absolute path in an expression or a type, such as `std.time.s(seconds)` with no `use std.time`, is an error. Error: `unknown-name`.

```text mixed lang/modules/use-roots/absolute-path-in-expression.hd
fn timeout(seconds: i64) -> void:
    std.time.s(seconds)  # error: unknown-name
```

### Relative Uses

Relative use paths use `self` and `super`:

```text fragment lang/modules/use-forms/uses.hd|lang/modules/use-roots/relative-self-current.hd
# src/user/service.hd
use self.types.{Query}          # src/user/service/types.hd
use super.types.{User, UserId}  # src/user/types.hd
```

Relative lookup starts at the source file's own module, which `self`
names. A root file starts at its root instead:

| Source file | `self` | `super` |
| --- | --- | --- |
| `src/a.hd` | `a` | the package root namespace |
| `src/user/service.hd` | `user.service` | `user` |
| `src/user/mod.hd` | the `user` module itself | the package root namespace |
| `src/lib.hd`, `src/main.hd` | the package root namespace | an error |
| `tests/checkout.hd` | the test root | an error |

1. r[module.relative.keywords] Relative use paths use `self` and `super`.
2. r[module.relative.base.current] Except in a root file, relative lookup starts at the source file's own module, as the table shows. In `mod.hd`, that module is the directory module.
3. r[module.relative.root-file] A **root file** is `src/lib.hd`, `src/main.hd`, or an [integration test program](#r-module.test.integration.program). Relative lookup in a root file starts at its root. That is the package root for a file under `src`, and the test root for one under `tests`.
4. r[module.relative.self.current] `self` names the module where relative lookup starts, so `self.x` names its child module `x`.
5. r[module.relative.super] Each leading `super` moves to its parent.
6. r[module.relative.root-file.super] A `super` in a root file is an error. Error: `unknown-module`.
7. r[module.relative.example.nested] Consequently, from `src/user/service.hd`, `self.types` resolves to `pkg.user.service.types`, in `src/user/service/types.hd`, and `super.types` resolves to `pkg.user.types`, in `src/user/types.hd`.
8. r[module.relative.example.top-level] From `src/a.hd`, `self.x` resolves to `pkg.a.x`, in `src/a/x.hd`. A sibling `src/b.hd` is `super.b`, since `super` from a file directly under `src`, other than a root file, is the package root.
9. r[module.relative.example.mod-file] From `src/a/mod.hd`, `self.x` resolves to `pkg.a.x`, in `src/a/x.hd`, since `self` there is the directory module.
10. r[module.relative.example.main] From `src/main.hd` or `src/lib.hd`, `self.x` resolves to `pkg.x`, in `src/x.hd`.
11. r[module.relative.above-root] Moving above the package root is a compile-time error. Error: `unknown-module`.
12. r[module.relative.no-cross] Relative use paths cannot cross into `std` or a dependency. A relative path that names one is an error. Error: `unknown-module`.
13. r[module.relative.test-root.current] In an integration test module, relative lookup works as it does under `src`, with the test root in place of the package root. From `tests/checkout.hd`, a root file, `self.common.x` resolves to `tests.common.x`, in `tests/common/x.hd`.
14. r[module.relative.above-test-root] In an integration test module, a `super` that moves above the test root is an error. Error: `unknown-module`.

```text error-fragment lang/modules/use-roots/integration-super-above-test-root.hd|lang/modules/path-inferred-modules/integration-shared-use.hd
# tests/checkout.hd
use self.common.{expected}   # valid: tests/common/mod.hd
use super.common.{expected}  # error: unknown-module
```

> **Why.** `self` names the current module, as Rust's `self` does. A
> file's own child modules then live in the directory of the same name,
> and a sibling is always `super.NAME`. A root file, like a crate root,
> is where its tree starts, so it has no parent.

### Single-File Programs

A **single-file program** is one source file compiled with no package,
such as a script run on its own:

```text mixed lang/modules/use-roots/single-file-self-use.hd
use std.process.ExitCode  # valid: std is the one root it may use
use self.util.{helper}    # error: unknown-module
```

1. r[module.single-file.definition] A single-file program is one source file compiled with no package. It is its own entry module, and it may use only `std`.
2. r[module.single-file.roots] In a single-file program, a use path that starts with `pkg`, `dep`, `self`, or `super` is an error, reported at the use. Error: `unknown-module`.

> **Note.** The diagnostic says that the file is in no package, rather
> than that a name is unknown.

See also: [Single Files](../cli/command-line.md#single-files) for when `hd` compiles a
file as a single-file program.

## Use Forms

A use names a single public declaration or a module namespace:

```text fragment lang/modules/use-forms/uses.hd
use std.format.DebugWriter
use pkg.user.types
use pkg.user.types as user_types
```

A grouped use names selected public declarations:

```text fragment lang/modules/use-forms/uses.hd
use pkg.user.types.{User, UserId}
use dep.billing.types.{UserId as BillingUserId}
```

1. r[module.use.single] A use may name a single public declaration or a module namespace.
2. r[module.use.grouped] A grouped use names selected public declarations.
3. r[module.use.trailing-comma] Grouped uses may have a trailing comma.
4. r[module.use.no-wildcard] Wildcard uses are not supported. A wildcard use is an error. Error: `syntax-error`.
5. r[module.use.no-variant] Enum variants are members, not module declarations, and cannot be used directly. Error: `direct-variant-use`.
6. r[module.use.private-or-missing] Using a private or missing declaration is a compile-time error.
7. r[module.use.missing-name] A use that names a declaration which an existing module of `std`, `pkg`, or a dependency does not declare is an error. Error: `unknown-import`.
8. r[module.use.private-name] A use that names a declaration which its module declares without `pub` is an error. Error: `private-import`.
9. r[module.use.pub-grouped] Only the grouped form accepts a `pub` prefix. A `pub` single use is an error. Error: `syntax-error`.
10. r[module.use.facade] Public facades expose selected declarations and their own child modules.
11. r[module.use.whole-module] Use declarations introduce names for the whole module and are resolved before type checking.
12. r[module.use.ambiguous] A single use that names both a module and a declaration of its parent module, as `use pkg.words`, is an error. Error: `ambiguous-import`.
13. r[module.use.missing-module] A use path whose module `std`, `pkg`, or a dependency does not have is an error. So is a `dep` path naming no manifest dependency. Error: `unknown-module`.
14. r[module.use.facade.module] A module may re-export a child module of its own with `pub use M.{child}`, where `M` is the module itself. In this form a name of a child module names the module, even where `M` also binds a declaration of that name. Any other grouped name names a declaration. The child is then visible wherever `M` is ([Module Privacy](#module-privacy)). Unlike a `pub use` of a declaration, it binds no name in `M`.
15. r[module.use.facade.module.own] A `pub use` that names a child module of another module is an error. Error: `private-module`.

```text illustrative-pseudocode
# in package pkg: src/words.hd beside a root declaration words
use pkg.words  # ambiguous-import: rename the module or the declaration
```

A facade re-exports its own child modules by name:

```text filesystem-layout
# src/shop/mod.hd
pub use pkg.shop.{cart}         # valid: shop.cart is visible wherever shop is

# src/report.hd
use pkg.shop.cart               # valid: shop re-exports cart
use pkg.shop.{cart}             # error: unknown-import, cart is no declaration
pub use pkg.shop.{cart}         # error: private-module
```

```text error-fragment lang/modules/use-forms/wildcard-use.hd|lang/modules/use-forms/unknown-std-name.hd|lang/modules/use-forms/private-package-name.hd|lang/modules/use-forms/direct-variant-use.hd|lang/modules/use-forms/pub-path-only-use.hd
use std.testing.*                 # error: syntax-error
use std.text.{nope}               # error: unknown-import
use std.nowhere.{thing}           # error: unknown-module
use pkg.models.{Secret}           # error: private-import
use pkg.status.{Status.Queued}    # error: direct-variant-use
pub use std.testing.assert_equal  # error: syntax-error
```

> **Note.** A qualified name that reaches a declaration through a module
> name reports these codes too, by
> [`expr.name.qualified.private`](05-expressions.md#r-expr.name.qualified.private)
> and [`expr.name.qualified.missing`](05-expressions.md#r-expr.name.qualified.missing).

## Dependency Cycles

Sibling modules may use each other in a loop; other modules must not:

```text filesystem-layout
# src/shop/mod.hd
use pkg.shop.cart.{Cart}

pub fn open() -> Cart:
    Cart { size: 0 }

# src/shop/cart.hd: a loop with its parent, legal
use pkg.shop.{open}

pub struct Cart:
    pub size: i32
```

### Folders

Folders play no part in the [module graph](#module-graph). Which modules
are siblings follows from module paths alone, so `x.hd` and `x/mod.hd`,
which both name module `x` ([Directory Modules](#directory-modules)), have
the same siblings.

### Module Graph

1. r[module.cycle.edge] The **module graph** of a package has an edge from module `M` to a different module `N` when a use in `M` names `N`. A grouped use names `N` directly. A single use names `N` or a declaration it holds. The edge goes to `N` even when `N` only re-exports the name with `pub use`. So `use std.collections.Deque` is an edge to `std.collections`.
2. r[module.cycle.edge.no-pub-use] A `pub use` line makes no edge.
3. r[module.cycle.edge.namespace] A use that names a module itself, such as `use pkg.shop`, makes an edge to that module.
4. r[module.cycle.same-package] Only uses of the package's own modules make edges. Uses of `std` and of dependencies make none.
5. r[module.cycle.test-code] A use in [test code](#r-module.test.code) makes no edge.
6. r[module.cycle.sibling-group] The **sibling group** of module `P` is `P` and its child modules, whose paths are `P`'s path and one more segment. The package root module's group holds the top-level modules.
7. r[module.cycle.sibling-group.siblings] Modules are **siblings** when one sibling group holds them all. A parent is a sibling of its children, and children of one parent are siblings.
8. r[module.cycle.siblings] Modules that reach each other in the module graph, one strongly connected group, are an error unless one sibling group holds them all. Error: `module-cycle`.
9. r[module.cycle.package] The dependency graph of packages must be acyclic: a package that depends on itself, directly or through other packages, is an error. Error: `package-cycle`.

Two modules of different parents that use each other loop:

```text filesystem-layout
# src/billing.hd
use pkg.shop.cart.{total}

pub fn bill() -> i32:
    total()

# src/shop/mod.hd
pub use pkg.shop.{cart}

# src/shop/cart.hd
use pkg.billing.{bill}  # error: module-cycle

pub fn total() -> i32:
    3
```

A facade that re-exports a child's name makes no edge, so the child may use
the facade's own declarations:

```text filesystem-layout
# src/shop/mod.hd
pub use pkg.shop.orders.{order}

pub fn money() -> i32:
    100

# src/shop/orders/mod.hd: no loop, and shop.orders is a child of shop
use pkg.shop.{money}

pub fn order() -> i32:
    money()
```

A loop through a facade is no loop of the module graph, so its modules may
have different parents:

```text filesystem-layout
# src/text.hd
use pkg.collections.{Stack}

pub struct Builder:
    pub size: i32

# src/collections/mod.hd
pub use pkg.collections.stack.{Stack}

# src/collections/stack.hd
use pkg.format.{Writer}

pub struct Stack:
    pub writer: Writer

# src/format.hd
use pkg.text.{Builder}

pub struct Writer:
    pub builder: Builder
```

> **Why.** Every signature that another file sees is written out, so files
> are checked in parallel whatever their loops. The sibling rule keeps each
> loop that `use` lines write inside one parent and its children, the
> modules a reader finds together.

> **Note.** Shared declarations go in a module that the modules of the loop
> both use, below them.

### Folder Graph

Folders are not nodes of any graph; the [module graph](#module-graph)
decides which loops are allowed.

### Cycle Diagnostic

1. r[module.cycle.diagnostic.report] The `module-cycle` diagnostic is reported once for each strongly connected group of the module graph that no sibling group holds.
2. r[module.cycle.diagnostic.entry] Its module `u` is the group's first module in path order that is no sibling of some module of the group. Its module `v` is the first module in path order that is no sibling of `u`. Its edge is the last edge of a shortest path from `v` to `u`, and it is reported at that edge's `use` line.
3. r[module.cycle.diagnostic.shortest-loop] It must show a shortest path from `u` to `v` and then the path from `v` back to `u`, each edge with its `use` line.
4. r[module.cycle.diagnostic.group] It must show the number of modules in the group.
5. r[module.cycle.diagnostic.help] The help must identify declarations to move into a module both sides use. Take them from one displayed edge between non-sibling modules. Choose the `use` naming the fewest declarations. Break ties by preferring the reported edge, then the first shown.

```text illustrative-pseudocode
error: src/shop/cart.hd:1:1: module-cycle: modules that are not siblings use each other
  src/billing.hd:1:1: use pkg.shop.cart.{total}
  src/shop/cart.hd:1:1: use pkg.billing.{bill}
loop of 2 modules; only sibling modules may use each other in a loop
help: move `bill` out of `billing`, into a module both use
```

See also: [Use Declarations](03-names-and-scopes.md#use-declarations),
[Initialization Order](#initialization-order).

## Prelude

The **prelude** is the implicit scope of public standard-library names that
every module has:

| Origin module | Implicit names |
| --- | --- |
| `std.core` | `never`, `bool`, `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, `usize`, `f32`, `f64`, `char`, `string`, `void`, `List`, `Map`, `Any`, `AnyVal`, `AnyRef`, `Option`, `Result`, `panic`, `box` |
| `std.format` | `Display`, `Debug`, `debug`, `dbg` |
| `std.cmp` | `Eq`, `PartialOrd`, `Ord`, `Ordering` |
| `std.hash` | `Hash` |
| `std.iter` | `Iterator`, `Iterable`, `DoubleEndedIterator`, `ExactSizeIterator` |
| `std.console` | `Console`, `ConsoleError`, `println` |
| `std.testing` | `it`, `assert`, `assert_equal` |
| `std.task` | `Suspend` |
| `std.ops` | `Copy`, `Clone` |

1. r[module.prelude.iterator-trait] The prelude names `Iterator`, `DoubleEndedIterator`, and `ExactSizeIterator` name the corresponding cursor traits in `std.iter`. Their methods need no explicit trait import.

1. r[module.prelude.standard-surface] Every module implicitly has the public standard-library names in the table in scope, but for the `std.testing` row.
2. r[module.prelude.test-assertions] The names `it`, `assert`, and `assert_equal` are implicitly in scope only in [test code](#r-module.test.code): `tests:` blocks, test modules, and integration test modules.
3. r[module.prelude.test-only.outside] Outside test code, such a name is unknown, as an undeclared name is. Error: `unknown-name`.
4. r[module.prelude.fixed-uses] The prelude is equivalent to fixed `use` declarations.
5. r[module.prelude.no-authority] The prelude does not create ambient host authority.
6. r[module.prelude.no-shadow] A module declaration, use, type parameter, parameter, or local binding must not bind a prelude name to another declaration. Every conflict is an error. Error: `prelude-name-shadow`.
7. r[module.prelude.same-use] A `use` that names the same declaration the prelude already supplies, under the same name, is allowed and changes nothing.

```text mixed lang/modules/prelude/reimport-prelude-name.hd|lang/modules/prelude/prelude-shadow-renamed-use.hd|lang/modules/prelude/prelude-shadow-println-function.hd|lang/modules/prelude/prelude-shadow-console-parameter.hd|lang/modules/prelude/prelude-shadow-result-generic.hd|lang/modules/prelude/prelude-shadow-hash-local.hd
use std.hash.Hash                                    # ok: the prelude's Hash
use std.cmp.{Ordering as Display}                    # error: prelude-name-shadow

fn println() -> void: pass                           # error: prelude-name-shadow
fn consume(Console: i32) -> i32: Console             # error: prelude-name-shadow
fn identity[Result](value: Result) -> Result: value  # error: prelude-name-shadow

fn main() -> i32:
    let Hash: i32 = 42  # error: prelude-name-shadow
    Hash
```

```text mixed lang/modules/prelude/it-outside-test-code.hd
fn helper() -> void:
    it("outside test code"):  # error: unknown-name
        pass
```

> **Why.** Test code registers cases and checks assertions without
> repeated imports. A program built without its test code never reaches
> `std.testing` through the prelude. Implementer names stay explicit imports.

### Standard Names Outside The Prelude

1. r[module.prelude.imported] Standard traits outside this table are imported.
2. r[module.prelude.implementer-imports] `Hasher` from `std.hash` and `Poll`, `PollContext`, and `Waker` from `std.task` require explicit imports.
3. r[module.prelude.from-error] The conversion trait `std.convert.From` and the error trait `std.error.Error` are not prelude names.
4. r[module.prelude.own-from-error] A module may therefore declare its own `From` or `Error`.
5. r[module.prelude.question-from] Postfix `?` still finds the standard `From` without an import.
6. r[module.prelude.inspect-reference-api] Likewise `std.meta` declares `Inspectable` and `TypeId`, which code imports, as in `use std.meta.{Inspectable, TypeId}`.
7. r[module.prelude.error-inspectable] `std.error.Error` extends `Inspectable` without its users importing it.
8. r[module.prelude.function-items] `std.ops` declares the function type constructors `Fn` and `SuspendFn` and the marker trait `Tuple`, which code imports where it writes them, as in `use std.ops.{Fn, Tuple}`.
9. r[module.prelude.function-sugar] The function type sugar `fn(...) -> T` needs no import.
10. r[module.prelude.annotation-targets] `std.meta` also declares `Target`, `Annotate`, and `annotate`, which code imports to limit a fact type's [target kinds](14-annotations.md#target-kinds), as in `use std.meta.annotate`.
11. r[module.prelude.ops-literal-markers] `std.ops` declares `NumSuffix`, `num_suffix`, `StrPrefix`, `str_prefix`, and `Template`, which code imports to declare a literal function, as in `use std.ops.num_suffix` or `use std.ops.{Template, str_prefix}`.
12. r[module.prelude.no-literal-fn] The prelude supplies no literal suffix and no string prefix.
13. r[module.prelude.ops-operator-traits] `std.ops` also declares the [operator traits](05-expressions.md#operator-traits), and `Index` and `IndexSet`. Code imports one to name it, as in `use std.ops.Add`; operator syntax needs no import.
14. r[module.prelude.ops-call-traits] `std.ops` also declares `Apply` and `Update`, the traits of [callable values](05-expressions.md#callable-values). Code imports one to name it; `v()` and `v() = x` need no import.
15. r[module.prelude.num] `std.num` declares the [numeric traits](09-traits.md#numeric-traits) `Num`, `Integer`, and `Float`, which code imports, as in `use std.num.Num`.
16. r[module.prelude.ops-disposal-protocols] `std.ops` also declares `Disposable` and `AsyncDisposable`, the traits of [using bindings](06-control-flow.md#using-bindings). Code imports one to name it, as in `use std.ops.Disposable`; `using` and `using!` need no import.

```hd complete
use std.cmp.Eq

@derive(Eq)
struct Point:
    x: i32

fn same(a: Point, b: Point) -> bool:
    a == b   # Eq is available through the use
```

> **Note.** More standard names outside the prelude are stdlib tier.
> Examples are the string prefix [`r`](../std/text.md#raw-text-prefix) of
> `std.text`,
> [`FromIterator`](../std/iter.md#what-collect-builds) of `std.iter`, and
> [`Duration`](../std/time.md#duration) and its suffixes of `std.time`.

See also: [Conversion Trait](09-traits.md#conversion-trait),
[Function Type Constructors](07-functions.md#function-type-constructors),
[Error Trait](09-traits.md#error-trait),
[Literal Suffixes](05-expressions.md#literal-suffixes),
[Prefixed Strings](05-expressions.md#prefixed-strings),
[Runtime Type Identity](09-traits.md#runtime-type-identity).

### Collection Type Names

1. r[module.prelude.collections] The built-in collection types are `List` and `Map`.
2. r[module.prelude.capitalized] Like every nominal type outside the primitives, they are capitalized.
3. r[module.prelude.lowercase] The lowercase names `list` and `map` are not prelude names; they resolve like any other identifier.
4. r[module.prelude.lowercase-unknown] A type written `list[i32]` is therefore an error unless a declaration in scope supplies `list`. Error: `unknown-type`.

```text mixed lang/modules/prelude/lowercase-list-type.hd
fn count() -> i32:
    let values: list[i32] = [1, 2]  # error: unknown-type
    return 2
```

### Prelude Functions

1. r[module.prelude.panic] The prelude function `panic` has the signature `panic(message: string) -> never`.
2. r[module.prelude.println] The prelude function `println` has the signature `println[T < Display](value: T) -> void $ Console`.
3. r[module.prelude.it-function] The prelude function `it` is the test-case function that [Test Cases](#test-cases) specifies.
4. r[module.prelude.debug] The prelude function `debug` has the signature `debug[T < Debug](value: T) -> string`, as [Debug Trait](09-traits.md#debug-trait) specifies.
5. r[module.prelude.dbg] The prelude name `dbg` is the function that [Debug Printing](#r-module.dbg.declaration) declares.
6. r[module.prelude.box] The prelude name `box` is the function with the signature that [`ref.box.declaration`](13-values-and-references.md#r-ref.box.declaration) specifies, whose body the compiler supplies.

```hd complete
pub fn main() -> void $ Console:
    println("hi")   # prelude: no import needed
```

### Debug Printing

`dbg` prints values while a bug is being chased. It is a statement that
returns nothing:

```text complete lang/modules/prelude/dbg-prints-void.hd
# src/cart.hd
fn line_total(price: i32, qty: i32) -> i32:
    dbg(price * qty)  # prints src/cart.hd:2:5: price * qty = 1250
    price * qty + 50

fn check_order(id: i32, count: i32) -> bool:
    dbg(id, count)  # two lines, one per argument
    dbg()           # prints nothing: it has no argument
    id > 0 && count > 0
```

1. r[module.dbg.declaration] `std.format` declares `dbg` as `@track_caller pub fn dbg[Args < Tuple](values...: Args) -> void`, and the prelude supplies it. It is ordinary hd, and its body reads its call site as [Call-Site Locations](07-functions.md#call-site-locations) says.
2. r[module.dbg.check] A `dbg` call is checked by the plain call rules and the [vararg rules](07-functions.md#varargs). So `dbg()`, `dbg(x)`, and `dbg(a, b, c)` collect their arguments into `Args` as [`fn.vararg.collect.tuple-expr`](07-functions.md#r-fn.vararg.collect.tuple-expr) says. No rule gives `dbg` a type that the declaration does not.
3. r[module.dbg.tuple-argument] `dbg((a, b, c))` is a call with one argument, a tuple, as [`fn.vararg.no-auto-spread`](07-functions.md#r-fn.vararg.no-auto-spread) says. It prints one line for the tuple, where `dbg(a, b, c)` prints one line for each argument.
4. r[module.dbg.body.evaluate-first] A call evaluates every argument from left to right before the body runs. The body then prints the value of each element of `values` on a line of its own, as [Debug Values](#debug-values) says. It needs no `Debug` bound on any element type.
5. r[module.dbg.body.texts] The body prints what [`Location::caller_args()`](07-functions.md#r-fn.caller.accessor.args) knows of the call, as [Debug Lines](#debug-lines) says. A call whose arguments are all positional and whose texts are known knows each argument's source text. Any other call knows only the location.
6. r[module.dbg.body.value-site] A `dbg` used as a function value, as in `let show: fn((i32, string)) -> void = dbg`, binds the place that creates the value, as [`fn.caller.value`](07-functions.md#r-fn.caller.value) says. So its body prints each element of its one tuple argument on a line of its own, after that place's location.
7. r[module.dbg.body.root] The body prints nothing when `Location::caller().in_root_package()` is false. It tests this at run time, as [`fn.caller.root-package`](07-functions.md#r-fn.caller.root-package) says.
8. r[module.dbg.no-requirement] A `dbg` call needs no requirement and adds none to a row. It is valid in a pure function, in a [unit test](#r-module.testing.unit-row.anywhere), and in generic code.
9. r[module.dbg.not-behavior] What `dbg` prints is diagnostic output, not program behavior. It is not an effect, a replay does not record it, and tools that judge a program's output ignore it.
10. r[module.dbg.texts] `std.format` privately declares `@track_caller @intrinsic fn debug_texts[Args < Tuple](values: Args, columns: List[usize]) -> List[string]`, with only its body compiler-supplied. It returns the text of each element of `values` as [Debug Values](#debug-values) says, and is the one intrinsic of the `dbg` body.
11. r[module.dbg.texts.column] Element `i` of `values` is laid out as [`module.dbg.layout`](#r-module.dbg.layout) says. Treat its text as starting at column `columns[i]` of its line, or at the last column when `columns` is shorter.
12. r[module.dbg.printer.declaration] `std.format` privately declares `@intrinsic fn dbg_printer[T]() -> fn(T, *mut DebugWriter) -> void`, with only its body compiler-supplied.
13. r[module.dbg.printer.selection] `dbg_printer[T]()` selects an ordinary hd printer for `T` according to [Debug Values](#debug-values).
14. r[module.dbg.printer.structure] A selected structural printer uses the `Structure` derivation machinery without adding public trait implementations to `T`.
15. r[module.dbg.printer.algorithms] The selected printers perform traversal, labeling, delimiter rendering, and composite iteration in ordinary hd.

```text complete lang/modules/prelude/dbg-without-requirement.hd
fn total(prices: List[i32]) -> i32:
    let sum = +0
    for price in prices:
        sum = sum + price
        dbg(sum)  # valid: no Console in the row
    sum

fn show_all(pair: (i32, string)) -> void:
    dbg(pair...)                           # a line per element, after the location
    dbg(values=pair)                       # the same
    let show: fn((i32, string)) -> void = dbg
    show(pair)                             # a line per element, after the line above's location
```

```text mixed lang/modules/prelude/dbg-void-binding.hd
pub fn main() -> void:
    let x: i32 = dbg(1)  # error: type-mismatch
```

> **Why.** Rust's `dbg!` writes to standard error. A print added while
> chasing a bug must not change a function's signature, so `dbg` is the
> one way to print without `Console`. Its output is for the person
> debugging, so the program's behavior never depends on it. Returning
> nothing keeps `dbg` a plain statement: deleting it never changes a
> type.

#### Debug Lines

1. r[module.dbg.line] Each argument of a direct `dbg` call with positional arguments prints one line: the call's location, `: `, the argument's source text, ` = `, and its value.
2. r[module.dbg.line.bare] A call that has no per-argument source text, as [`module.dbg.body.texts`](#r-module.dbg.body.texts) says, prints one line for each element of `values`. The line holds the call's location, `: `, and the element's value.
3. r[module.dbg.location] The location is `FILE:LINE:COLUMN`: the file as diagnostics name it, and the line and column where the call begins.
4. r[module.dbg.stream] A `dbg` line goes to the program's debug output, which a program that `hd` runs writes to standard error. [Debug Output](../cli/command-line.md#debug-output) says where it goes in tests and the REPL.

```hd complete
fn demo(x: i32) -> i32:
    dbg(x)   # prints "FILE:LINE:COLUMN: x = 1" to standard error
    x * 2
```

#### Debug Values

1. r[module.dbg.value.debug] A value whose static type implements `Debug` prints as its `Debug` text, as [`debug`](#r-module.prelude.debug) returns it.
2. r[module.dbg.value.structural] A value of any other static type prints its structure, as the table below says. Each part prints by these same rules, so a part whose type implements `Debug` prints through it.
3. r[module.dbg.value.no-bound] Neither rule needs a trait bound, so every value prints.
4. r[module.dbg.value.source] A printed value is hd source wherever its parts have a source form, as [`std-format.debug.source`](../std/format.md#r-std-format.debug.source) specifies. So it pastes back as an expression that builds an equal value. A string prints as a string literal, and a char as a char literal.
5. r[module.dbg.value.generic] Inside generic code, a value whose static type mentions a type parameter prints through `Debug` when that type implements `Debug` under the bounds in scope. One such bound is `T < Debug`. Otherwise what it prints is implementation-defined.

| Rule | Static type | Prints |
| --- | --- | --- |
| r[module.dbg.value.data] Struct | a struct type | its name and each field with its name, private fields included, as `Point { x: 1, y: 2 }` |
| r[module.dbg.value.variant] Enum | an `enum` | its variant as hd source constructs it, qualified by the enum, with positional payloads first and named ones as `name=value`: `Shape.Dot`, `Shape.Pair(1, 2)`, or `Shape.Circle(radius=2.0)` |
| r[module.dbg.value.newtype] Newtype | a [newtype](04-type-system.md#newtypes) | its name and its base value, as `Meters(1.5)` |
| r[module.dbg.value.composite] Built-in composite | a list, map, tuple, `T?`, or `Result` | as its standard `Debug` implementation writes it, as `[1, 2]`, `{"a": 1}`, `(1, "a")`, `Option.Some(1)`, or `Result.Ok(1)` |
| r[module.dbg.value.function] Function | a function or closure | `<fn name(i32) -> i32>` when the argument names a function, else `<fn(i32) -> i32>` |
| r[module.dbg.value.trait-value] Trait value | a trait value, behind its reference | the trait it implements, as `<dyn Named>`; its concrete type is not shown |
| r[module.dbg.value.handle] Handle | a live runtime handle, such as a suspension | `<handle>` |
| r[module.dbg.value.reference] Reference | a `&T` or `&mut T` whose `T` does not implement `Debug` | the value it refers to, by these same rules, with no trace of the reference |

```text complete lang/modules/prelude/dbg-without-requirement.hd
struct Account:
    owner: string
    balance: i32  # private, and dbg shows it

fn audit(account: Account) -> Account:
    dbg(account)  # prints ...: account = Account { owner: "Ada", balance: 120 }
    account
```

> **Why.** A type should not need `Debug` before it can be inspected, and
> the person debugging needs every field. A type's own `Debug` still wins,
> so a type that hides a secret can print it masked.

#### Large Values

1. r[module.dbg.layout] A value prints on its line when the whole line fits in about 80 columns. Otherwise it prints over several lines, each field or entry on its own line and indented by its depth.
2. r[module.dbg.cycle.reference] A value that a reference refers to, and that is reached again through a cycle of references while it is being printed, prints `<cycle>`.
3. r[module.dbg.cycle.untracked] Other values, enums included, are not tracked, and print again each time they are reached.
4. r[module.dbg.limit.entries] A list or map prints at most its first 100 entries, then `… N more` for the N entries it leaves out.
5. r[module.dbg.limit.depth] A part nested more than 10 levels deep prints `…`.
6. r[module.dbg.limit.string] A string longer than 1000 characters prints its first 1000 characters, then `…`.

```hd complete
fn demo(items: List[i32]) -> void:
    dbg(items)   # over 100 entries: the rest print as … N more
```

> **Note.** The limits keep one `dbg` call of a large or cyclic value
> readable, and keep it from running without end. Every cycle passes through
> a reference, because a value holds no other value that refers back to it,
> so `<cycle>` still ends each one.

#### Release Builds And Dependencies

```sh
hd build --release   # error: dbg-in-release; the fix-it deletes the dbg statement
```

1. r[module.dbg.release] A reference to `dbg` in the user's own code, a call or a function value, is an error in a release build. Release is one of the [build profiles](04-type-system.md#integer-arithmetic). Error: `dbg-in-release`.
2. r[module.dbg.release.delete] The fix-it of a call deletes the whole `dbg(...)` statement. A reference that is not a call has no fix-it, because the code that uses the value must change.
3. r[module.dbg.release.debug-build] A debug or test build accepts a reference to `dbg` with no warning.
4. r[module.dbg.own-code] The user's own code is the root package, every member of its [workspace](#workspaces), and every package that a [path requirement](#path-requirements) reaches.
5. r[module.dbg.dependency] In a package fetched for a version requirement, a `dbg` call prints nothing in every build. It still evaluates its arguments, as [`module.dbg.body.evaluate-first`](#r-module.dbg.body.evaluate-first) says.
6. r[module.dbg.dependency.lint] A fetched package containing such a call produces one lint finding naming the package. Warning: `dbg-in-dependency`.
7. r[module.dbg.dependency.function-value] A function value referring to `dbg` in a fetched package follows the same suppression and warning rules as a direct call.

> **Why.** A `dbg` call is never meant to ship, so a release build stops
> it and its fix-it removes it. Removing a statement changes no types. A published package that forgot one must
> not print into its users' programs or break their release builds.

#### Debug Text Hint

1. r[module.dbg.debug-lint] An expression statement discarding prelude `debug` text produces a lint finding whose message suggests `dbg`. Warning: `unused-debug-text`.

```text mixed cli/lint-flow-advice/src/main.hd
fn trace(prices: List[i32]) -> void:
    debug(prices)  # warning: unused-debug-text
```

See also: [Debug Trait](09-traits.md#debug-trait),
[Debug Output](../cli/command-line.md#debug-output),
[Build Profiles](../cli/command-line.md#build-profiles).

### Console

The standard console surface includes:

```text type-fragment
trait Console:
    fn write_sync(&mut self, text: string) -> Result[void, ConsoleError]

    fn write_error_sync(&mut self, text: string) -> Result[void, ConsoleError]:
        self.write_sync(text)

pub enum ConsoleStream:
    Stdout
    Stderr
    Stdin

pub enum ConsoleError:
    Closed
    NotGranted(stream: ConsoleStream)
    Other(code: i32)
```

1. r[module.console.host-trait] `Console` is a host capability trait.
2. r[module.console.write-sync-ref.mutable] `write_sync` takes `&mut self`, so `Console` is a [mutable requirement trait](11-requirements-and-suspension.md#r-req.mut.trait-changing), `$.use(Console)` is a `&mut dyn Console` by [`req.ref.use.reference-values`](11-requirements-and-suspension.md#r-req.ref.use.reference-values), and a provider may record what it writes.
3. r[module.console.write-sync.never-suspends] `write_sync` and `write_error_sync` are not bang methods: a call never suspends. A host's provider may block the program until the stream takes the text.
4. r[module.console.write-error-sync.raw] `write_error_sync` writes its text unchanged to error output, which a host keeps apart from the output of `write_sync`.
5. r[module.console.write-error-sync.forwarding] The default `write_error_sync` body calls `write_sync` once with the same text.
6. r[module.console.error] `ConsoleError` is its standard boundary-safe error type, and `ConsoleError` implements `Display`.
7. r[module.console.error.coded-variants] `ConsoleError` is a public enum with `Closed`, `NotGranted(stream: ConsoleStream)`, and `Other(code: i32)`. It carries no host-made string.
8. r[module.console.println] Thus `println` is convenient to name but not a global host API. Each call must be covered by a `Console` requirement row or a lexical provider scope. Error: `missing-requirement`.
9. r[module.console.println-one-write-sync] `println(value)` calls the covering provider's `write_sync` once with `value.to_string()` followed by `"\n"` in the same string.
10. r[module.console.println-non-suspending] `println` stays non-suspending: a call of it is not a bang call and needs no driver context.
11. r[module.console.println-no-drive] `println` drives no suspension, so the forbidden contexts of [`block_on`](11-requirements-and-suspension.md#r-req.drive.block-on.signature) do not apply to it.
12. r[module.console.println-write-error.single] If the write returns `.Err(ConsoleError)`, `println` panics.
13. r[module.console.println-std] `println` is an ordinary function of the standard library's prelude.
14. r[module.console.println-panics] Its panics are ordinary panics that `std` raises, each with a message `std` defines. No panic category is specific to `println`.

15. r[module.console.write-sync.raw] `write_sync` writes its text unchanged, without adding a line ending.
16. r[module.console.write-sync.signature] `Console` declares `fn write_sync(&mut self, text: string) -> Result[void, ConsoleError]`.
17. r[module.console.write-error-sync.signature] `Console` declares `fn write_error_sync(&mut self, text: string) -> Result[void, ConsoleError]`.
18. r[module.console.error.closed-meaning] `Closed` reports a closed console stream.
20. r[module.console.error.not-granted-stream] `ConsoleStream` is a public unit enum with `Stdout`, `Stderr`, and `Stdin`; `NotGranted(stream)` reports access to that stream was not granted.
21. r[module.console.error.other-code] `Other(code)` reports another console failure by its signed host error code.

```text mixed lang/modules/prelude/println-without-console.hd
pub fn main() -> void:
    println("missing")  # error: missing-requirement
```

A function whose requirement row supplies `Console` may call `println`
directly:

```text type-fragment
fn greet() -> void $ Console:
    println("hello")
```

> **Note.** Custom console providers implement the library byte-writer methods too;
> see [Custom Providers](../std/console.md#custom-providers).

Code that must handle a console error calls `write_sync` directly:

```text complete lang/expressions/primary-expressions/write-line-suspending-call-argument.hd
pub fn main() -> Result[void, ConsoleError] $ Console:
    let mut console = $.use(Console)
    console.write_sync("done")
```

> **Why.** Rust's `println!` and Go's `fmt.Println` are synchronous, so
> every caller keeps its signature, and each may block on a full stream.
> Rust's `println!` also panics when the write to standard output fails.
> A console write completes at once on every host, so it carries no
> suspension. Separate writes avoid a concatenated string.

> **Note.** Non-blocking output for a server is a future buffered log
> writer, not `Console`.

> **Note.** `print`, `eprintln`, which writes through `write_error_sync`, and the
> input trait `ConsoleInput` are stdlib tier:
> [Console](../std/console.md) in `std.console`.

See also: [Driving A Stored Suspension](11-requirements-and-suspension.md#driving-a-stored-suspension),
[Mutable Providers](11-requirements-and-suspension.md#mutable-providers).

### Processes

`std.process` declares the host capability trait that starts a program, and the `Command` it takes.
The declarations below show their language-tier fields and variants.

> **Note.** Additional output settings and process errors belong to the
> stdlib tier: [Process](../std/process.md#standard-output-destinations).

```text type-fragment
pub struct Command:
    pub program: string
    pub args: List[string] = []
    pub env: List[(string, string?)] = []
    pub current_dir: Path? = .None
    pub stdin: string = ""
    pub env_cleared: bool = false

pub struct ProcessOutput:
    pub stdout: string = ""
    pub stderr: string = ""
    pub status: i32 = 0
    pub signal: i32? = .None
    pub program: string = ""

pub enum ProcessError:
    NotFound(program: string)
    PermissionDenied(program: string)
    NotGranted
    Other(message: string)
    Exited(output: ProcessOutput)

pub trait Process:
    fn run!(&mut self, command: Command) -> Result[ProcessOutput, ProcessError]
    fn status!(&mut self, command: Command) -> Result[i32, ProcessError]
```

1. r[module.process.decl-struct] `Process` is a host capability trait that `std.process` declares, with the struct types `Command` and `ProcessOutput` and the enum `ProcessError`. `run!` takes its `Command` as a value and returns a `ProcessOutput` value.
2. r[module.process.run-command] `run!(command)` starts the program named `command.program` as the rules below say, and completes when that program exits.
3. r[module.process.args-no-shell] Each item of `command.args` is one argument of the program. No shell reads the arguments, so no item is split, expanded, or unquoted.
4. r[module.process.environment-base] The child starts with the caller's environment when `command.env_cleared` is false, and an empty environment when it is true.
5. r[module.process.environment-edits] The host applies `command.env` in order: `(name, .Some(value))` sets the variable and `(name, .None)` removes it.
6. r[module.process.current-dir] With `.Some` in `command.current_dir`, the program starts in the specified directory. Resolve relative paths against the working directory of the program calling `run!`. With `.None`, start in that working directory. A missing directory gives `.Err(ProcessError.Other(message))` with a message naming the directory.
7. r[module.process.stdin] The program reads `command.stdin` from its standard input, and finds the end of its input after it.
8. r[module.process.named-output] When the program starts, `run!` returns `.Ok` of a `ProcessOutput` holding its stdout, stderr, exit status, and program name.
9. r[module.process.named-output-defaults] The fields `stdout`, `stderr`, and `program` of a `ProcessOutput` default to `""`, and `status` to 0.
10. r[module.process.nonzero-ok] A non-zero exit status is still an ordinary `.Ok` result; the caller reads it from `status`.
11. r[module.process.not-found-program] `run!` returns `.Err(ProcessError.NotFound(program))` when its provider has no program named `program`.
12. r[module.process.denied] It returns `.Err(ProcessError.PermissionDenied(program))` when the program exists but the operating system does not allow starting it.
13. r[module.process.not-granted] It returns `.Err(ProcessError.NotGranted)` when its provider refuses `program` because the program's run-time grant does not cover it.
14. r[module.process.other] It returns `.Err(ProcessError.Other(message))` when the program cannot start for any other reason, with a message that says why.
15. r[module.process.error-traits] `ProcessError` implements `Eq`, `Debug`, `Display`, and [`Error`](09-traits.md#error-trait).
16. r[module.process.mut-ref] `run!` takes `&mut self`, so `Process` is a mutable requirement trait, as `Console` is, `$.use(Process)` is a `&mut dyn Process`, and a provider may record what it runs.
17. r[module.process.names] `Process`, `Command`, `ProcessOutput`, and `ProcessError` are not prelude names; code imports them from `std.process`.
18. r[module.process.output-program] A provider fills `ProcessOutput.program` from the command's `program` field.
19. r[module.process.node.windows-launcher] A Windows Node host requires an explicit `processLauncher` path to an `hd` executable for its `Process` provider.
20. r[module.process.node.windows-no-launcher] Without that path, `run!` returns `.Err(ProcessError.Other(message))` with a message naming the missing `processLauncher`.
21. r[module.process.node.windows-job] The Windows Node host assigns a child to its Job before the child's first instruction.

> **Why.** The Job retains descendants after their parent exits, so cancellation
> can kill them. Standalone embeddings supply the launcher explicitly.


A scripted provider answers each program from a table:

```text complete lang/modules/prelude/process-scripted-provider.hd
use std.process.{ChildProcess, Command, Process, ProcessError, ProcessOutput}

struct ScriptedProcess:
    outputs: Map[string, ProcessOutput]

impl Process for ScriptedProcess:
    fn id(&self) -> u32:
        0

    fn spawn!(&mut self, command: Command) -> Result[*mut dyn ChildProcess, ProcessError]:
        .Err(.Other("this provider starts no children"))

    fn status!(&mut self, command: Command) -> Result[i32, ProcessError]:
        output := self.run!(command)?
        .Ok(output.status)

    fn run!(&mut self, command: Command) -> Result[ProcessOutput, ProcessError]:
        match self.outputs.get(&command.program).copied():
            .Some(output) =>
                let mut named = output
                named.program = command.program
                .Ok(named)
            .None => .Err(.NotFound(command.program))

fn version!() -> string $ Process:
    match $.use(Process).run!(Command { program: "git", args: ["--version"] }):
        .Ok(output) => output.stdout
        .Err(.NotFound(_)) => "no git"
        .Err(error) => "git did not start: ${error}"
```

> **Note.** Which programs a provider starts is the provider's choice. The
> test runner binds one whose programs are the package's executables
> ([`cli.test.process`](../cli/command-line.md#r-cli.test.process)).
> The run-time grant that `NotGranted` reports is CLI tier
> ([Capability Grants](../cli/command-line.md#capability-grants)).

> **Note.** Hosts keep a nonzero status as output data. The explicit
> check and checked free helper are in [Process](../std/process.md#checking-output).
> The builder methods of `Command`, the `Display` text of each
> `ProcessError` variant, and the stdlib provider `ScriptedProcess` are
> stdlib tier: [Process](../std/process.md) in `std.process`.

> **Why.** Starting a program is a host capability like any other. So a
> function that starts one states it in its row, and a test can install a
> scripted provider. A missing program and a refused start are failures,
> not absence, so `run!` returns a `Result`, as the file system traits do.
> A program that ran and exited with an error still ran, so its status is
> ordinary output.

### Value-Category Traits

1. r[module.prelude.any-subtraits] `AnyVal` and `AnyRef` are the two sealed marker subtraits of `Any`.
2. r[module.prelude.anyref-members.reference-values] `AnyRef` is implemented by reference types, trait value references included, suspensions and runtime handles that have identity.
3. r[module.prelude.anyref-excludes] `AnyRef` is not implemented by primitives, tuples, enums (optionals included), or functions.
4. r[module.prelude.anyval-members] `AnyVal` is implemented by exactly the primitives, `string`, tuples (`void` included), enums (optionals and `Result` included), structs, `List`, `Map`, and function types. This list also includes exactly those newtypes whose base type implements `AnyVal`.
5. r[module.prelude.newtype-category] A newtype implements `AnyRef` exactly when its base type does.
6. r[module.prelude.any-sealed] User code cannot implement either.

```hd complete
fn demo[T < AnyRef](value: T) -> bool:
    value is value
```

See also: [Trait Values And `Any`](04-type-system.md#trait-values-and-any),
[`types.sealed.never`](04-type-system.md#r-types.sealed.never) for `never`,
[Sealed Traits](09-traits.md#sealed-traits).

### Built-In Methods

The following built-in methods are normative:

| Receiver | Methods |
| --- | --- |
| `string` | `len(&self) -> usize`; `chars(self) -> Chars`; `char_indices(self) -> CharIndices`; `bytes(self) -> Bytes`; `slice(self, start: usize, end: usize) -> string` |
| `List[T]` | `into_iter(self) -> ListIter[T]` |
| `Map[K, V]` | `into_iter(self) -> MapEntries[K, V]` |
| `Display` | `to_string(&self) -> string`; `write(&self, out: &mut StringBuilder) -> void`, whose default pushes `to_string()` |

1. r[module.method.normative] The built-in methods in the table are normative.
2. r[module.method.iter-cursor] A list's or a map's `into_iter` is its [`Iterable`](06-control-flow.md#iteration-protocols) method. Each call returns a new cursor value: a `std.iter.ListIter[T]` for a list and a `std.iter.MapEntries[K, V]` for a map.
3. r[module.method.usize-sizes] Lengths, indices, and byte offsets use [`usize`](04-type-system.md#the-usize-type).
4. r[module.method.no-set] No `set` type is part of the core prelude.

[Collections](../std/collections.md#core-list-and-map-methods) covers `len`, `push`, `pop`, `insert`, `remove`, `clear` and `view` on lists.
It also covers `len`, `get` and `remove` on maps.
[Text](../std/text.md#string-methods) covers the string methods above
these, such as `trim` and `split`, and [Iterators](../std/iter.md#list-and-optional-map)
covers `map` on a list or an optional.

```hd complete
fn demo(name: string) -> usize:
    name.len()
```

#### Map Complexity

1. r[module.map.complexity] Map lookup, insertion, and removal take expected amortized O(1) time.
2. r[module.map.complexity.operations] This covers `get`, `remove`, reading `entries[key]`, and inserting or replacing through `entries[key] = value`.
3. r[module.map.complexity.step] Each call of the key type's `Hash` or `Eq` implementation counts as one step.

```hd complete
fn demo(table: Map[string, i32], key: string) -> i32?:
    table.get(&key).copied()   # expected amortized O(1)
```

#### Map Probe Intrinsic

`std.collections` gives `get_or_insert` a compiler body key:

```text type-fragment
impl[K < Eq & Hash, V] Map[K, V]:
    @intrinsic("map_probe")
    pub fn get_or_insert(&mut self, key: K, default: V) -> &mut V: panic("intrinsic")
```

1. r[module.map.probe.get-or-insert.decl] `get_or_insert` has the ordinary hd declaration above, and the compiler supplies only the body named `map_probe`.
2. r[module.map.probe.get-or-insert.hit] When the map has an equal key, `get_or_insert` returns a mutable reference to its value.
3. r[module.map.probe.insert] When the map has no equal key, `get_or_insert` inserts `(key, default)` and returns a mutable reference to that value.
4. r[module.map.probe.get-or-insert.once] The body hashes `key` once, searches the table once, and reuses a missing search position for insertion.

See also: [Indexing](05-expressions.md#indexing).

#### String Methods

A string method takes and returns byte offsets, and iteration over a string
is explicit:

```text complete lang/modules/prelude/string-byte-methods.hd
fn first_word(text: string) -> string:
    for (offset, letter) in text.char_indices():
        if letter == ' ':
            return text.slice(0, offset)
    text
```

1. r[module.string.utf8] String methods operate on valid UTF-8 strings without locale.
2. r[module.string.byte-offsets] Every position that a string method takes or returns is a byte offset.
3. r[module.string.chars] `chars` yields the string's scalar values in order, each as a `char`.
4. r[module.string.char-indices] `char_indices` yields each scalar value in order, as `(offset, char)`, where `offset` is the byte offset at which its encoding starts.
5. r[module.string.bytes] `bytes` yields the string's bytes in order, each as a `u8`.
6. r[module.string.cursors] `chars`, `char_indices`, and `bytes` return new cursor values of the `std.text` types `Chars`, `CharIndices`, and `Bytes`, which implement `Iterator`. Advancing one needs a writable binding, as for any cursor.
7. r[module.string.slice] `slice(start, end)` returns the bytes from offset `start` up to but not including offset `end`, in constant time.
8. r[module.string.slice.shared] The result shares the original string's bytes rather than copying them.
9. r[module.string.slice.bad-offset] An offset that is not a [scalar boundary](04-type-system.md#r-types.string.boundary), inside a scalar's encoding or past the end, is a checked runtime panic. Panic: `index-out-of-bounds`.
10. r[module.string.slice.reversed] A `start` greater than `end` is a checked runtime panic, even when both are scalar boundaries. Panic: `index-out-of-bounds`.

> **Note.** `char_indices` gives the offsets that Go's `range` over a
> string gives. `text[start..end]` gives the same substring as
> `text.slice(start, end)`, through [Slicing](05-expressions.md#slicing).

## Standard Testing

`std.testing` exports these normative assertion functions:

```text fragment std/cmp/derived-equality/derived-equality.hd|lang/expressions/unary-and-binary-operators/partial-equality-dispatch.hd
fn assert(condition: bool, reason: string = "") -> void
@track_caller
fn assert_equal[T < Eq & Debug](actual: T, expected: T, reason: string = "") -> void
```

1. r[module.testing.assertions.signatures] `std.testing` exports the normative assertion functions `assert` and `assert_equal` with the signatures above.
2. r[module.testing.assertions.reason-optional] An assertion's `reason` may be omitted, in which case its value is the empty string.
3. r[module.testing.assert-panic] A failed assertion causes a runtime panic, inside a test case or not. Panic: `assertion-failed`.
4. r[module.testing.assertions.reason-shown] A failed assertion with a nonempty `reason` shows that reason.
5. r[module.testing.assertions.reason-empty] A failed assertion with an empty `reason` emits no empty reason text.
6. r[module.testing.uses-eq] `assert_equal` uses `Eq.eq`.
7. r[module.testing.no-implicit-eq] `assert_equal` does not grant implicit equality to its argument type. An argument type without `Eq` is an error. Error: `unsatisfied-trait-bound`.
8. r[module.testing.assert-equal-debug] `assert_equal` also requires `T < Debug`, and a failure shows both values as `debug` renders them. A type without `Debug` is an error. Error: `unsatisfied-trait-bound`.
9. r[module.testing.assert-equal.caller] `assert_equal` is a [`@track_caller`](07-functions.md#call-site-locations) function, so a failure's frame list leaves it out, as [`fn.caller.frames`](07-functions.md#r-fn.caller.frames) says.

> **Why.** The failed expression's source line, and both values for
> `assert_equal`, already identify the check. Rust, pytest, JUnit, and Kotlin
> likewise make the extra assertion message optional.

```text mixed lang/modules/standard-testing/assert-equal-non-eq.hd
@derive(Debug)
struct Error:
    message: string

tests:
    use std.testing.assert_equal

    it("result equality needs Eq"):
        let actual: Result[i32, Error] = .Ok(1)
        assert_equal(actual, .Ok(1))  # error: unsatisfied-trait-bound
```

### Test Cases

A call of the prelude function `it` registers one test case:

```text complete lang/modules/standard-testing/test-case-options.hd
fn add(a: i32, b: i32) -> i32: a + b

tests:
    use std.testing.assert_equal

    it("adds two values"):
        assert_equal(add(2, 3), 5)

    it("adds large values", ignore="slow on shared runners"):
        assert_equal(add(1000, 2000), 3000)
```

`std.testing` declares `it` as an ordinary function:

```text type-fragment
pub fn it[T < Termination, $R](name: string, ignore: string? = .None, expect_panic: string? = .None,
                             timeout: Duration? = .None, body: fn!() -> T $ R) -> void $ R
```

1. r[module.testing.it-function] `it` is an ordinary function with the signature above, which `std.testing` declares and the prelude supplies. Each call in test position registers one **test case**.
2. r[module.testing.it.form] A call passes the test name as its one positional argument, then optional named options, then the body as its final argument. The body is usually a trailing block. A call with a positional argument after the body, or with no body, is an error. Error: `argument-count`. A call that gives the body twice, in position, as `body=`, or as a trailing block, is an error. Error: `duplicate-argument`.
3. r[module.testing.it.body] The body has type `fn!() -> T $ R` with `T < std.process.Termination`, so a trailing block body is a suspending closure.
4. r[module.testing.it.name] The name must be a string literal without interpolation. Giving `it` any other name is an error. Error: `non-literal-test-argument`.
5. r[module.testing.it.options-strings] The named options are those of the signature above: `ignore`, `expect_panic`, and `timeout`. An `ignore` or `expect_panic` value must be a string literal without interpolation. Any other value for them is an error. Error: `non-literal-test-argument`.
6. r[module.testing.it.unknown-option] Any other named argument is an error. Error: `unknown-named-argument`.
7. r[module.testing.test-position] **Test position** is the top level of a `tests:` block, of a [test module](#test-modules), or of an integration test module.
8. r[module.testing.position-statements] Every statement in test position must be a **test registration call**: a direct call of `it`, `it_each`, `it_prop`, or `it_prop_with` ([Registration Calls](#registration-calls)). Any other statement is an error. Error: `invalid-test-statement`.
9. r[module.testing.direct-call] `it`, `it_each`, `it_prop`, and `it_prop_with` may be used only in a test registration call in test position. Any other use, including a call elsewhere or a use as a value, is an error. Error: `misplaced-test-case`.
10. r[module.testing.it.unique] Two test cases of one module must not have the same name. Error: `duplicate-test-name`.

| Rule | Option | Value | Effect |
| --- | --- | --- | --- |
| r[module.testing.option.ignore] Ignore | `ignore` | a reason | The runner does not run the test case and reports it as ignored, with the reason. |
| r[module.testing.option.expect-panic] Expected panic | `expect_panic` | a [panic category](06-control-flow.md#panic-categories) | The test case passes only when its body panics with that category. |

1. r[module.testing.option.expect-panic.known] An `expect_panic` value that names no [panic category](06-control-flow.md#r-flow.panic.known-categories) is an error. Error: `unknown-panic-category`.

```text mixed lang/modules/standard-testing/tests-block-binding.hd|lang/modules/standard-testing/duplicate-test-name.hd|lang/modules/standard-testing/non-literal-test-name.hd|lang/modules/standard-testing/unknown-panic-category.hd|lang/modules/standard-testing/test-timeout-string.hd|lang/modules/standard-testing/misplaced-test-case.hd|lang/modules/standard-testing/test-case-as-value.hd|lang/modules/standard-testing/it-body-given-twice.hd|lang/modules/standard-testing/it-without-body.hd
fn name_of() -> string: "computed"

fn body_fn() -> void:
    pass

tests:
    let shared: i32 = 0  # error: invalid-test-statement

    it("counts"):
        pass

    it("counts"):  # error: duplicate-test-name
        pass

    it(name_of()):  # error: non-literal-test-argument
        pass

    it("rejects a category", expect_panic="index-out-of-range"):  # error: unknown-panic-category
        pass

    it("waits", timeout="5s"):  # error: type-mismatch
        pass

    it("two bodies", body_fn):  # error: duplicate-argument
        pass

    it("no body")  # error: argument-count

    fn helper() -> void:
        it("nested"):  # error: misplaced-test-case
            pass

    fn register() -> void:
        make := it  # error: misplaced-test-case
```

> **Note.** `it` is a prelude name, so a module cannot declare, use, or bind
> another `it` ([Prelude](#prelude)). A call spelled `it(...)` always
> registers a test case, and a tool can list test cases without running
> them.

> **Why.** `it` is an ordinary function because its options may precede
> its final body parameter ([Default Values](07-functions.md#default-values)).
> Allowing only direct calls in test position keeps every test case
> statically listable.

> **Note.** The `timeout` parameter of `it` has type `std.time.Duration?`.
> `Duration` is a stdlib-tier type ([Time](../std/time.md#duration)): the
> language tier names it in this signature only and specifies none of its
> values.

See also: [Test Timeout](../std/testing.md#test-timeout) in the stdlib tier,
for what the `timeout` option does.

### Registration Calls

`std.testing` declares three more functions a test registration call may
call. `it_each` registers one test case per row:

```text type-fragment
pub fn it_each[A, T < Termination, $R](name: string, rows: List[A], ignore: string? = .None,
                                      expect_panic: string? = .None, timeout: Duration? = .None,
                                      body: fn!(A) -> T $ R) -> void $ R
```

`it_prop` and `it_prop_with` register one property test case each:

```text type-fragment
pub fn it_prop[T < Arbitrary & Clone & Debug, R < Termination, $Q](name: string, ignore: string? = .None,
                                                           expect_panic: string? = .None, timeout: Duration? = .None,
                                                           cases: usize = 100, shrink: usize = 500, examples: List[T] = [],
                                                           prop: fn!(T) -> R $ Q) -> void $ Q
pub fn it_prop_with[T < Clone & Debug, R < Termination, $Q](name: string, gen: fn(&mut Choices) -> T, ignore: string? = .None,
                                                    expect_panic: string? = .None, timeout: Duration? = .None,
                                                    cases: usize = 100, shrink: usize = 500, examples: List[T] = [],
                                                    prop: fn!(T) -> R $ Q) -> void $ Q
```

1. r[module.testing.reg.calls-clone-input] `it_each`, `it_prop`, and `it_prop_with` take test registration calls with the signatures above; `std.testing` declares them. The test-position rules of `it` apply to them.
2. r[module.testing.reg.import] None of the three is a prelude name. Code imports them from `std.testing`, as in `use std.testing.it_each`.
3. r[module.testing.reg.identity] A call is a test registration call by declaration identity, not by spelling. The test-position rules and the rules of this section apply to it under any spelling.
4. r[module.testing.reg.identity.spellings] So a bare `it_each(...)`, a call of a renamed import such as `use std.testing.{it_each as each}`, and `testing.it_each(...)` after `use std.testing` all call `it_each`.
5. r[module.testing.reg.identity.all] The same holds for `it`, `it_prop`, and `it_prop_with`. `it` is a prelude name, and code may also import it under another name or call it as `testing.it`.
6. r[module.testing.reg.row-body-closure] The body of `it_each` has a parameter, so it is an explicit `fn!` closure, not a trailing block. After omitted options, a call passes it by name, as in `body=fn!(value: i32): ...`.
7. r[module.testing.reg.row-name-clash] Another test case of the module must not be named `name[i]` for any index `i` of an `it_each` call's rows. Error: `duplicate-test-name`.
8. r[module.testing.reg.prop-registers] A call of `it_prop` or `it_prop_with` in test position registers one property test case.
9. r[module.testing.reg.name] An `it_each`, `it_prop` or `it_prop_with` call follows [the naming rule for `it`](#r-module.testing.it.name). Error: `non-literal-test-argument`.
10. r[module.testing.reg.options] Each takes the options of `it`, `ignore`, `expect_panic`, and `timeout`, under the same rules.
11. r[module.testing.reg.body-result.reference-values] The body's result follows [Propagation In Test Blocks](05-expressions.md#propagation-in-test-blocks): `void`, or `Result[void, *dyn Error]` when it uses `?`.
12. r[module.testing.reg.body-closure-result.reference-values] The body closure of an `it_each`, `it_prop`, or `it_prop_with` call that writes no result type gets its result type by [`expr.try.test.with-try.reference-values`](05-expressions.md#r-expr.try.test.with-try.reference-values) and [`expr.try.test.without-try`](05-expressions.md#r-expr.try.test.without-try). A trailing block given to `it` gets its result type the same way.
13. r[module.testing.reg.prop-debug] `it_prop` and `it_prop_with` require `T < Debug`. A property whose input type does not implement `Debug` is an error. Error: `unsatisfied-trait-bound`.

```text mixed lang/modules/standard-testing/it-each-name-clash.hd|lang/modules/standard-testing/it-each-non-literal-name.hd
fn label() -> string: "halves"

tests:
    use std.testing.it_each

    it_each("doubles", [1, 2], body=fn!(value: i32): pass)

    it("doubles[0]"):  # error: duplicate-test-name
        pass

    it_each(label(), [1, 2], body=fn!(value: i32): pass)  # error: non-literal-test-argument
```

Every spelling of a registration function registers test cases:

```text mixed lang/modules/standard-testing/test-registration-renamed-import.hd|lang/modules/standard-testing/test-registration-qualified-call.hd|lang/modules/standard-testing/test-registration-renamed-misplaced.hd
use std.testing
use std.testing.{it as check, it_each as each}

tests:
    check("adds"):
        pass

    each("doubles", [1, 2], body=fn!(value: i32): pass)

    testing.it_each("halves", [2, 4], body=fn!(value: i32): pass)

fn helper() -> void:
    each("rows", [1, 2], body=fn!(value: i32): pass)  # error: misplaced-test-case
```

> **Note.** `Arbitrary`, `Choices`, and `Duration` are stdlib-tier types
> ([Property Tests](../std/testing.md#property-tests),
> [Time](../std/time.md#duration)). The language tier names them in these
> signatures only and specifies none of their members.

> **Why.** The compiler lists every test case without running it. So it
> knows each registration function by its declaration, where its calls stand, and
> which of their arguments must be literals.

See also: [Table-Test Rows](../std/testing.md#table-test-rows), for how an
`it_each` call expands and names its rows.
[Property Tests](../std/testing.md#property-tests) tells how the runner
generates, shrinks, and reports a property's inputs.

### Test Outcomes

Each test case runs alone and passes or fails by its result:

```text complete lang/modules/standard-testing/test-expect-panic.hd
fn first(items: List[i32]) -> i32: items[0]

tests:
    it("an empty list has no first item", expect_panic="index-out-of-bounds"):
        _ := first([])
```

1. r[module.testing.instance] Each test case runs in its own fresh program instance, after module initialization.
2. r[module.testing.no-reuse] Instances are not reused between test cases.
3. r[module.testing.driven] The runner drives the body's suspension to completion, as the host drives `main!`.
4. r[module.testing.runner-provider] A test run's profile also binds the host capability trait `std.testing.TestRunner`. The runner binds a provider of it for the body of every test case.
5. r[module.testing.unit-row.test-runner] A test case in a `tests:` block or a test module gets no other host provider. Its body's requirement row may hold `TestRunner` and no other key, so every other requirement comes from a `$.with` provider scope. Error: `missing-requirement`.
6. r[module.testing.unit-row.anywhere] A **unit test** is a test case in a `tests:` block or a test module. Rule `module.testing.unit-row.test-runner` holds for it wherever its file lies.
7. r[module.testing.unit-row.places] So a `tests:` block under the source root, in a [task](../cli/command-line.md#tasks) or a shared task module, or in a [single-file program](#single-file-programs) gets `TestRunner` alone.
8. r[module.testing.kind-decides] The kind of a test case decides what the runner binds for it, never the directory of its file. Only an integration test case and a [doc test](#doc-tests) get the profile's providers.
9. r[module.testing.profile] A test run compiles against one [runtime profile](#runtime-profiles), the default profile unless the run selects another.
10. r[module.testing.integration-row] For a test case in an integration test module, the runner binds the body's requirement row from that profile. The host binds the row of `main` the same way.
11. r[module.testing.integration-row.unbound] An integration test case whose body needs a trait that the profile does not bind must bind it explicitly with `$.with`.
12. r[module.testing.integration-row.unbound.error] Otherwise checking reports `missing-requirement` with the hint `bind it with $.with(Trait=...)`.
13. r[module.testing.passes] A test case passes when its body completes, its result holds no `.Err`, and `report()` on its result returns `ExitCode(0)`.
14. r[module.testing.fail-cases] It fails when its result holds an `.Err`, when `report()` returns another code, or when its body panics, including by a failed assertion. A case of `it_each` or `it_prop` follows the same rules.
15. r[module.testing.cancelled] It also fails when its body turns out cancelled, once the body's cleanup has ended, as a cancelled entry ends by [`req.entry.cancelled`](11-requirements-and-suspension.md#r-req.entry.cancelled).
16. r[module.testing.err-runner-source-report] When the result holds an `.Err`, the runner reports the error and its cause chain, rendered as [Entry Results](#entry-results) describes. The report is the runner's own text or JSON report on standard output, and [`module.entry.err-sources-to-stderr`](#r-module.entry.err-sources-to-stderr) does not apply.
17. r[module.testing.expect-panic-fail] With `expect_panic`, the test case instead fails when its body completes or panics with another category.

```text mixed lang/modules/standard-testing/unit-test-missing-requirement.hd
trait Clock:
    fn now(&self) -> i32

struct FixedClock:
    time: i32

impl Clock for FixedClock:
    fn now(&self) -> i32: self.time

fn stamp() -> i32 $ Clock:
    $.use(Clock).now()

tests:
    it("stamps with a fake clock"):
        $.with(Clock=FixedClock { time: 7 }):
            _ := stamp()

    it("has no host clock"):
        _ := stamp()  # error: missing-requirement
```

> **Why.** Source cannot catch a panic, so only the runner can judge an
> expected one, from the panic's stable category. Unit tests run on fakes
> alone, so they pass on every machine; only integration tests reach real
> providers.

> **Why.** The runner is not a resource that a fake would replace. So a
> unit test that reaches it through `TestRunner` still passes on every
> machine.

> **Why.** What a test may touch follows from what it tests, not from
> where its code lives. A task's helper is checked on fakes as a library
> function is, and a test that needs the real system is an integration
> test.

> **Note.** `TestRunner` is a stdlib-tier trait
> ([Runner Capabilities](../std/testing.md#runner-capabilities)). The
> language tier names it in these rules only and specifies none of its
> methods.

> **Note.** The `missing-requirement` error in a unit test suggests
> a std fake for the missing trait, such as `ManualClock` for `Clock`
> ([Unit Test Providers](../std/testing.md#unit-test-providers)). It also
> suggests moving
> the test case to the test root.

See also: [Propagation In Test Blocks](05-expressions.md#propagation-in-test-blocks),
[Exit Status](#exit-status).

### Snapshots

`std.testing` declares `snapshot`, which compares text with an expectation
written in the source:

```text type-fragment
@track_caller
pub fn snapshot(text: string, expect: string = "") -> void
```

1. r[module.testing.snapshot.expect] `expect` is an ordinary `string` argument. Any `string` expression is valid there, a computed one included.
2. r[module.testing.snapshot.site] `snapshot` is a [`@track_caller`](07-functions.md#call-site-locations) function. An update run takes the place of `expect` from [`Location::caller_args()`](07-functions.md#r-fn.caller.accessor.args): the argument named `expect`, or the second positional argument. A call with neither gets `expect=` after its last argument.

```text complete lang/modules/standard-testing/snapshot-inline.hd|lang/modules/standard-testing/snapshot-computed-expect.hd
fn greeting(name: string) -> string: "hello, " + name

tests:
    use std.testing.snapshot

    it("greets by name"):
        snapshot(greeting("Ada"), expect="hello, Ada")

    it("computes the expectation"):
        snapshot(greeting("Ada"), expect=greeting("Ada"))  # an update run cannot rewrite it
```

> **Why.** An update run rewrites a literal `expect` in place. It
> records a new or changed expectation, and fills an empty `expect` on the
> first update. Only that rewrite needs a literal, so the update run checks
> it, at the call that fails, and the compiler checks nothing extra.

See also: [Snapshot Files](../std/testing.md#snapshot-files) in the stdlib
tier, for how `snapshot` and `snapshot_file` compare text, update runs, and
where snapshot files live.

## Core Layer

```hd complete
use std.hash.Hasher  # re-exported from std.core

fn accept[H < Hasher](state: &H):
    pass
```

`std.core` holds the primitives and the declarations that the standard
library builds on. Its imports follow the ordinary module rules.

1. r[module.core.traits] `std.core` declares `Copy`, `Clone`, `Eq`, `Hash`, and `Hasher`. `List[T]` and `Map[K, V]` name `Copy`, `Eq`, and `Hash` in their bounds.
2. r[module.core.re-exports] `std.ops` re-exports `Copy` and `Clone`, `std.cmp` re-exports `Eq`, and `std.hash` re-exports `Hash` and `Hasher`, so `use std.hash.Hasher` names the declaration in `std.core`.
3. r[module.core.prelude] `std.core` sees only its own prelude names, the `std.core` row of the [prelude](#prelude).
4. r[module.core.hint] An import hint for a name that `std.core` declares and another std module re-exports names the re-exporting module.

> **Why.** `List` and `Map` name these traits, so a module that names
> `List` depends on them.

## Runtime Modules

The **runtime modules** hold the standard library's own runtime. These include the code
that reports an entry's result, and the memory intrinsics that a
linear-memory runtime is written over. Only std code uses them:

```text mixed lang/modules/runtime-modules/std-only-use.hd
use std.rt.memory.{grow, load_u32}  # error: std-only-use

pub fn main() -> void:
    _ := grow(1)
```

1. r[module.rt.modules] The runtime modules are `std.rt` and every module whose path begins with `std.rt.`.
2. r[module.rt.std-only] Only a module of the standard library may use a runtime module, or a name declared in one.
3. r[module.rt.std-only.error] So a use declaration in any other package whose path names a runtime module, or a name inside one, is an error. Error: `std-only-use`.
4. r[module.rt.own-compiler] Only the build script of an implementation written in hd may let that implementation's package use runtime modules and `@extern("c")`.
   - r[module.rt.own-compiler.let] In that package, [`fn.crossing.global`](07-functions.md#r-fn.crossing.global) also takes a `let` without `mut` that no code assigns. This exemption ends with the first release that has a top-level binding with a written type that never changes.
5. r[module.rt.core-prelude] A runtime module sees only the `std.core` row of the [prelude](#prelude). It imports any other name it uses.
6. r[module.rt.bytes] `std.rt.bytes` declares, with `pub`, each byte, text, and panic [primitive](../std/README.md#standard-library-primitives) that more than one std module calls. Each std module that calls one imports it from there, so each primitive is declared once.
7. r[module.rt.entry] `std.rt.entry` holds the hd that reports an entry's or a test case's result. It uses std modules outside the runtime, so it is a folder of its own, `rt/entry`.

> **Why.** The runtime can then change how it represents values, or what
> its functions take, without breaking any program.

### Runtime Drop Hook

The runtime module's drop protocol lets std release the contents of a
uniquely owned collection before its ordinary fields:

```text type-fragment
pub trait Drop:
    fn drop(&mut self) -> void
```

1. r[module.rt.drop.decl] `std.rt` declares the public trait `Drop`, with no `Copy` supertrait and the one method `fn drop(&mut self) -> void`.
2. r[module.rt.drop.glue] The release glue of a type with a `Drop` implementation calls that implementation on a mutable reference to the value. It then releases the value's fields through their own release glue, in field order.
3. r[module.rt.drop.trace] When the cycle collector traces release glue, the glue calls `drop` in every pass, before tracing the fields. The releases it makes visit their targets as every other release from the glue does. So a value's `drop` changes nothing while the collector marks or scans; `std.rt.cycle.marking()` is true exactly then.
4. r[module.rt.drop.caller-read] A std `Drop` hook must not write a place that its caller can still read through a by-value snapshot or live ordinary reference.
5. r[module.rt.drop.not-copy] A type with a `Drop` implementation is not `Copy` in any instance, so no copy of a value runs its hook. `impl Drop for T` is an error unless `T`'s declaration is not `Copy` whatever its type arguments. Error: `drop-on-copy-type`.
6. r[module.rt.drop.not-copy.declaration] A declaration is not `Copy` whatever its type arguments when it is declared `impl !Copy` ([`ref.copy.opt-out`](13-values-and-references.md#r-ref.copy.opt-out)). It is also not `Copy` when a field, payload, member or newtype base holds `&mut U`. The same holds for a component of a type that is itself non-`Copy` for every instance. A type parameter does not count, even one without a `Copy` bound, because an instance may be `Copy`. The check is made once on the declaration, not on each instance.

> **Why.** Implicit cleanup is not an ordinary source-level call at its use
> site. A hidden write could otherwise invalidate a caller's snapshot or violate
> a live ordinary reference's protected access.
> A drain may restore the collection it holds through `&mut`: its exclusive
> borrow excludes a live snapshot or ordinary-reference read of that collection. A hook may release
> its own storage. Test hooks may update module globals when no caller holds
> a snapshot or live reference to those globals; their counter/log tests remain valid.
>
> Std's syntactic review screen flags direct writes or calls through mutable
> counted/raw pointer fields and direct raw-address writes. It does not infer
> helper effects or ownership of integer addresses. Those remain part of the
> invariant's std implementation review; `'static` alone proves no confinement.

Only std can name or implement this trait, by
[`module.rt.std-only`](#r-module.rt.std-only). User cleanup remains explicit
through `Disposable` and `using`.

### Descriptor Glue Mask Intrinsic

The checked runtime privately asks which low descriptor bits name release
glue in the linked program:

```text type-fragment
fn descriptor_glue_mask() -> usize
```

1. r[module.rt.descriptor-mask.decl] `std.rt.checked_report` privately declares `descriptor_glue_mask` with `@intrinsic("descriptor_glue_mask")`; the compiler supplies only its body.
2. r[module.rt.descriptor-mask.value] `descriptor_glue_mask()` returns the mask of the descriptor's release-glue field for this linked program, excluding every collector and allocation-class bit.

### Memory Intrinsics

`std.rt.memory` declares the intrinsics that read and write the heap:

```text type-fragment
pub fn pages() -> usize
pub fn grow(count: usize) -> Option[usize]
pub fn load_u8(address: usize) -> u8
pub fn load_u16(address: usize) -> u16
pub fn load_u32(address: usize) -> u32
pub fn load_u64(address: usize) -> u64
pub fn store_u8(address: usize, value: u8) -> void
pub fn store_u16(address: usize, value: u16) -> void
pub fn store_u32(address: usize, value: u32) -> void
pub fn store_u64(address: usize, value: u64) -> void
pub fn copy(to: usize, from: usize, count: usize) -> void
pub fn fill(to: usize, byte: u8, count: usize) -> void
pub fn atomic_load_u32(address: usize) -> u32
pub fn atomic_add_u32(address: usize, value: u32) -> u32
pub fn atomic_sub_u32(address: usize, value: u32) -> u32
pub fn atomic_compare_exchange_u32(address: usize, expected: u32, new: u32) -> u32
pub fn atomic_swap_u32(address: usize, value: u32) -> u32
pub fn atomic_and_u32(address: usize, value: u32) -> u32
pub fn atomic_or_u32(address: usize, value: u32) -> u32
pub fn atomic_xor_u32(address: usize, value: u32) -> u32
pub fn atomic_load_u64(address: usize) -> u64
pub fn atomic_store_u64(address: usize, value: u64) -> void
pub fn atomic_add_u64(address: usize, value: u64) -> u64
pub fn atomic_sub_u64(address: usize, value: u64) -> u64
pub fn atomic_compare_exchange_u64(address: usize, expected: u64, new: u64) -> u64
pub fn atomic_swap_u64(address: usize, value: u64) -> u64
pub fn atomic_and_u64(address: usize, value: u64) -> u64
pub fn atomic_or_u64(address: usize, value: u64) -> u64
pub fn atomic_xor_u64(address: usize, value: u64) -> u64
pub fn atomic_fence() -> void
pub fn atomic_store_u32(address: usize, value: u32) -> void
pub fn atomic_wait_u32(address: usize, expected: u32, timeout: i64) -> u32
pub fn atomic_notify(address: usize, count: u32) -> u32
```

1. r[module.rt.memory.decl] Each function of the block is an ordinary hd declaration marked `@intrinsic`, and the compiler supplies only its body, as for [`dbg_printer`](#r-module.dbg.printer.declaration).
2. r[module.rt.memory.heap] The **heap** is the addressable memory of a program instance. On the native target, it consists of aligned OS virtual-memory segments addressed by 64-bit OS pointers, with no 4 GiB linear-memory ceiling. On a Wasm target, it is a contiguous linear-memory byte array from address 0, sized in 65,536-byte pages that never shrink.
3. r[module.rt.memory.pages] `pages()` returns the heap's size in pages.
4. r[module.rt.memory.grow] `grow(count)` adds `count` pages at the heap's end and returns `.Some(before)`, where `before` is the heap's size in pages before the call. Every added byte is 0.
5. r[module.rt.memory.grow.none] When the heap cannot grow by `count` pages, `grow(count)` returns `.None` and the heap keeps its size.
6. r[module.rt.memory.pages.wasm32] On the Wasm32 target, by [`types.usize.targets`](04-type-system.md#r-types.usize.targets), a linear-memory heap holds at most 65,536 pages, 4 GiB.
7. r[module.rt.memory.pages.wasm64] On the Wasm64 target, a linear-memory heap holds at most 2^48 pages, the Wasm memory64 limit. On the native target, aligned OS segments grow up to the OS virtual-memory limit. The host may set a lower limit on either target.
8. r[module.rt.memory.grow.owner] The pages that a `grow` call adds belong to its caller. No other part of the program reads or writes them.
9. r[module.rt.memory.load] `load_u8`, `load_u16`, `load_u32`, and `load_u64` return the 1, 2, 4, or 8 bytes from `address` as an unsigned integer, least significant byte first.
10. r[module.rt.memory.store] `store_u8`, `store_u16`, `store_u32`, and `store_u64` write the bytes of `value` from `address`, least significant byte first.
11. r[module.rt.memory.unaligned] A load or a store may use any address, aligned or not.
12. r[module.rt.memory.copy] `copy(to, from, count)` writes the `count` bytes from `from` to the `count` bytes from `to`. The two ranges may overlap: the bytes written are the ones read before the call.
13. r[module.rt.memory.fill] `fill(to, byte, count)` sets each of the `count` bytes from `to` to `byte`.
14. r[module.rt.memory.store.shared] While a shared reference is live, no store, `copy`, `fill`, or atomic call that std makes writes a byte of its referent, by [`ref.excl.shared`](13-values-and-references.md#r-ref.excl.shared). The exception is the state and value of a [`std.sync`](../std/sync.md) atomic or lock. The standard library reads and writes these only through these calls and a reference that `lock` lends, never as a place.
15. r[module.rt.memory.bounds] A call that reaches a byte outside the heap stops the program instance with no panic category. Only the standard library makes these calls, and it never makes one that reaches outside.
16. r[module.rt.memory.atomic] `atomic_load_u32(address)` returns the 4 bytes from `address` as one step: no other thread's write to them is seen in part. `atomic_store_u32(address, value)` writes them as one step. Every atomic call is sequentially consistent: all threads see all atomic calls in one order.
17. r[module.rt.memory.atomic.add] `atomic_add_u32` and `atomic_sub_u32` add `value` to the 4 bytes, or subtract it, wrapping, as one step, and return what the bytes held before.
18. r[module.rt.memory.atomic.exchange] `atomic_compare_exchange_u32(address, expected, new)` writes `new` when the 4 bytes hold `expected`, as one step, and returns what they held before.
19. r[module.rt.memory.atomic.bits] `atomic_swap_u32` writes `value` to the 4 bytes, and `atomic_and_u32`, `atomic_or_u32` and `atomic_xor_u32` set them to their bitwise and, or, or exclusive or with `value`. Each is one step and returns what the bytes held before.
20. r[module.rt.memory.atomic.wide] Each `_u64` call is its `_u32` call on the 8 bytes from `address`, with `u64` values.
21. r[module.rt.memory.atomic.fence] `atomic_fence()` orders the calling thread's heap accesses before it against the ones after it, as seen by every thread.
22. r[module.rt.memory.atomic.aligned] The `address` of an atomic call is a multiple of its width, 4 or 8. A call with another address stops the program instance with no panic category, as rule 15's does.
23. r[module.rt.memory.atomic.wait] `atomic_wait_u32(address, expected, timeout)` returns 1 at once when the 4 bytes from `address` do not hold `expected`. Otherwise the calling thread waits until an `atomic_notify` at `address` wakes it, which returns 0, or until `timeout` nanoseconds pass, which returns 2. A negative `timeout` never passes. `atomic_notify(address, count)` wakes at most `count` of the threads waiting at `address`, those that started waiting first, and returns how many it woke. Both are atomic calls.
24. r[module.rt.memory.atomic.wait.shared] Only a heap that threads share, by [`module.rt.thread.heap`](#r-module.rt.thread.heap), may wait. A wait on another heap stops the program instance with no panic category, and a notify there wakes none.

> **Why.** Std's atomic calls write only its own blocks: an `Arc`'s counts
> and the allocator's registry and free lists. So no call writes the referent
> of a live `&T`, and a load through it gives the same value across calls.
> Rust treats `&T` as `noalias`, with `UnsafeCell` the only exception.

> **Note.** On Wasm targets (`--target wasm32` or `--target wasm64`),
> the heap is Wasm linear memory. Bytes below the initial size hold
> compiler-placed static data, so std writes only pages it grew. On the
> native target, std requests and releases aligned OS virtual-memory
> segments directly, and static data lives in read-only OS mappings.

### C Functions

A runtime module may declare a function of the operating system's C
libraries:

```text type-fragment
@extern("c")
fn munmap(address: usize, bytes: usize) -> i32:
    panic("extern")

@extern("c", "open", fixed=2)
fn open_file(path: usize, flags: i32, mode: u32) -> i32:
    panic("extern")
```

1. r[module.rt.extern] A function that a [runtime module](#runtime-modules) marks `@extern("c")` is the C function of the same name in the system's libraries. The implementation supplies its body, as for [`@intrinsic`](09-traits.md#r-trait.impl.intrinsic.shape).
2. r[module.rt.extern.std-only] Only a runtime module sees the name `extern`. In any other module, `@extern` names no binding. Error: `unknown-name`.
3. r[module.rt.extern.arguments] After `"c"`, a second string gives the C function's name when the declaration has another. `fixed=N` says that C declares the function with N parameters and then `...`, so that the later arguments are passed as C passes those. Error: `invalid-intrinsic`.
4. r[module.rt.extern.signature] Each parameter of the function has type `bool` or a number type: a signed or unsigned integer, `usize`, `f32`, or `f64`. After `...` it is not `f32`, which C passes as a `double`. The function's result has one of these types or is `void`. An address is a `usize`. It has no type parameter, no requirement, and no `!`. Error: `invalid-intrinsic`.
5. r[module.rt.extern.native] A call on the [native target](04-type-system.md#r-types.usize.targets) runs the C function on the calling thread. On a Wasm target a call stops the program instance with no panic category.
6. r[module.rt.extern.missing] A program may declare a function that the system it runs on does not have. Only a call of that function stops the process.

> **Why.** Std can then use each operating system's own interface in hd,
> with no host function between the two. Only `bool` and numbers cross, which
> every C ABI passes in one register or stack slot each. A structure by
> value differs between them, so std writes its bytes itself and passes
> their address.

### Thread Intrinsics

`std.rt.thread` keeps the blocks of threads on the heap, which
[`std.thread`](../std/thread.md) starts and waits for:

```text type-fragment
pub fn new_block[T]() -> usize
pub fn run[T](block: usize) -> void
pub fn run_here[T](block: usize) -> void
pub fn wait(thread: usize) -> bool
pub fn running(thread: usize) -> u32
pub fn take[T](thread: usize) -> T
pub fn abandon[T](thread: usize) -> void
pub fn share(thread: usize) -> void
pub fn release(thread: usize) -> void
pub fn held_locks_add(delta: i32) -> void
```

1. r[module.rt.thread.heap] A program that may start a thread shares one heap across every thread, while each thread runs its own program instance. On the native target, threads share the process virtual address space directly. On a Wasm target, threads share one linear memory; a program that starts no thread keeps a private linear memory. Top-level bindings live in the shared heap, while runtime-module storage stays per-instance ([`fn.crossing.global.runtime`](07-functions.md#r-fn.crossing.global.runtime)).
2. r[module.rt.thread.spawn] `new_block[T]()` returns a thread's block, with two owners, its caller and its thread, for work that returns a `T`. `std.thread` moves a `Send` closure into it and asks the host for a thread whose instance runs `run[T](block)`. That instance's runtime modules run their inits first, then the closure, which gives its value to the block.

   Then the thread ends, in one step that also ends its owner, and its heap retires. On a Wasm target its frames take a region of 8 MiB of the heap. That region is in no block, so a reference to a value there has no count. When the host starts no threads, `run_here[T](block)` runs the closure on the calling thread, which then is a thread that ended.
3. r[module.rt.thread.wait] `wait(thread)` waits until the thread of `thread` ends. It returns `true` when its closure returned, and `false` when the thread's instance stopped first, by a panic or any other stop. After `true`, `take[T](thread)` gives the closure's value, once.
4. r[module.rt.thread.running] `running(thread)` returns the block's state word while the thread of `thread` runs, and 0 once it ended. `std.thread` waits for the word to change without blocking its thread. A host operation completes when it no longer holds what `running` returned, or a notify there wakes it. `std.sync`'s `AsyncMutex` waits on a waiter's word by the same operation. On Node it is `Atomics.waitAsync`; on a native host, one waiter thread per waiting task that wakes the instance's reactor. Cancelling the wait ends that operation at once.
5. r[module.rt.thread.abandon] `abandon[T](thread)` gives up the closure's value unless `take` took it. The caller drops it when the closure already returned, and else the thread drops it when the closure returns.
6. r[module.rt.thread.release] `share(thread)` adds an owner to the block, and `release(thread)` ends one. The last owner frees the block and its frame region. This can be a `release` after the thread ended, or the thread's end when every other owner released first. Nothing after a thread's end uses its frame region.
7. r[module.rt.thread.stop] A thread that stops ends only its own instance, unless rule 8 applies. Its panic report goes to the process's standard error at once.
8. r[module.rt.thread.stop.held] A thread that stops while its instance holds a lock, by rule 9, stops every instance of the program. It issues its own report and exits with panic status ([`module.entry.panic`](#r-module.entry.panic)). The threads that wait on the lock stop with it.
9. r[module.rt.thread.held] `held_locks_add(delta)` adds `delta` to a count of the locks the calling instance holds, which is runtime storage, 0 when the instance starts. The host reads it when the instance stops, by a panic or any other stop. `std.sync` adds one when a lock begins and subtracts one when it ends.
10. r[module.rt.thread.alloc] Each instance allocates from a heap of its own: the allocator's state is runtime storage, over the pages that instance grew. A block may be freed, retained or released on any thread. A block that a thread frees from another instance's heap returns to that heap, which can give it out again before it grows.
11. r[module.rt.thread.alloc.adopt] When a thread's work returns, its heap is retired with every block in it. The next thread to start adopts a retired heap, and makes a new one only when none is retired. At most 1,023 heaps exist at once; an allocation in an instance past that panics `heap-exhausted`.
12. r[module.rt.thread.reachable] The runtime's private intrinsic `threads_reachable()` is `true` in a program that may start a thread, by rule 1, and `false` in any other. It is a constant of the build, so code under a `false` one is not built.

> **Note.** A thread that stops keeps its heap: nothing adopts it, and
> nothing gives back its blocks. It keeps its owner of its block too, so
> that block is never freed. Std is the only caller.

> **Why.** A thread that stops inside a lock leaves the lock held and its
> value half written. Rust poisons the lock, so each later locker gets an
> error and, as a rule, panics in turn. One failure becomes many, the
> outcome Armin Ronacher's "Abolish Lock Poisoning" (2026) calls the
> worst.
>
> Rule 8 is what Rust gives when a guard's `Drop` calls
> `process::abort()` while `thread::panicking()`: no waiter hangs, and none
> reads the half-written value. Its cost is one add and one subtract per
> lock, and one read of the count when an instance stops.

### Typed Memory

`std.rt.memory` also declares a pointer type whose intrinsics read,
write and lend a value of any type `T` in the heap. It also declares a raw
buffer with room for such values and two views of a string's bytes:

```text type-fragment
pub struct Ptr[T]:
    pub address: usize

impl[T] Ptr[T]:
    pub fn read(self) -> T
    pub fn write(self, value: T) -> void
    pub fn as_ref['a](self) -> &'a T
    pub fn as_mut['a](self) -> &'a mut T
    pub fn offset(self, count: usize) -> Ptr[T]

pub fn size_of[T]() -> usize
pub fn align_of[T]() -> usize
pub fn needs_drop[T]() -> bool
pub fn is_copy[T]() -> bool

pub struct Buffer[T]:
    ptr: Ptr[T]
    capacity: usize

impl[T] !Copy for Buffer[T]

impl[T] Buffer[T]:
    pub fn new(capacity: usize) -> Buffer[T]
    pub fn capacity(&self) -> usize
    pub fn at(&self, index: usize) -> Ptr[T]
    pub fn grow(&mut self, capacity: usize) -> void

impl[T] Drop for Buffer[T]

pub fn string_bytes(text: string) -> Ptr[u8]
pub fn new_string(len: usize) -> string

pub trait AsSpan[T]:
    fn span_base(&self) -> Ptr[T]
    fn span_len(&self) -> usize

pub struct Run[T]:
    buffer: Buffer[T]
    at: usize
    end: usize

impl[T] !Copy for Run[T]

pub fn run_of_room[T](address: usize, len: usize) -> Run[T]

impl[T] Run[T]:
    pub fn rest(&self) -> Ptr[T]
    pub fn remaining(&self) -> usize
    pub fn hand_over(&mut self) -> void
    pub fn next(&mut self) -> T?

impl[T] Drop for Run[T]
```

1. r[module.rt.ptr.type] `Ptr[T]` is an ordinary struct. Its `address` is the heap address of the first of `size_of[T]()` bytes that may hold a value of type `T`.
2. r[module.rt.ptr.copy] A copy of a `Ptr[T]` copies the address. It never copies, counts, or drops the value at the address.
3. r[module.rt.ptr.decl] `read`, `write`, `as_ref`, `as_mut`, `offset`, `size_of`, `align_of`, `needs_drop`, and `is_copy` are ordinary hd declarations marked `@intrinsic`, as for the [memory intrinsics](#r-module.rt.memory.decl).
4. r[module.rt.ptr.size-of] `size_of[T]()` returns the number of heap bytes one value of `T` takes. It is the same for every value of `T` in a program instance.
5. r[module.rt.ptr.size-of.number] For `bool`, `u8`, and `i8` it is 1, for `u16` and `i16` 2. For `u32`, `i32`, `f32`, and `char` it is 4, and for `u64`, `i64`, and `f64` 8. For `usize` it is the target's pointer width in bytes.
6. r[module.rt.ptr.align-of] `align_of[T]()` returns the alignment, in bytes, at which the heap places a value of `T`: a power of two, at most 8, that divides `size_of[T]()`. Every `T` in a program instance has this alignment.
7. r[module.rt.ptr.needs-drop] `needs_drop[T]()` returns whether dropping a value of `T` does anything: whether it holds a counted reference or a value whose type implements [`Drop`](#r-module.rt.drop.decl). A local reference does not count. It is a constant for each `T`, as Rust's `core::mem::needs_drop` is.
8. r[module.rt.ptr.is-copy] `is_copy[T]()` returns whether `T` is [`Copy`](13-values-and-references.md#r-ref.copy.marker). It is a constant for each `T`. Std uses it to duplicate a `Copy` value by a bit copy where it would call `clone` ([`ref.clone.copy.std`](13-values-and-references.md#r-ref.clone.copy.std)).
9. r[module.rt.ptr.offset] `p.offset(count)` returns the `Ptr[T]` whose address is `p.address + count * size_of[T]()`.
10. r[module.rt.ptr.offset.in-room] Std offsets a pointer into a `Buffer`'s room only to an address in that room or one past its end. The room never holds the buffer that owns it, nor any value that holds that buffer. Thus a pointer derived from a room never addresses them: the optimizer keeps their fields across writes through it.
11. r[module.rt.ptr.write-value] `p.write(value)` moves `value` into `p`, so the heap there holds that value of `T`. Passing a copyable `T` copies it as any other by-value argument does; passing a non-copyable `T` leaves the argument moved.
12. r[module.rt.ptr.write.over] A write replaces the bytes at `p` without dropping the value they held.
13. r[module.rt.ptr.read] `p.read()` moves the value at `p` out and returns it, so the heap there no longer holds a value. Its bytes do not change.
14. r[module.rt.ptr.as-ref] `p.as_ref()` returns an `&T` to the value at `p`, and `p.as_mut()` an `&mut T`, without moving, copying, or counting it. Std keeps the value there and unchanged by any other path for `'a`, as the borrow of the value that holds it would.
15. r[module.rt.ptr.integer] A value of an integer type is stored as its bytes, least significant first. The [loads and stores](#r-module.rt.memory.load) of its width read and write it.
16. r[module.rt.ptr.holds] Only the standard library reads or writes through a `Ptr[T]`, and it reads only where the heap holds a value of `T`.
17. r[module.rt.ptr.write.shared] While a shared reference is live, std writes no byte of its referent through a `Ptr`, as [`ref.excl.shared`](13-values-and-references.md#r-ref.excl.shared) forbids for a place.
18. r[module.rt.ptr.bounds] A read or a write that reaches a byte outside the heap stops the program instance with no panic category, as for [`module.rt.memory.bounds`](#r-module.rt.memory.bounds).
19. r[module.rt.buffer.type] A `Buffer[T]` is raw memory: the address of room for `capacity()` values of `T`, and that capacity. It has no length and no element operation. Only the std code that writes its values knows which places hold them. Its fields are private.
20. r[module.rt.buffer.not-copyable] `Buffer[T]` is not copyable: a read by value moves it, so its room has one owner. No count is kept of the buffer or its room, and a reference into the room counts nothing ([`ref.count.local`](13-values-and-references.md#r-ref.count.local)).
21. r[module.rt.buffer.borrowed-access] `capacity` and `at` take `&self`, and `grow` takes `&mut self`, so a call borrows the buffer, and only a writable buffer moves its room.
22. r[module.rt.buffer.new] `Buffer::new(capacity)` returns a buffer with room for `capacity` values of `T`, none of which holds a value. A capacity whose bytes do not fit the heap panics. Panic: `heap-exhausted`.
23. r[module.rt.buffer.at] `b.at(index)` returns the `Ptr[T]` of value `index` of the buffer's room: `b.at(0).offset(index)`. It checks no bound; reads and writes through it follow [`module.rt.ptr.holds`](#r-module.rt.ptr.holds).
24. r[module.rt.buffer.grow] `b.grow(capacity)`, for a `capacity` above `b.capacity()`, moves the bytes of the room to a new room for `capacity` values and frees the old one. Each value moves to the same index of the new room. A smaller `capacity` has no effect. Growth panics if the new capacity in bytes exceeds the heap. Panic: `heap-exhausted`.
25. r[module.rt.buffer.drop] `Buffer[T]` implements [`Drop`](#r-module.rt.drop.decl): dropping a buffer frees its room and drops none of the values in it. `grow` frees the old room the same way. The std type that holds a buffer drops those values first.
26. r[module.rt.string.bytes] `string_bytes(text)` returns the `Ptr[u8]` of the first of the `text.len()` bytes of `text`'s UTF-8 encoding. The bytes stay at that address while `text` or a copy of it lives.
27. r[module.rt.string.new] `new_string(len)` returns a new string of `len` bytes, whose values are unspecified until written. `new_string(0)` returns the empty string.
28. r[module.rt.string.write] Only the bytes of a string that `new_string` returned are written through `string_bytes`. The standard library writes all of them, as valid UTF-8, before the string is used in any other way.
29. r[module.rt.as-span.decl] A type that implements `AsSpan[T]` holds its values of `T` one after another in the heap: `span_len()` values, the first at `span_base()`. A [host boundary](#r-module.boundary.sequence) reads a sequence there. Both calls borrow the value, and the values stay at that place until it is next changed or moved.
30. r[module.rt.run.type] A `Run[T]` owns a room and the values of `T` in places `at` up to `end` of it. Its fields are private, and it is not copyable.
31. r[module.rt.run.of-room] `run_of_room(address, len)` returns the run of the first `len` places of the room at `address`. The runtime allocated that room as it would a `Buffer[T]` of capacity `len`, and the caller filled those places with values of `T`. The run owns the room and those values.
32. r[module.rt.run.rest] `rest()` returns the `Ptr[T]` of the first value the run still holds, and `remaining()` how many values it still holds.
33. r[module.rt.run.hand-over] `hand_over()` gives every value the run still holds to the caller, which moved their bytes out first: the run then holds none, and drops none.
34. r[module.rt.run.next] `next()` moves the first value the run still holds out and returns it in `.Some`, or returns `.None` when it holds none.
35. r[module.rt.run.drop] `Run[T]` implements [`Drop`](#r-module.rt.drop.decl): dropping a run drops the values it still holds, in order, then frees its room.

> **Note.** A read and a write of the same value back move it out. A
> read whose result is discarded drops the value in place.

> **Why.** These are Rust's `ptr::read`, `ptr::write` and `&*ptr`. One
> count per value held is moved by a read and taken by a write. This lets
> std's collections place, move, lend and drop their elements with no other
> intrinsic. A buffer is Rust's `RawVec`: it owns memory and nothing in
> it, so the collection over it owns its length and its elements.
> The two string views are Go's `rawstring` and `unsafe.StringData`, so
> concatenation, comparison, and slicing are std code over bytes.

## Module Initialization

This section defines which modules initialize, in what order, and what their
top-level code may do.

> **Note.** [Shared enum constructor data](08-data-and-enums.md#r-data.shared.module-init) are part of their declaring module's initialization.

1. r[module.init.script] A **script** is an entry module whose top-level executable statements are the entry behavior and which has no `main` declaration.
2. r[module.init.entry-module.selected] An **entry module** is the module that a program starts from. That is a module that the toolchain selects in a package, or the file of a single-file program.
3. r[module.init.entry.statements-before-main] An entry module with `main` runs requirement-free top-level initialization before `main`; it is not a script.
4. r[module.init.program-instance] A **program instance** is one instantiated program (native image or Wasm module graph) together with its module storage, provider bindings, and execution state.

```hd complete
pub fn main() -> void:
    pass   # an executable entry module, not a script
```

### Initialization Order

1. r[module.init.use-graph] Before execution, the compiler resolves the use graph reachable from the selected script or executable entry module. Its edges include `pub use` lines, so it may have loops that the [module graph](#module-graph) does not.
2. r[module.init.cycle] A **module cycle** is a strongly connected component of that graph: modules that use each other, or one module alone as a trivial cycle.
3. r[module.init.cycle.once] Every reachable cycle is initialized exactly once per program instance, after every other cycle it uses has been initialized.
4. r[module.init.cycle.ready-order] When several cycles are otherwise ready, the least fully qualified module identity in each cycle orders them lexicographically.

> **Why.** Ordering by module identity makes initialization independent of
> filesystem enumeration.

```hd complete
start := +1

fn total() -> i32:
    start + 1

demo := total()
```

#### Order Inside A Cycle

Top-level statements of a cycle run in dependency order, then in file
order, as Go orders the variables of one package:

```text filesystem-layout
# src/shop/catalog.hd
use super.prices

let featured = prices.price_of("tea")  # runs after prices.markup

# src/shop/prices.hd
use super.catalog

let markup = 5

pub fn price_of(sku: string) -> i32:
    catalog.base_price(sku) + markup
```

1. r[module.init.cycle.dependency] A top-level statement depends on each top-level binding of its cycle in its transitive read set. The read set is computed as for [definite initialization](#definite-initialization), across every module of the cycle.
2. r[module.init.cycle.step] A cycle initializes one top-level executable statement at a time. Each step runs the earliest remaining statement whose dependencies are all initialized.
3. r[module.init.cycle.earliest] Statements are ordered by fully qualified module identity, then by source position.
4. r[module.init.constant] A top-level binding is **constant-initialized** when all of these hold. A failed evaluation of its `e`, such as an overflow or a division by zero, is an error. Error: `const-evaluation-failed`.
   - Its statement binds one name with `x := e` or `let [mut] x[: T] = e`, and is not the inner binding of a chain `a := b := e`.
   - It is not in a REPL input.
   - `e` is a constant value of the binding's type. A **constant value** is one of these:
     - a constant expression of an integer type, `bool` or `char`. It may use literals, parentheses, the unary operators `-`, `+`, `~` and `!`. It may also use the arithmetic, bitwise, shift, comparison and logical operators, and names of the module's `:=` bindings. It is evaluated as [`types.generic.const.evaluate`](04-type-system.md#r-types.generic.const.evaluate) evaluates a const argument;
     - a list literal of type `List[T]` with no spread, whose items are constant expressions of such a `T`, or none;
     - `box(v)` of a constant value `v`, of a shared counted reference type `*T`;
     - a struct literal that names every field, with no spread, whose fields are constant values.
   - Such a binding has its value before any statement of any module runs, and its statement does nothing when it runs. No statement of a cycle waits for it.
   - A test's re-initialization gives a written one its value back before the statements run again.
   - A binding of a float, a string or another type stays an ordinary statement, as does one whose initializer is not a constant value.
   - A constant list's items, and a boxed constant, are in static memory, made once for the program. No count changes a boxed constant, and it is never freed. A list grows off its static items as it grows off any other room. A write to an item changes the item in place.
   - A constant-initialized binding of a list, a box or a struct gets its value when the initialization of its module's cycle starts. A binding in a static slot follows the same timing.
   - A constant-initialized binding in a static slot gets its value when the initialization of its module's cycle starts. This happens before any statement of the cycle runs, and not before every module's. A binding has a static slot when a reference refers to it, in a threaded program, or in a session.
5. r[module.init.cycle.stuck] When statements remain and none of them is ready, they form an initialization cycle, which is an error. Error: `top-level-read-before-initialization`.

> **Note.** In a cycle of one module, definite initialization makes every
> statement ready in turn, so its statements run in source order.

> **Why.** The standard library's allocator state must be ready before
> any initializer allocates, whatever order a module cycle runs in. As in
> C++, where constant initialization precedes dynamic initialization, a
> binding whose value the compiler can compute is never waiting to run.

### Top-Level Statements

1. r[module.init.declarations] Within one module, named declarations are available before initialization.
2. r[module.init.source-order-single] In a cycle of one module, top-level executable statements run in source order. A larger cycle follows [Order Inside A Cycle](#order-inside-a-cycle).
3. r[module.init.uses] Use declarations do not execute as statements.
4. r[module.init.binding] Top-level bindings are initialized at their statement, before later function bodies may access them.
5. r[module.init.storage] Their storage remains available to functions in that module for the lifetime of the program instance.
6. r[module.init.no-step] A module with no top-level executable statements has no observable initialization step.

```hd complete
count := +0

fn demo() -> i32:
    count + 1   # storage lives for the program instance
```

### Definite Initialization

1. r[module.init.definite] Before accepting a top-level executable statement, the compiler checks the transitive read set of each function or closure it references. Every top-level binding in that set must already be initialized. Error: `top-level-read-before-initialization`.
2. r[module.init.definite.implicit] References passed as values and functions reached by trait dispatch, interpolation, iteration, or another implicit call are included.
3. r[module.init.definite.dispatch] A trait method call through a generic bound or a dynamic trait value reaches every implementation of that method in the module.
4. r[module.init.definite.whole-module] This definite-initialization check covers the whole module value-flow and call graph.
5. r[module.init.definite.local] The check is local to one module.

```text mixed lang/modules/module-initialization/transitive-uninitialized-binding.hd
first := apply(first_name)  # error: top-level-read-before-initialization
let names: List[string] = ["Ada"]

fn apply(callback: fn() -> string) -> string:
    callback()

fn first_name() -> string:
    names[0]
```

> **Note.** An implementation can compute the check from a per-function
> summary of the top-level bindings each function reads, combined bottom-up
> over the module's call graph. It never needs another module's function
> bodies. Ordering a larger group combines the same summaries across the
> group's modules, after their bodies are checked.

### Entry Behavior

1. r[module.init.script-body] After dependency initialization, a script executes its top-level statements as that module's initialization.
2. r[module.init.script-driver] A script's top level is a suspension driver context, as `main!`'s body is, so it may make bang calls. The whole script runs as one suspending entry. It stays one module, and `hd` replays no statement. The top level of any other module is not a driver context, also when it is an entry module that has a `main`.
3. r[module.init.script-profile] A script declares no requirement row. Its top level may use every host capability trait of the [default profile](../cli/command-line.md#r-cli.host.default-profile), as a REPL input may by [`cli.repl.host.default-profile`](../cli/command-line.md#r-cli.repl.host.default-profile).
4. r[module.init.script-try.reference-values] A `?` at a script's top level leaves the script as `main!` leaves with a `Result[void, *dyn Error]`. The operand is a `Result` whose error type implements `Error`. An `.Err` is then handled by [Entry Results](#entry-results): the host prints it, and the script exits with the status of its `report()`. A `?` on an optional there is an error. Error: `invalid-result-propagation`.
5. r[module.init.main] An executable package then invokes `main` after its entry module has initialized.
6. r[module.init.tests] Test runners initialize the module under test and the modules it uses before running its test cases.
7. r[module.init.test-cases] The `it` calls of a `tests:` block or a test module, and their bodies, are not part of module initialization.
8. r[module.init.script-empty] An entry module with no `main` and no top-level executable statements is a script with no entry behavior. Running it does nothing and exits with status 0.
9. r[module.init.tests.no-entry] A test run runs no entry behavior. So the module under test is not an entry module in it, even when it is a script or a [task](../cli/command-line.md#tasks).
10. r[module.init.tests.initialization-empty-row] A script's top-level statements are then its module initialization, which must be requirement-free by [`module.init.requirement-free.non-script`](#r-module.init.requirement-free.non-script). Error: `missing-requirement`.

```text mixed lang/modules/module-initialization/script-test-init-requirement.hd
# tasks/seed.hd, under `hd test`
fn rows() -> List[string]: ["apple", "pear"]

println("seeded ${rows().len()} rows")  # error: missing-requirement

tests:
    use std.testing.assert_equal

    it("seeds two rows"):
        assert_equal(rows().len(), 2)
```

> **Why.** A test run never runs `main`, and a script's top level plays
> the part of `main`. The runner binds no host for initialization, so a
> tested script keeps its work in `main`, as a Go or Rust program does.

A script reads, waits, and ends on an error, with no `main!`:

```hd complete
use std.console.read_line
use std.time.{ms, sleep}

sleep!(ms(10))
name := read_line!()?                  # an .Err ends the script with status 1
println("hello ${name.unwrap_or("world")}")
```

> **Why.** A script is the REPL's top level kept in a file. The REPL
> already runs an input as a driver context under the default profile, so
> a script that works there works from a file. Making `main!` necessary
> for one bang call would send every quick script through a boilerplate
> entry point.

### Requirement-Free Initialization

1. r[module.init.requirement-free.non-script] Top-level code in non-entry modules and entry modules with `main` must be requirement-free initialization. Error: `missing-requirement`.
2. r[module.init.requirement-free.operations] It must not use `$.use`, enter a provider scope, make a bang call, or call a callable whose requirement row is not empty.
3. r[module.init.entry.row-free-block-on] An entry module's requirement-free initialization may call `block_on`; its existing forbidden contexts still apply.

```hd complete
limit := +10

fn demo(n: i32) -> bool:
    n < limit   # requirement-free: no $.use, no bang call
```

> **Why.** Only script entry behavior has the default profile.
> Requirements declared by `main` do not authorize its earlier initialization.
> Requirement-free `block_on` remains permitted in entry initialization.

### Program Instances

1. r[module.init.per-instance] This initialization rule governs one program instance.
2. r[module.init.histories] Interactive cell re-execution and durable replay have separate runtime histories, described in [REPL](../cli/command-line.md#repl) and [Determinism](11-requirements-and-suspension.md#determinism).

```hd complete
tests:
    it("each case runs in a fresh instance"):
        _ := +1
```

## Public Uses And Visibility

Declarations are module-private by default, and prefix `pub` makes a
declaration available to other modules:

```text complete lang/grammar/declarations/declarations.hd
pub type UserId(string)

pub struct User:
    pub id: UserId
    pub email: string
```

1. r[module.vis.private-default] Declarations are module-private by default.
2. r[module.vis.pub] Prefix `pub` makes a declaration available to other modules.

### Public Bindings

A public binding is a top-level `const` or `let` binding that other modules import and read.
Its type is written, so an importer checks its uses from the declaration alone:

```text filesystem-layout
# src/codes.hd
pub let EXIT_OK: i32 = 0
pub const EXIT_USAGE: i64 = 2

# src/main.hd
use pkg.codes.{EXIT_OK, EXIT_USAGE}
```

1. r[module.vis.pub.binding] `pub let NAME: T = value` and `pub const NAME: T = value` make a top-level binding available to other modules. Its own module may assign the first and never the second.
2. r[module.vis.pub.binding.type] A public binding writes its type, as every public declaration does ([`module.package.annotated`](#r-module.package.annotated)). Omitting it is an error. Error: `missing-binding-type`.
3. r[module.vis.pub.binding.one-name] A public binding binds one name, with `let` or `const`. `pub` before a pattern or before `NAME := value` is an error. Error: `syntax-error`.
4. r[module.vis.pub.binding.immutable] `pub let mut` is an error. Error: `pub-mutable-binding`.
5. r[module.vis.pub.binding.read-only] Another module reads a public binding and never writes it. An assignment to an imported binding is an error. Error: `not-writable`.
6. r[module.vis.pub.binding.uses] `use` and `pub use` name a public binding as they name a declaration.
7. r[module.vis.pub.binding.init] A read of an imported binding follows [`module.init.binding`](#r-module.init.binding): its module's statement initializes it. In a module cycle, the read is in the reading statement's read set ([`module.init.cycle.dependency`](#r-module.init.cycle.dependency)), so that statement runs after the binding's. A binding whose statement reads it is an error. Error: `top-level-read-before-initialization`.

```text filesystem-layout
pub let mut count = 0     # error: pub-mutable-binding
pub let ANSWER = 42       # error: missing-binding-type
pub ANSWER := 42          # error: syntax-error
pub const LIMIT = 42      # error: missing-binding-type
pub let (lo, hi) = (0, 9) # error: syntax-error

# src/main.hd
use pkg.codes.{EXIT_OK}
fn reset() -> void:
    EXIT_OK = 1           # error: not-writable
```

> **Why.** A module's state changes only through its own code. A module
> that lets others change a value exposes a function that changes it.

### Public Uses

Use `pub use` in a `mod.hd` file to expose a package-facing API:

```text fragment lang/modules/use-forms/uses.hd
pub use pkg.user.types.{User, UserId}
pub use pkg.user.service.{load_user, save_user}
```

Another module can then use the names through the directory module:

```text fragment lang/modules/use-forms/uses.hd
use pkg.user.{User, UserId, load_user}
```

1. r[module.pub-use.facade] `pub use` in a `mod.hd` file exposes a package-facing API, whose names another module can use through the directory module.
2. r[module.pub-use.public-source] A publicly used declaration must already be public in its defining module.
3. r[module.pub-use.binding] `pub use` introduces the same local binding as `use` and additionally exposes that binding to other modules.
4. r[module.pub-use.identity] `pub use` does not create a new declaration identity.
5. r[module.pub-use.chain] A `pub use` chain must end at a declaration. Following each `pub use` of a name to the module it names must reach the module that declares the name.
6. r[module.pub-use.chain.loop] A chain that returns to a `pub use` it has already passed is an error. Error: `re-export-loop`.
7. r[module.pub-use.chain.loop-use] A plain `use` whose name leads into such a loop is an error with the same code. Error: `re-export-loop`.

```text filesystem-layout
# src/shop/a.hd
pub use pkg.shop.b.{Token}  # error: re-export-loop

# src/shop/b.hd
pub use pkg.shop.a.{Token}

# src/main.hd
use pkg.shop.a.{Token}  # error: re-export-loop
```

> **Why.** A `pub use` line makes no edge of the module graph, so a facade
> and its children may use each other. A name still needs one declaration.

### Module Privacy

A module is private to its parent, and the parent can re-export it:

```text filesystem-layout
# src/shop/mod.hd
pub use pkg.shop.{cart}
pub use pkg.shop.ledger.{balance}

# src/shop/orders/line.hd: under shop
use pkg.shop.ledger.{balance}   # valid

# src/report.hd: outside shop
use pkg.shop.{balance}          # valid: through the re-export
use pkg.shop.cart.{total}       # valid: shop re-exports cart
use pkg.shop.ledger.{balance}   # error: private-module
```

1. r[module.vis.parent] A module is visible to its parent and to every module under its parent. Anywhere else it is visible only where its parent re-exports it ([`module.use.facade.module`](#r-module.use.facade.module)) and the parent is itself visible. This holds for every module a path passes through. Error: `private-module`.
2. r[module.vis.parent.root] A package root, a test root or a task root is the parent of its top-level modules. A directory without `mod.hd` is a parent with no re-exports.
3. r[module.vis.parent.fix] When the parent re-exports each declaration that a rejected use names, the diagnostic's fix-it names them through the parent.

```text illustrative-pseudocode
error: src/report.hd:1:1: private-module: `pkg.shop.ledger` is a child module of `pkg.shop`, which does not re-export it, so only `pkg.shop` and the modules below it may use it
    fix: use `pkg.shop.{balance}`, which `pkg.shop` re-exports
```

A rejected use still binds its names, so the module's code checks against
them.

```text filesystem-layout
# money/src/lib.hd
pub use pkg.{coins}

# app/src/main.hd
use dep.money.coins.{cents}     # valid: money's root re-exports coins
use dep.money.ledger.{balance}  # error: private-module
```

> **Note.** std's root module re-exports its public modules, so
> `use std.collections.Deque` works from every package.
> Implementation modules stay private; [`std.rt`](#r-module.rt.std-only)
> additionally has the std-only restriction.

> **Why.** A folder's modules are its implementation, as a Rust module's
> children are private by default. The parent's `pub use` lines are the one
> place that says what the rest of the package may name.

### Member Visibility

1. r[module.vis.no-package-private] There is no package-private visibility modifier: another module in the same package can use only `pub` declarations.
2. r[module.vis.members] Named fields and inherent methods are module-private unless individually marked `pub`.
3. r[module.vis.variants] Enum variants inherit their enum's visibility.
4. r[module.vis.trait-methods] Trait methods follow their trait's visibility.
5. r[module.vis.impl-target] A usable implementation additionally requires its target type to be visible.

```hd complete
struct User:
    pub name: string
    id: i32
```

### Public Signatures

1. r[module.vis.signature] A public declaration's complete source-level signature must not expose a module-private declaration. Error: `private-type-leak`.
2. r[module.vis.signature.coverage] This check recursively covers function parameters and results, struct fields (every embedded field included), and enum constructor data and payloads. It also covers alias/newtype underlying types, trait bounds, supertraits, public generic arguments, and every requirement-row key. An implementation whose trait and target are both public is covered too: the type each associated type binds, nested types included, must not be module-private. An implementation with a private trait or a private target is not covered.
3. r[module.vis.body] A private implementation detail may occur in a public function body but not in its public typed interface.

```text mixed lang/modules/public-uses-and-visibility/private-type-leak.hd
struct Secret:
    value: string

pub fn reveal() -> Secret:  # error: private-type-leak
    Secret { value: "hidden" }
```

See also: [Field Visibility](08-data-and-enums.md#field-visibility).

## Name Resolution Across Packages

1. r[module.package.identity] An absolute qualified name identifies one declaration after dependency resolution.
2. r[module.package.no-sharing] Two dependencies do not share declarations merely because their package names and source paths match.
3. r[module.package.identity-part] Resolved package identity is part of a declaration's identity.
4. r[module.package.public-surface] A package must not access another package except through declarations reachable from that package's public module surface.
5. r[module.package.separate] Implementations may compile packages separately.

```hd complete
use std.encoding.json.parse
```

### Fully Annotated Declarations

1. r[module.package.annotated] Every public declaration is fully annotated: its complete signature is written in source.
2. r[module.package.annotated.parts] That signature includes parameter and result types, requirement rows, suspension, and generic parameters with their bounds and variance. It also includes the types of public fields and enum data.
3. r[module.package.no-inference] Nothing in a public signature is inferred from a function body.
4. r[module.package.pub-binding] A top-level binding is public only as `pub let NAME: T = value` or `pub const NAME: T = value` ([Public Bindings](#public-bindings)). Another `pub` binding is an error. Error: `syntax-error`.
5. r[module.package.template-private] A private item that a [template](14-annotations.md#r-annot.template.form) body names follows the signature rules of a public declaration.
6. r[module.package.template-private.result] So a private function a template names must declare its result type. Omitting it is an error. Error: `missing-result-type`.
7. r[module.package.template-private.row] Such a function without a requirement clause has the empty row, as [`req.row.omitted.empty-pub`](11-requirements-and-suspension.md#r-req.row.omitted.empty-pub) states for a public function.
8. r[module.package.template-private.no-binding] A template body must not name a top-level binding. Naming one is an error. Error: `template-names-binding`.

```text mixed lang/modules/name-resolution-across-packages/pub-top-level-binding.hd
pub answer := 42  # error: syntax-error
```

```text error-fragment lang/modules/name-resolution-across-packages/template-names-binding.hd
trait Named:
    fn title() -> string

prefix := "The "

impl[T] Named for T by Structure:
    fn title() -> string:
        let mut d = MemberCount { count: 0 }
        _ := T::describe(&mut d)
        prefix + Structure::name()  # error: template-names-binding
```

Here `MemberCount` is a `Describer` that counts members, as in
[Templates](14-annotations.md#templates).

> **Why.** A template is instantiated in the target's module, often in
> another package. Its helpers therefore reach that package's checking
> through the interface, which holds signatures, not inferred results.

### Package Interfaces

A package interface must contain:

| Interface content |
| --- |
| exported declaration identities and complete signatures |
| visibility |
| generic kinds, variance, and bounds |
| requirement rows |
| associated types |
| every module-level implementation head, for coherence |
| each fact's expression and its type |
| each private item a template names and each private type it names, as a hidden item |

1. r[module.interface.contents] A package interface must contain every item in the table.
2. r[module.interface.hidden-item] A **hidden item** is in the interface, but only the code of an instantiated template may name it. Downstream source cannot name it.
3. r[module.interface.generic-bodies] An interface must carry every generic body that a downstream instantiation needs, and may carry other bodies only to enable inlining.
4. r[module.interface.generic-compilation] How generic code is compiled across packages is not observable, as [`types.generic.unobservable`](04-type-system.md#r-types.generic.unobservable) says. An interface fixes no strategy for it.
5. r[module.interface.fact-expressions] A package interface records each [fact](14-annotations.md#r-annot.fact.eval.lazy) of its declarations by the fact's expression and type, not by its value.
6. r[module.interface.fact-runtime] The running program computes a fact's value on first read. Neither interface generation nor the build computes it.
7. r[module.interface.syntax-only] A package interface's signatures and facts therefore come from the package's declarations alone. They depend on no checked function body.
8. r[module.interface.early] A downstream package can be checked as soon as the interfaces of its dependencies are known. It need not wait for their function bodies to be checked or compiled.
9. r[module.interface.coherence] Coherence is checked at link time over the complete set of resolved interface files.
10. r[module.interface.link-reject] Linking may therefore reject a graph even when each package compiled independently.

```hd complete
pub fn total(items: List[i32]) -> usize:
    items.len()   # fully annotated: this signature enters the package interface
```

## Entry Point

The conventional non-suspending entry point is:

```text fragment lang/requirements/requirements-and-suspension.hd
pub fn main() -> void:
    ...
```

1. r[module.entry.definition] An **entry point** is a public top-level function named `main` or `main!` with no parameters.
2. r[module.entry.result-termination] Its result type must implement `std.process.Termination`, as for an ordinary trait bound, so it may be `void`, `ExitCode`, or `Result[T, E]` with `T < Termination` and `E < Error`. Any other result type is an error. Error: `unsatisfied-trait-bound`.
3. r[module.entry.row] It may declare a requirement row.
4. r[module.entry.row.host] Every key in that row must be a host capability trait of the selected runtime profile. Any other key is an error. Error: `nonhost-entry-requirement`.
5. r[module.entry.private-main] A top-level `main` that is not public is an ordinary function and is not an entry point.
6. r[module.entry.suspending] A suspending entry point is spelled `main!`.
7. r[module.entry.private-main.lint] A private top-level `main` or `main!` in an entry module produces the lint message "main is not pub, so it is not the entry point". Warning: `private-main`.
8. r[module.entry.parameters] A public top-level `main` or `main!` in an entry module that declares parameters or generic parameters is an error. Error: `entry-point-parameters`.
9. r[module.entry.private-main.fix] The `private-main` warning must offer a fix-it inserting `pub ` before the function keyword.
10. r[module.entry.private-main.fix.conflict] When adding `pub` could clash with another public `main`, the fix-it must remain a suggestion.

```text mixed cli/lint-private-entry/src/main.hd
fn main() -> void:  # warning: private-main
    pass
```

```text mixed lang/modules/entry-point/entry-point-parameters.hd
pub fn main(args: List[string]) -> void:  # error: entry-point-parameters
    pass
```

> **Why.** Lint suggests adding `pub` before an execution request needs
> an entry point. Checking still accepts private helper functions named `main`.

See also: [Mutable Providers](11-requirements-and-suspension.md#mutable-providers).

### Entry Results

1. r[module.entry.exit-report] When an entry point returns, the process exits with the `u8` held by the `ExitCode` that `report()` returns for its result, as [Exit Status](#exit-status) describes.
2. r[module.entry.err-host-prints] When the result holds an `.Err`, the host prints that error by the rules below before it exits.
3. r[module.entry.err-dynamic.termination] `Result[T, *dyn Error]` is a valid entry result when `T < Termination`, since erased `Error` satisfies `E < Error`.
4. r[module.entry.err-render-chain] The host prints the error's `Display` text. Then it prints each cause that the standard-library `chain` yields after it.
5. r[module.entry.err-render-chain.source-line] Each source is printed on its own line as `source: ` followed by the source's `Display` text.
6. r[module.entry.err-sources-to-stderr] When an entry point returns `.Err(e)`, the host writes the text and `source: ` lines of `e` to standard error. Then it exits with the status that `report()` returns, as [Exit Status](#exit-status) describes.
7. r[module.entry.panic] A panic exits with a distinct nonzero status selected by the runtime profile and poisons the program instance.

```text mixed lang/modules/entry-point/nondisplay-entry-error.hd
pub struct HiddenError: pass

pub fn main() -> Result[void, HiddenError]:  # error: unsatisfied-trait-bound
    .Err(HiddenError {})
```

See also: [Dynamic Trait Values](09-traits.md#dynamic-trait-values),
[Error Trait](09-traits.md#error-trait),
[Cause Chain](../std/error.md#cause-chain).

#### Exit Status

`std.process` declares the exit code and the trait that produces it:

```text type-fragment
pub type ExitCode(u8)

pub trait Termination:
    fn report(self) -> ExitCode
```

1. r[module.entry.exit-code] `std.process` declares the newtype `ExitCode`, whose `u8` is a process exit code. Every `u8` is valid, and 0 means success.
2. r[module.entry.termination] `std.process` declares the trait `Termination`, whose one method is `fn report(self) -> ExitCode`.
3. r[module.entry.termination.void] `void` implements `Termination`; its `report` returns `ExitCode(0)`.
4. r[module.entry.termination.exit-code] `ExitCode` implements `Termination`; its `report` returns the code itself.
5. r[module.entry.termination.result] `Result[T, E]` implements `Termination` when `T < Termination` and `E < Error`.
6. r[module.entry.termination.ok] For `.Ok(value)`, its `report` returns `value.report()`.
7. r[module.entry.termination.err-one] For `.Err(_)`, its `report` returns `ExitCode(1)`.
8. r[module.entry.termination.no-print] `report` only computes the code. The host or test runner prints the error, as [Entry Results](#entry-results) describes.
9. r[module.entry.process-import] `ExitCode` and `Termination` are not prelude names; code imports them from `std.process`, as in `use std.process.ExitCode`.

A program that picks its own code returns an `ExitCode`:

```text complete lang/modules/entry-point/entry-exit-code.hd
use std.process.ExitCode
use std.error.Error

fn count_changes() -> Result[i32, *dyn Error]:
    .Ok(3)

pub fn main() -> Result[ExitCode, *dyn Error]:
    changes := count_changes()?
    if changes > 0: .Ok(ExitCode(1)) else: .Ok(ExitCode(0))
```

A program that needs another code for an error maps its errors in `main`:

```text complete lang/modules/entry-point/main-may-return-an-exit-code-chosen-per-error.hd
use std.process.ExitCode

enum CliError:
    Usage(string)
    Failed(string)

fn run(args: List[string]) -> Result[void, CliError]:
    if args.len() == 0: .Err(.Usage("usage: tool FILE")) else: .Ok(())

pub fn main() -> ExitCode $ Console:
    match run([]):
        .Ok(_) => ExitCode(0)
        .Err(.Usage(text)) =>
            println(text)
            ExitCode(2)
        .Err(.Failed(text)) =>
            println(text)
            ExitCode(1)
```

This `main` prints `usage: tool FILE` and exits with status 2.

> **Why.** One trait serves entry points and tests, as Rust's `Termination`
> does. An exit code concerns the command-line entry, not the error, so
> `Error` has no code. `main` picks codes in one place, as a Rust `main`
> does.

> **Note.** A tool that must exit without printing, such as one that stops
> quietly on a closed pipe, prints what it needs. Then it returns an
> `ExitCode`.

### Entry Arguments

1. r[module.entry.no-arguments] `main` has no source-level arguments.
2. r[module.entry.host-facilities] Process arguments, console access, environment, and other host facilities are requirements supplied by the runtime through the requirement model.

```hd complete
use std.cli.Args

pub fn main() -> void $ Args:
    args := $.use(Args).list()
    _ := args
```

## Wasm Boundary

This section defines runtime profiles, registered boundary functions, the
values that cross a boundary, and the official host boundary.

### Runtime Profiles

1. r[module.profile.definition] A **runtime profile** is a named compile-time set of host capability traits, their boundary adapters, and runtime choices such as panic exit statuses.
2. r[module.profile.trait-access-ref.reference-values] The profile binds each host provider with the access its trait gives, by [`req.mut.entry.trait-access`](11-requirements-and-suspension.md#r-req.mut.entry.trait-access). For a trait with a `&self` or `&mut self` method, the provider is a trait value reference, by [`req.ref.host.reference-values`](11-requirements-and-suspension.md#r-req.ref.host.reference-values).
3. r[module.profile.build] The compiler receives the selected profile as build configuration.
4. r[module.profile.default] The default profile contains at least the prelude `Console` trait.
5. r[module.profile.other] Another profile may add or omit host traits explicitly.
6. r[module.profile.toolchain-names] Profile names are defined by the toolchain. A manifest cannot define a profile.
7. r[module.profile.panic-status] A profile's panic exit status is never 101.

> **Why.** `hd` exits with 101 when it fails itself
> ([`cli.exit.hd-failure`](../cli/command-line.md#r-cli.exit.hd-failure)),
> so a panicking program and a failed build never share a status.

See also: [Mutable Providers](11-requirements-and-suspension.md#mutable-providers).

```hd complete
pub fn main() -> void $ Console:
    println("hi")   # the default profile binds Console
```

### Host Results

A profile's boundary adapter checks every value that comes in from the
host before hd code sees it:

1. r[module.profile.host-result.checked] The adapter checks each value that a call of a host capability trait's method returns against the result type that the method declares. This holds whether the call suspends or not.

| Rule | Declared type | The value must be |
| --- | --- | --- |
| r[module.profile.host-result.integer] Integer | an integer type | an integer within the type's range |
| r[module.profile.host-result.bool] `bool` | `bool` | `false` or `true` |
| r[module.profile.host-result.char] `char` | `char` | a Unicode scalar value |
| r[module.profile.host-result.string] `string` | `string` | valid UTF-8 text |
| r[module.profile.host-result.float] Float | `f32` or `f64` | any value of that width, so a NaN, an infinity, or `-0.0` is never a contract violation |
| r[module.profile.host-result.shape] Composite | an optional, `Result`, tuple, list, map, struct, or enum | of that type's shape, with each element, field, and payload checked against its own declared type |

2. r[module.profile.host-result.no-coercion] The adapter never rounds, truncates, wraps, or otherwise converts a host value to make it fit.
3. r[module.profile.host-result.contract-panic] A value that fails the check is a host fault. The call panics with a message that names the trait and the method and says that the host broke its contract. Panic: `host-contract`.
4. r[module.profile.host-result.status] Like every panic, it poisons the program instance, and an entry point exits with the profile's panic exit status, by [`module.entry.panic`](#r-module.entry.panic).

> **Why.** A host that returns `300` for a `u8` has a bug outside hd.
> Stopping at the boundary names the host, where a silently wrapped value
> would surface later as a wrong answer in hd code.

```hd complete
use std.console.{ConsoleError, ConsoleInput, read_line}

fn demo!() -> Result[string?, ConsoleError] $ ConsoleInput:
    .Ok(read_line!()?)   # the adapter checks the host's answer against the declared result
```

#### Floats At The Host Boundary

A float crosses a live host call as its IEEE 754 value, with no encoding:

1. r[module.profile.host-float.raw] A call of a host capability trait's method passes each `f32` or `f64` argument as a raw IEEE 754 value of that width. It returns each such result the same way.
2. r[module.profile.host-float.special] So a NaN, both infinities, and `-0.0` cross the call unchanged, in either direction.
3. r[module.profile.host-float.nan] A NaN's payload may arrive replaced with the canonical NaN of [`types.display.nan-canonical`](04-type-system.md#r-types.display.nan-canonical).

```hd complete
fn demo(x: f64) -> f64:
    x + 0.5   # floats cross calls as raw IEEE 754 values
```

> **Why.** WIT's `f64`, wasm-bindgen, and the C ABI all pass floats as raw
> IEEE 754 values. Special values need care only when a value becomes text,
> which [`module.boundary.float-bits`](#r-module.boundary.float-bits) covers.

### Registration

1. r[module.register.pub] `pub` is module visibility, not Wasm export registration.
2. r[module.register.explicit] A tool, workflow, or other host-callable function becomes visible only through explicit registration provided by its library.
3. r[module.register.entry] Every registered boundary function is an entry point for provider checking.
4. r[module.register.contract-traits] Its registration contract selects a runtime profile and declares which requirement traits that profile can bind.
5. r[module.register.application] That bindable set may include application traits such as `Database` when the adapter explicitly supports them.
6. r[module.register.row] Every key in the registered function's row must be in that bindable set, and the host must bind all of them before invocation.
7. r[module.register.failure] Otherwise registration or startup fails before user code executes.

```hd complete
pub fn main() -> void:
    pass   # a tool becomes host-callable only through its library's explicit registration
```

### Boundary-Safe Values

Registered boundaries initially allow recursively structural values:

- primitive scalar types and `string`;
- tuples;
- `List[T]` and `Map[K, V]` whose contents are boundary-safe;
- structs and enums whose complete fields and payloads are boundary-safe;
- `T?` and `Result[T, E]` whose contained types are boundary-safe;
- counted references `*T` and `*mut T` to boundary-safe values, which cross
  as their referent's value tree ([`module.boundary.sharing`](#r-module.boundary.sharing));
- unions whose members are boundary-safe. A union crosses as the enum of its
  cases ([`types.union.representation`](04-type-system.md#r-types.union.representation)):
  its case's tag, then that case's payload.

1. r[module.boundary.allowed] Registered boundaries initially allow the recursively structural values in the list above.
2. r[module.boundary.never-result] A host capability method may also declare `never` as its whole result: its call never returns. If the host answers it anyway, the call panics with a message that names the trait and the method. A result that fails its check gets the same treatment. Panic: `host-contract`. `never` crosses nowhere else, neither as an argument nor inside another type.
3. r[module.boundary.not-safe] Dynamic trait values (including `Inspectable` values), `std.meta.TypeId`, closures, and live runtime handles are not boundary-safe.
4. r[module.boundary.rows] Requirement-row entries are host bindings and are not serialized parameters.
5. r[module.boundary.erased-error] In particular, the erased error `std.error.Error` never crosses a registered boundary.
6. r[module.boundary.domain-error] A registered function returns a boundary-safe error type, such as a domain error enum, and code converts an erased error to such a type explicitly.

```hd complete
struct User:
    name: string

fn demo(user: User) -> string:
    user.name   # a struct crosses: recursively structural values are boundary-safe
```

> **Note.** An error type with a member of type `Error` is therefore not
> boundary-safe either. Before such an error crosses a boundary, code
> converts it with the standard-library `report_of` to an `ErrorReport`,
> a boundary-safe snapshot of its message and causes.

See also: [Error Trait](09-traits.md#error-trait).

### Boundary Encoding

1. r[module.boundary.tree] Boundary values have tree semantics.
2. r[module.boundary.cycle] Encoding a cycle is a boundary error, whether hd encodes the value for the host or the host encodes it for hd. Either way it ends the program as a panic does. It prints `panic: boundary-cycle`, and the entry point exits with the profile's panic exit status, by [`module.entry.panic`](#r-module.entry.panic). Boundary failure: `boundary-cycle`.
3. r[module.boundary.cycle.tracked] The encoder finds a cycle at a value that it reaches again on its path. In hd, only a counted reference `*T` or `*mut T` can close a cycle. Thus hd's encoder tracks those whose referent type can reach that type again. The host's encoder tracks a struct value with fields, a list, and a map, but not an enum value.
4. r[module.boundary.sharing] When an acyclic graph shares a node, each incoming path encodes a duplicate tree value, and decoding does not restore sharing.
5. r[module.boundary.map-decode] Decoding a map invokes the key type's ordinary `Eq` and `Hash` implementations.

```hd complete
use std.hash.Hash

@derive(Eq, Hash)
struct Tag:
    id: i32

fn demo() -> void:
    let mut table: Map[Tag, string] = {}
    table[Tag { id: +1 }] = "one"   # decoding a map invokes Eq and Hash
```
5. r[module.boundary.decoder-panic] If either panics, the adapter reports a boundary failure and does not enter the registered function. Boundary failure: `boundary-decoder-panic`.
6. r[module.boundary.decoder-poison] The adapter treats that event as an ordinary poisoning panic: the program instance must be discarded.
7. r[module.boundary.float-bits] A boundary value or host-call result serialized as text, as in a replay record, writes an `f64` as its IEEE 754 bit pattern. That is 16 lowercase hex digits, most significant first.
8. r[module.boundary.float-bits.f32] An `f32` is written the same way, as 8 lowercase hex digits.
9. r[module.boundary.float-bits.nan] A NaN is first replaced with the canonical NaN of [`types.display.nan-canonical`](04-type-system.md#r-types.display.nan-canonical).

| Value | `f64` text |
| --- | --- |
| `1.0` | `3ff0000000000000` |
| `-0.0` | `8000000000000000` |
| positive infinity | `7ff0000000000000` |

> **Why.** A float's bits make its text exact, while a NaN, an infinity,
> or `-0.0` has no JSON number.

#### Private Fields At A Boundary

A struct type with a private field crosses a boundary only through that
type's `Serialize` and `Deserialize` implementations
([serialization opt-in](14-annotations.md#serialization)):

```text error-fragment lang/modules/wasm-boundary/boundary-derived-round-trip.hd|lang/modules/wasm-boundary/boundary-private-field-no-traits.hd|lang/modules/wasm-boundary/boundary-badge-result-private-field.hd
use std.encoding.{Serialize, Deserialize}

@derive(Serialize, Deserialize)
pub struct Token:
    pub owner: string
    secret: i64

pub struct Badge:
    pub owner: string
    code: i64

pub trait Vault:  # a host capability of the selected runtime profile
    fn keep(&self, token: Token) -> Token
    fn badge(&self) -> Badge  # error: boundary-private-field
```

1. r[module.boundary.out] A value of a struct type with a field that is not `pub` crosses a boundary out of hd only when the type implements `std.encoding.Serialize`.
2. r[module.boundary.in] Such a value crosses a boundary into hd only when the type implements `std.encoding.Deserialize`.
3. r[module.boundary.serialize.exact] A value of a type that implements `std.encoding.Serialize` crosses out of hd as exactly what its `serialize` writes. Private fields the implementation does not write do not cross.
4. r[module.boundary.serialize.failure] If a value's serialization fails at a boundary, the caller sees a `host-contract` panic.
5. r[module.boundary.deserialize.exact] A value crosses into hd only as built by its type's `std.encoding.Deserialize` implementation; a `deserialize` error is a `host-contract` panic the caller sees.
6. r[module.boundary.deserialize.no-dyn] Deserialization at a boundary never selects a type from the data: the target type comes from the signature.
7. r[module.boundary.public] A struct type whose fields are all `pub` crosses in either direction without either trait. An enum's payloads have no visibility, so they need neither trait.
8. r[module.boundary.direction] A registered function's arguments cross into hd, and its result crosses out. A host capability method's arguments cross out of hd, and its result crosses in.
9. r[module.boundary.error] A boundary signature whose type, or a type inside it, would cross without the trait its direction needs is an error, reported at that signature. Error: `boundary-private-field`.
10. r[module.boundary.sequence] A struct type that implements [`std.rt.AsSpan[T]`](#r-module.rt.as-span.decl), with a boundary-safe `T`, crosses out of hd as a list of `T`. The list contains the `span_len()` values at `span_base()`, in order. When it also implements [`FromListLiteral[T]`](../std/iter.md#r-std-iter.literal.traits), such a list crosses into hd as `literal_with_capacity(n)` and one [`literal_extend_run`](../std/iter.md#r-std-iter.literal.extend-run) of the `n` decoded values. A `List[u8]`'s wire form is its bytes.
11. r[module.boundary.map-traits] A struct type that implements [`FromMapLiteral[K, V]`](../std/iter.md#r-std-iter.literal.traits), with boundary-safe `K` and `V`, crosses into hd as a map. Call `literal_with_capacity(n)`, then use one `literal_insert` per decoded entry, in order. When `&C` implements `Iterable[(&K, &V)]` through a cursor that implements `ExactSizeIterator`, it crosses out as a map. That map contains the cursor's `len()` entries in order.
12. r[module.boundary.collection-first] These two rules decide before [`module.boundary.out`](#r-module.boundary.out), [`module.boundary.in`](#r-module.boundary.in) and [`module.boundary.public`](#r-module.boundary.public). Such a type crosses as its sequence or map, with or without private fields, and needs neither `Serialize` nor `Deserialize`.
13. r[module.boundary.not-safe.error] A host capability method signature whose type, or a type inside it, is not boundary-safe is an error, reported at that signature.

   Such types are a function or closure type, a suspension, and a provider context `$.Context[$ Row]` (its requirement bindings are no data, by [`module.boundary.rows`](#r-module.boundary.rows)). They also include `never` anywhere but the method's whole result, and a local reference `&T` to anything but a host handle. A union is not boundary-safe when one of its members is not. Trait values passed to the host are unsafe at the boundary. So are returned values of std traits other than host handle traits. Error: `boundary-not-safe`.

> **Why.** A host is one more format. A type's `serialize` decides what
> leaves hd, and only its `deserialize` can rebuild private state on the
> way in. A redacting implementation redacts for the host exactly as
> for JSON.

> **Note.** The standard library's `Duration`, `Timestamp`, and `Instant`
> implement both traits, so a `Clock` provider's results cross into hd
> ([Time](../std/time.md#serialization)).

### Instances And Threads

1. r[module.instance.one-thread] A program instance runs its own code on one thread. Only a crossing closure whose marker is `Send` may run on another thread of the same memory ([Execution Domains](#execution-domains)).
2. r[module.instance.no-atomics] The language has no source-level atomics.
3. r[module.instance.parallel-wire] Instances run in parallel only by exchanging values: `Wire` values at a crossing, or boundary-safe values through the host.
4. r[module.instance.disjoint] Their heaps, mutable globals, and suspension drivers are disjoint.

```hd complete
fn demo() -> i32:
    +1   # an instance's own code runs on one thread, with no atomics
```

### Host Boundary

1. r[module.host.wasm] The official compiler targets Wasm only.
2. r[module.host.rc-runtime] The official runtime manages values with reference counting and cycle collection and uses a WASI-compatible host boundary.
3. r[module.host.providers] Authority-bearing providers originate at that boundary.
4. r[module.host.boundary-abi] How values, strings included, cross the host boundary is an implementation detail, not part of the language.
5. r[module.host.tooling-hooks] Hooks that a toolchain adds for development, testing, or tracing are implementation tooling, not a language boundary.
6. r[module.host.requirements] Every host facility is injected through an ordinary requirement trait.
7. r[module.host.capability-set] The eventual standard capability-trait set is runtime and library work.
8. r[module.host.abi] The exact host ABI and the registration APIs are runtime and library specification work.

```sh
hd build --release src/main.hd   # the official compiler targets Wasm
```

> **Note.** hd has no `extern` declaration. A host trait is hd's foreign
> function interface. Its provider is JavaScript, C that a package ships,
> or Rust that an embedder registers, by
> [`module.register.application`](#r-module.register.application) and
> [Package Host Traits](#package-host-traits).

### Package Host Traits

A package host trait declares an interface whose implementation the invoker supplies:

```text fragment lang/modules/wasm-boundary/host-declaration-marker.hd
@host
pub trait Surface:
    fn render!(&mut self, commands: List[string]) -> void
```

1. r[module.host.package.marker] Bare `@host` marks a package-owned public trait as a host capability trait.
2. r[module.host.package.target] `@host` on any other declaration or member is an error. Error: `decorator-target-kind`.
3. r[module.host.package.bare] Arguments and type arguments on `@host` are errors. Error: `decorator-target-kind`.
4. r[module.host.package.fact] `@host` is a compiler marker and attaches no fact value.
5. r[module.host.package.identity] A fetched host trait's nominal identity includes its canonical package host path, exact selected version, and package-relative trait path.
6. r[module.host.package.local-identity] A local host trait's nominal package identity hashes its package's directory relative to the root package's directory. The same source gives the same identity in any directory, and moving the package relative to the root requires rebinding.
7. r[module.host.package.fake] A package host trait uses ordinary requirement rows, `$.use`, and `$.with` replacement.
8. r[module.host.package.js-values] JavaScript package providers receive and return JavaScript values rather than serialized text.
9. r[module.host.package.js-integers] A structural 64-bit integer crosses as `BigInt`, and a narrower structural integer crosses as `Number`.
10. r[module.host.package.js-private-serde] A private-field value crosses through its directional `Serialize` or `Deserialize` implementation, with Serde integers represented as `BigInt`.
11. r[module.host.package.js-private-floats] A Serde float crosses as `Number` while retaining its numeric kind and finite IEEE 754 bits, including negative zero.
12. r[module.host.package.native-values] Native package providers receive and return owned Rust values, by the [native value table](#native-value-table), rather than serialized text. An argument holding a recursive type's value is lent as `&T`, and the host drops it after the call.
13. r[module.host.package.native-enums] An enum crosses as a Rust enum with the same variant names and payload field names.
14. r[module.host.package.native-private-serde] A private-field value crosses through its directional `Serialize` or `Deserialize` implementation as a typed Serde tree. The tree keeps integer width and finite float bits, including negative zero.
15. r[module.host.package.native-handles] A returned host handle crosses as a generated handle trait object held in its instance's registry.
16. r[module.host.package.native-parity] A native provider and a JavaScript provider of the same trait observe the same hd values.
17. r[module.host.package.not-generic] A host capability trait, whether `@host` or a runtime profile's, declares no type parameters. Neither does a program trait whose values a host method returns as host handles. The error is reported at the trait's type parameter list. Error: `boundary-not-safe`.
18. r[module.host.package.no-assoc] Such a trait declares no associated type, and neither does any of its supertraits: the host binds no projection. The error is reported at the trait. Error: `boundary-not-safe`.
19. r[module.host.package.one-instance] Such a trait's supertraits reach each trait at one argument list at most, as in `Base[i32]` but not also `Base[string]`. A provider has one member per method name. Conflicting argument lists are reported at the trait. Error: `boundary-not-safe`.
20. r[module.host.package.contract-source-names] The package host contract records source names for structurally represented structs, enums and method parameters.
21. r[module.host.package.c-types] A package host trait bound to a C provider declares only methods whose parameter and result types are rows of the [C value table](#c-value-table). Error: `boundary-not-safe`.
22. r[module.host.package.c-references] In such a trait, local references to numbers and lists of numbers are boundary-safe. So are local references to types implementing [`std.rt.AsSpan[T]`](#r-module.rt.as-span.decl) for numeric `T`. The C function may use these references only until the call returns.
23. r[module.host.package.c-span] Such a reference to an `AsSpan[T]` passes the `span_base()` address and `span_len()`. A `&mut` one lends those values in place: C writes them with no copy made first.
24. r[module.host.package.c-aligned] The address the host passes for such a reference is a multiple of its number type's size. A reference at another address fails the call. Boundary failure: `host-contract`.
25. r[module.host.package.c-suspend] A suspending method of such a trait takes only numbers and `bool`. Its result is a number, `List[u8]`, or a `Result` of one of them with an `i32` error. Error: `boundary-not-safe`.
26. r[module.host.package.c-no-supertraits] Such a trait declares no supertraits: its C function table holds its own methods, in source order. Error: `boundary-not-safe`.
27. r[module.host.package.c-handles] An immediately returning method of such a trait may return a trait value reference for a program trait. This is a returned host handle. That trait is bound to the same C provider and is held to these rules too.
28. r[module.host.package.c-js-views] For such a trait, JavaScript providers receive certain local references as typed arrays over guest memory. These references point to numbers, lists of numbers or an `AsSpan[T]` of numbers. A provider may read the array, and write it for `&mut`, only until the call returns.
29. r[module.host.package.native-references] A method of a package host trait that returns at once may take the local references that [`c-references`](#r-module.host.package.c-references) makes boundary-safe, whatever provider the trait binds. A reference to an `AsSpan[T]` lends its span, as [`c-span`](#r-module.host.package.c-span) says.
30. r[module.host.package.native-borrows] A native provider receives such a reference as a Rust `&T`, `&mut T`, `&[T]` or `&mut [T]` over guest memory, by the [native value table](#native-value-table). The borrow ends when the call returns, so the provider cannot keep it.
31. r[module.host.package.native-js-views] A JavaScript provider receives such a reference as the typed array that [`c-js-views`](#r-module.host.package.c-js-views) describes. It may read the array, and write it for `&mut`, only until the call returns.
32. r[module.host.package.native-reference-checks] Before a native provider's call, the host checks that each such reference lies in the guest heap. Its address must be a multiple of its number type's size. It also checks that no `&mut` one overlaps another reference of the call. A reference that fails a check fails the call. Boundary failure: `host-contract`.
33. r[module.host.package.native-references-suspend] A suspending method of a package host trait takes no local reference, since its call can outlive the caller's frame. Error: `boundary-not-safe`.

> **Why.** The invoker binds one provider for a host trait, and one host
> object behind a handle. No instance of a generic trait would choose it.

```text mixed lang/modules/wasm-boundary/host-declaration-call.hd
@host()  # error: decorator-target-kind
pub trait Surface:
    fn render!(&mut self, commands: List[string]) -> void
```

See also: [Package Host Declarations](../cli/command-line.md#package-host-declarations), [Runtime Profiles](#runtime-profiles), [Host Boundary](#host-boundary).

#### Native Value Table

A native package provider sees each hd boundary value as an owned Rust value:

| hd boundary value | Native Rust value |
| --- | --- |
| `void`, `bool`, `char` | `()`, `bool`, `char` |
| Structural integer or float | The Rust scalar of the same width |
| `string`, bytes | `String`, `Vec<u8>` |
| List, tuple, public record | `Vec<T>`, tuple, named struct |
| `Map[K, V]` | `Vec<(K, V)>`, in the map's order |
| Enum | Rust enum with the same variant and payload field names |
| Optional, result | `Option<T>`, `Result<T, E>` |
| Private-field type | Typed Serde tree |
| Returned host handle | Generated handle trait object |
| `&T`, `&mut T`, `T` a number type | `&T`, `&mut T`, borrowed for the call |
| `&List[T]`, `&mut List[T]`, `T` a number type | `&[T]`, `&mut [T]`, borrowed for the call |

#### C Value Table

A package's `[host]` table binds a trait to a C provider, and each
method's types then map to C types:

| hd type | C type |
| --- | --- |
| `bool`, integers, `f32`, `f64` | the C type of the same width; `usize` is `size_t` |
| `&T`, `&mut T`, `T` a number type | `const T *`, `T *` |
| `&List[T]`, `&mut List[T]`, `T` a number type | `const T *`, `T *`, then a `size_t` length |
| `&C`, `&mut C`, `C` an `AsSpan[T]`, `T` a number type | `const T *`, `T *`, then a `size_t` length |
| `string` | `const uint8_t *` to its UTF-8 bytes, then a `size_t` length, with no NUL |
| a returned host handle | `void *`, the library's handle object |
| a suspending method's result: a number, `List[u8]`, or `Result[` one of them `, i32]` | completed through the call's token |

```text error-fragment cli/host-c-value-table/src/main.hd
@host
pub trait Disk:   # bound to C by its package's [host] table
    fn read!(&mut self, into: &mut List[u8]) -> i64   # error: boundary-not-safe
    fn put(&mut self, row: Row) -> i32                 # error: boundary-not-safe
```

> **Why.** A suspending call outlives its frame when it is cancelled, so
> it holds no pointer into the instance. C has no layout for a struct, so
> a C shim flattens it.

See also: [C Providers](../cli/command-line.md#c-providers).

### Closable Handles

A closable runtime handle reports a use after close with its module's
`Closed` error, and a `using!` binding disposes it:

```text complete lang/modules/wasm-boundary/closable-handle-closed.hd
use std.ops.AsyncDisposable

pub enum StoreError:
    Missing(key: string)
    Closed

pub trait Session < AsyncDisposable:
    fn get!(&mut self, key: string) -> Result[string, StoreError]
    fn close(&mut self) -> Result[void, StoreError]
```

1. r[module.resource.closed] A closable runtime handle's operations return its module's error type, which has the payload-free variant `Closed`.
2. r[module.resource.closed.after] Once the handle is closed or disposed, every further operation returns `.Err(Closed)` and must not trap or access the host resource.
3. r[module.resource.close.repeated] Closing is itself an operation, so a repeated close returns `.Err(Closed)`.
4. r[module.resource.aliases] This checked behavior applies through every alias.
5. r[module.resource.async-disposable] A closable runtime handle's trait has `std.ops.AsyncDisposable` as a supertrait, so a [`using!` binding](06-control-flow.md#using-bindings) disposes the handle.
6. r[module.resource.dispose] Disposing a handle closes it and reports nothing. Disposing a closed handle does nothing.

> **Why.** `Closed` inside the module's own error lets `?` carry a use
> after close as any other failure of the module, as Go's `net.ErrClosed`
> does. A close that can fail stays an explicit call that returns a
> `Result`, since `dispose!` reports nothing.

## Execution Domains

An **execution domain** is a place code runs: a thread, a worker
instance, a server, a device, or a run of a job queue. This section
defines what may cross into another domain, and how a call reaches code
of another target.

```text complete
use std.meta.Wire

struct Photo:
    width: u32
    pixels: List[u8]

impl !Copy for Photo

fn post[T < Wire](value: T) -> T:
    value

fn demo(photo: Photo) -> u32:
    post(photo).width   # every field of Photo is Wire, so Photo is Wire
```

### Domains And Crossings

```hd complete
use std.meta.Wire

fn submit(run: fn() -> i32 + Wire) -> i32:
    run()

fn demo(n: i32) -> i32:
    submit(fn() -> i32: n + 1)  # n travels as data if the domain changes
```

1. r[module.domain.value] Code reaches a domain only through a value it holds, a **domain value**. No type names one domain.
2. r[module.domain.target] A **target** is one executable of the package, by [`cli.exe.table`](../cli/command-line.md#r-cli.exe.table), and its output.
3. r[module.domain.build] A **build** compiles every target of the package once. Each of its outputs carries the same **build ID**.
4. r[module.domain.same-build] Every domain runs code of one build. A crossing sends the identity of code the destination already has, and data; it never sends code.
5. r[module.domain.crossing] A **crossing** is a call that runs code in another domain. It passes a closure for a [crossing parameter](07-functions.md#crossing-closures), or calls a remote trait's method on a stub.
6. r[module.domain.other-build] A peer of another build refuses every crossing before any code runs, with `CrossError.OtherBuild`.
7. r[module.domain.build-id] Every target of a build has the same build ID, though each checks only what it reaches, by [`cli.exe.reach`](../cli/command-line.md#r-cli.exe.reach). The ID hashes the toolchain and each library and executable module of the package.

> **Why.** A crossing that names code the peer already has needs no code
> transport, no content hash and no sandbox. A deploy is then one refusal
> the caller can match, not undefined behavior.

### Markers

A **marker** is a trait with no members that extends `Marker`. Each kind
of domain names the marker its values need:

```text complete
use std.meta.{Marker, Send, Wire}

pub trait GpuData < Marker   # a library's marker for one kind of device

struct Point:
    x: f64
    y: f64

fn post[T < Wire](value: T) -> void:
    pass

fn share[T < Send](value: T) -> void:
    pass

fn demo(p: Point) -> void:
    post(p)    # every field is Wire
    share(p)   # and Send
```

1. r[module.marker.definition] A marker is a trait that extends `Marker` and declares no members. Its implementations say what may cross into one kind of domain.
2. r[module.marker.std] `std.meta` declares `Marker`, `Send` and `Wire`, and `Send` and `Wire` extend `Marker`. Code imports them where it writes them, as in `use std.meta.Wire`.
3. r[module.marker.members] A trait that extends `Marker` and declares a member is an error, reported on the member. Error: `invalid-marker-trait`.
4. r[module.marker.not-copy] A marker bounds its `Self` by `Copy` only when it names `Copy` among its supertraits, as every trait does ([`ref.copy.trait.explicit`](13-values-and-references.md#r-ref.copy.trait.explicit)). A type that is not `Copy` may have a marker.
5. r[module.marker.structural] A struct, enum, tuple, union, optional, `Result`, `List`, `Map`, `Set` or newtype follows this rule. It has a marker when every field, payload, member, element, key and base type has it. A recursive type has it when no path through its parts reaches a part that lacks it, so a cycle holds.
6. r[module.marker.supplied] The compiler supplies those implementations, as it supplies `Copy`'s, by [`trait.sealed.supplied`](09-traits.md#r-trait.sealed.supplied). A generic type has a marker at each instance whose parts have it.
7. r[module.marker.address] A [`Ptr[T]`](#r-module.rt.ptr.type) holds the value of `T` at its address, so `T` is one of its parts. So a type that keeps values behind a `Ptr` field, as [`Buffer[T]`](#r-module.rt.buffer.type) does, has a marker only when they do.
8. r[module.marker.explicit] A type has a marker that rule 5 does not give it only through an explicit implementation. [Implementation Ownership](09-traits.md#implementation-ownership) places it beside the marker or beside the type.
9. r[module.marker.explicit.only] A type with an explicit implementation of `Send`, `Sync` or `Wire` has each of the three only through an explicit implementation. Rule 5 gives it none. Where such a type is a part of another type, its implementations answer for it. So [`std.sync.Arc`](../std/sync.md#arc), which holds only an address, is `Send` and `Sync` when its implementations say so, and never `Wire`.
10. r[module.marker.sealed] `Send` and `Wire` are sealed: only the compiler and the standard library supply their implementations, by [`trait.sealed.send`](09-traits.md#r-trait.sealed.send) and [`trait.sealed.wire`](09-traits.md#r-trait.sealed.wire).
11. r[module.marker.parameter] A type parameter has a marker only through its bound, as in `T < Wire`.
12. r[module.marker.unsatisfied] A type argument that lacks a marker its bound names is an error. Error: `unsatisfied-trait-bound`.
13. r[module.marker.unsatisfied.part] For `Send` and `Sync` errors on structs or enums, the message names the first field whose type lacks the marker.
14. r[module.marker.kind] A marker names a kind of domain, never one domain. Which device or worker holds a value is known only at run time.
15. r[module.marker.wire] A `Wire` value crosses into separate memory as a self-contained tree, by [`module.boundary.tree`](#r-module.boundary.tree).
16. r[module.marker.send] A `Send` value may be copied, moved or lent to another thread of the same memory.
17. r[module.marker.sync] `std.meta` also declares `Sync`, which extends `Marker`. It is sealed as `Send` is: only the compiler and the standard library supply its implementations.
18. r[module.marker.sync.meaning] A `Sync` value holds no counted buffer, so threads that read it at once change no count.
19. r[module.marker.sync.leaf] Numbers, `bool`, `char` and `never` are `Sync`. `string` holds a counted buffer and is not `Sync`. `List` and `Map` own their elements, so each is `Sync` when its elements are, by [`module.marker.sync.structural`](#r-module.marker.sync.structural).
20. r[module.marker.sync.structural] A struct, enum, tuple, union, optional, `Result` or newtype is `Sync` when every field, payload, member and base type is.
21. r[module.marker.sync.refs] `&T` and `&mut T` are `Sync` when `T` is. A counted reference, a trait value reference, a provider and a function value are not `Sync`.
22. r[module.marker.send.counts] Counts are never atomic: a copy or a drop changes a buffer's count with a plain add, on every thread. A value that several threads own at once is held by a standard library type over atomic operations.

`Wire` and `Send` are checked separately, so a value may have one and not
the other:

| Rule | Type | `Wire` | `Send` |
| --- | --- | --- | --- |
| r[module.marker.table.scalar] Scalars | numbers, `bool`, `char` and `string` | yes | yes |
| r[module.marker.table.composite] Composites | the types of rule 5 | when every part is | when every part is |
| r[module.marker.table.remote] Remote references | `*mut dyn T` with `T < Remote` | yes, as its home, interface, object number and token | no |
| r[module.marker.table.shared-sync] Shared local references | `&T` | no | when `T` is `Send` and `Sync` |
| r[module.marker.table.writable] Writable local references | `&mut T` | no | no |
| r[module.marker.table.counted] Counted references | `*T`, `*mut T`, and every other trait value reference | no | no |
| r[module.marker.table.provider] Providers | a provider value, and a provider context | no | no |
| r[module.marker.table.closure] Crossing closures | a closure literal for a crossing parameter | when every capture is | when every capture is |
| r[module.marker.table.fn-value] Function values | every other value of a function type | no | no |

```text mixed lang/modules/execution-domains/markers/marker-trait-with-member.hd|lang/modules/execution-domains/markers/wire-implementation-is-sealed.hd|lang/modules/execution-domains/markers/box-field-is-not-wire.hd
use std.meta.{Marker, Wire}

trait Tagged < Marker:
    fn tag(&self) -> string  # error: invalid-marker-trait

struct Point:
    x: i32

impl Wire for Point  # error: sealed-trait-implementation

struct Holder:
    target: *mut Point

fn post[T < Wire](value: T) -> void:
    pass

fn demo(h: Holder) -> void:
    post(h)  # error: unsatisfied-trait-bound
```

> **Why.** A thread that shares memory may borrow, so `&T` may be `Send`;
> a separate memory gets only a copy, so no reference is `Wire`. A box is
> neither, since its count and loan state are not atomic. A copy would
> split one object into two. Counts are never atomic, so two threads that
> read one buffer at once, and copy out of it, race on its count. `Sync`
> rules that out as Rust's does: `&T` is `Send` only for a `Sync` `T`,
> one with no counted buffer.

> **Why.** A cycle holds for the same reason a derived bound's does
> ([`annot.bound.recursive`](14-annotations.md#r-annot.bound.recursive)),
> and as Rust's auto traits have it. Only a part on some path can make a
> value unsafe to cross. A type whose parts grow at each step, such as
> `More(List[Grow[List[T]]])`, is decided the same way.

> **Note.** `Wire` is not the host boundary's boundary-safe set
> ([Boundary-Safe Values](#boundary-safe-values)). A box is boundary-safe
> but not `Wire`, and a remote reference is `Wire` but not boundary-safe.

See also: [Copy](13-values-and-references.md#copy),
[Sealed Traits](09-traits.md#sealed-traits),
[Crossing Closures](07-functions.md#crossing-closures).

### Remote Traits

A **remote trait** is a trait that extends `Remote`. Its methods are the
only code that a domain of another target may run:

```text complete
use std.remote.{CrossError, Remote}

struct User:
    id: i64
    name: string

enum UserError:
    Missing(id: i64)

trait Users < Remote:
    fn load_user!(&mut self, id: i64) -> Result[User, UserError | CrossError]

struct Fixed:
    user: User

impl Users for Fixed:
    fn load_user!(&mut self, id: i64) -> Result[User, UserError]:   # no CrossError here
        if id == self.user.id:
            return .Ok(self.user)
        .Err(UserError.Missing(id))

fn demo!(users: &mut Fixed) -> string:
    match users.load_user!(7):
        .Ok(user) => user.name
        .Err(._0(error)) => "missing"
        .Err(._1(cross)) => "not sent"
```

1. r[module.remote.std] `std.remote` declares `Remote`, a sealed trait with no members that the compiler supplies for every type, by [`trait.sealed.remote`](09-traits.md#r-trait.sealed.remote).
2. r[module.remote.trait] A trait that extends `Remote`, directly or through another remote trait, is a remote trait.
3. r[module.remote.only-entry] A domain of another target runs only methods of remote traits. Nothing else of the program is reachable from outside its target.

Every method of a remote trait obeys R1:

4. r[module.remote.r1.bang] It is a bang method. Error: `invalid-remote-method`.
5. r[module.remote.r1.wire] Its parameter types, its success type and its error type are `Wire`, so no function value appears in them at any depth. Error: `invalid-remote-method`.
6. r[module.remote.r1.generic] It declares no generic parameter. Error: `invalid-remote-method`.
7. r[module.remote.r1.row] It has no requirement row. Its implementation reaches what it needs through its own fields. Error: `invalid-remote-method`.
8. r[module.remote.r1.trait-generic] A remote trait may be generic, and the type a home serves fixes its type arguments.

It also obeys R2, which keeps a call's own failure apart from the
implementation's errors:

9. r[module.remote.r2.result] Its declared result is `Result[V, E | CrossError]`: an error type that is a union of exactly two members, the second `CrossError`. Error: `invalid-remote-method`.
10. r[module.remote.r2.impl] An implementation of the method declares `Result[V, E]`, the trait's result without `CrossError`. Another result is an error. Error: `trait-method-signature`.
11. r[module.remote.r2.public] Every call of the method has the trait's result. This applies on a concrete value, through a generic bound, through `&dyn` or `*mut dyn`, and through a method value.
12. r[module.remote.r2.wrap] A call that runs the implementation returns its error as case `_0`.
13. r[module.remote.r2.raw] The implementation's own result reaches only the dispatcher of [`module.remote.handle-call`](#r-module.remote.handle-call).
14. r[module.remote.r2.cross] Only a stub returns case `_1`, and it describes the one call it is returned from.
15. r[module.remote.r3.returned] A method may return a remote reference to a new object. The home that ran the call serves that object too.

```text mixed lang/modules/execution-domains/remote-traits/remote-method-not-bang.hd|lang/modules/execution-domains/remote-traits/remote-method-closure-parameter.hd|lang/modules/execution-domains/remote-traits/remote-method-generic.hd|lang/modules/execution-domains/remote-traits/remote-result-without-cross-error.hd|lang/modules/execution-domains/remote-traits/remote-implementation-with-cross-error.hd
use std.remote.{CrossError, Remote}

enum SortError:
    Empty

trait Sorter < Remote:
    fn sort(&mut self, rows: List[i64]) -> Result[List[i64], SortError | CrossError]  # error: invalid-remote-method
    fn sort_by!(&mut self, rows: List[i64], key: fn(i64) -> i64) -> Result[List[i64], SortError | CrossError]  # error: invalid-remote-method
    fn pick![T](&mut self, rows: List[T]) -> Result[T, SortError | CrossError]  # error: invalid-remote-method
    fn count!(&mut self) -> Result[usize, SortError]  # error: invalid-remote-method

trait Counter < Remote:
    fn count!(&mut self) -> Result[usize, SortError | CrossError]

struct Fixed:
    n: usize

impl Counter for Fixed:
    fn count!(&mut self) -> Result[usize, SortError | CrossError]:  # error: trait-method-signature
        .Ok(self.n)
```

> **Why.** A remote method is an endpoint another program calls. Its
> types must cross and no caller may pick the code it runs, as with gRPC
> and Swift's distributed actors. An implementation without
> `CrossError` cannot pass on another call's failure as its own.

### Remote References

```hd complete
use std.remote.{CrossError, Remote}

enum CountError:
    Empty

trait Counter < Remote:
    fn count!(&mut self) -> Result[usize, CountError | CrossError]

type CounterRef = *mut dyn Counter  # a stub away from home
```

A **remote reference** is a `*mut dyn T` of a remote trait `T`. It refers
to an object that one domain serves, the object's **home**.

1. r[module.remote.ref.home] On its home a remote reference is the object itself. Anywhere else it is a **stub**: a value of a type that the compiler generates for `T`.
2. r[module.remote.ref.wire] A remote reference is `Wire`. It crosses as its home, its interface, its object number and a token.
3. r[module.remote.ref.not-send] A remote reference is not `Send`, since a stub calls through its own transport.
4. r[module.remote.stub] The compiler generates a stub type for each remote trait whose objects a target can hold away from home. It also generates the stub's trait implementation. A stub holds no implementation code.
5. r[module.remote.stub.send] A stub's method encodes its arguments and sends them through its transport, with the build ID, the interface and the method's number.
6. r[module.remote.stub.reply] It returns an answer that ran as the decoded result, with the error as case `_0`. A refusal or a transport failure is case `_1`.
7. r[module.remote.stub.decode] An answer that does not decode is `._1(CrossError.Unknown)`, never a panic.
8. r[module.remote.interface] Every frame names its interface: the trait's path and type arguments, numbered once per build. Every target of a build numbers each trait's methods alike.
9. r[module.remote.session] A remote reference that leaves its target carries an unguessable token bound to the session it was sent to. Its home refuses a call from any other session with `WrongHome`.
10. r[module.remote.lease] Each call renews the reference's lease, and a call in progress holds it. Its home drops the object when the lease expires, and refuses a later call with `WrongHome`.
11. r[module.remote.send-own] Only a domain that has a home sends a reference to one of its own objects. Any other domain refuses to send one, with `WrongHome`.
12. r[module.remote.decoded] A decoded remote reference takes the transport its frame came on as its home's.
13. r[module.remote.codec] Every `Wire` type that a target sends or receives gets a generated codec, the tree encoding of [`module.boundary.tree`](#r-module.boundary.tree).

> **Note.** What must last or travel is stored as plain data, such as an
> id, and looked up again. This gives the new holder its own reference.

### Crossing Errors

```hd complete
use std.remote.CrossError

fn might_have_run(error: CrossError) -> bool:
    match error:
        .Unknown => true
        _ => false
```

`std.remote` declares the enum `CrossError`, which says how one crossing
failed:

| Rule | Case | Meaning | The call ran |
| --- | --- | --- | --- |
| r[module.cross.unreachable] Unreachable | `Unreachable` | the call never left | no |
| r[module.cross.unknown] Unknown | `Unknown` | it left and no answer came, including a timeout, a crash at the destination, or an answer that does not decode | maybe |
| r[module.cross.other-build] Other build | `OtherBuild` | the destination runs another build and refused | no |
| r[module.cross.wrong-home] Wrong home | `WrongHome` | the call named an object its destination does not serve | no |

1. r[module.cross.decl] `CrossError` has exactly the four payload-free cases in the table above.
2. r[module.cross.one-call] A `CrossError` describes the one invocation it is returned from.
3. r[module.cross.cancel] Abandoning a task that waits on a crossing, by [`req.abandon.host`](11-requirements-and-suspension.md#r-req.abandon.host), sends a cancel. The call's outcome is then `Unknown`.
4. r[module.cross.no-return] A value that moved into a crossing never comes back through an error.

### Remote Built-Ins

`std.remote` declares two built-ins, which the compiler lowers, and the
items that the stubs and dispatchers it generates name:

| Item | Declaration |
| --- | --- |
| `Transport` | `trait Transport:` with `fn call!(&mut self, frame: List[u8]) -> Result[List[u8], CrossError]` |
| `Session` | `struct Session:` with `pub id: string` |
| `Rooted[S]` | `struct Rooted[S]:` with `pub root: S` and `pub session: Session` |
| `Reply` | `enum Reply:` with `Ran(payload: List[u8])` and `Refused(error: CrossError)` |
| `Home[S, C]` | the objects one domain serves, each with its session, token and lease, and a request factory `fn!(&C) -> Result[Rooted[S], Refused]`; its fields are private |
| `remote` | `fn remote[T < Remote](transport: *mut dyn Transport) -> *mut dyn T` |
| `handle_call` | `fn handle_call![S, C](home: &mut Home[S, C], rooted: &mut Rooted[S], frame: List[u8]) -> List[u8]` |

1. r[module.remote.items] `std.remote` declares the items in the table above with those shapes, and `Refused`, a struct with the field `pub reason: string`.
2. r[module.remote.builtin.remote] `remote::[T](transport)` returns the root object at the far end of `transport`, as a stub of type `*mut dyn T`.
3. r[module.remote.builtin.remote.trait] Its one type argument is a remote trait, not a type, as `$.use(K)` takes a requirement key. A generic remote trait writes its arguments, as in `remote::[Call[string, void, TodoError]]`.
4. r[module.remote.builtin.remote.not-remote] A type argument that is not a remote trait is an error. Error: `unsatisfied-trait-bound`.
5. r[module.remote.handle-call] `handle_call!` answers one call frame for a home whose root type is `S`, and returns an encoded `Reply`. The compiler generates its body for each `S`.
6. r[module.remote.handle-call.root] `S` must implement a remote trait. Error: `unsatisfied-trait-bound`.
7. r[module.remote.handle-call.build] The body first checks the frame's build ID. Another build is `Reply.Refused(.OtherBuild)`.
8. r[module.remote.handle-call.object] It then finds the object the frame names, and checks its token and lease against `rooted.session`. A failed check is `Reply.Refused(.WrongHome)`.
9. r[module.remote.handle-call.interface] It checks that the object serves the frame's interface. Another interface is `Reply.Refused(.WrongHome)`.
10. r[module.remote.handle-call.untrusted] It decodes the method number and the arguments as untrusted input. A frame that fails to decode is `Reply.Refused(.WrongHome)`, never a panic.
11. r[module.remote.handle-call.run] It then calls the method's implementation and answers `Reply.Ran` with the encoded `Result[V, E]`.
12. r[module.remote.handle-call.session] The session comes from `rooted`, never from the frame. Each object that a method returns is recorded with that session.

```text mixed lang/modules/execution-domains/remote-builtins/remote-builtin-non-remote-trait.hd
use std.remote.{Remote, Transport, remote}

trait Page:
    fn show(&mut self, text: string) -> void

fn demo(transport: *mut dyn Transport) -> void:
    page := remote::[Page](transport)  # error: unsatisfied-trait-bound
```

> **Why.** A `Reply` envelope lets a caller tell a refusal apart from an
> application result, so a refused call never decodes as one. The session
> comes from the home's own check of the call, such as a cookie, so a
> frame cannot claim another caller's objects.

See also: [Execution Domains](#execution-domains),
[Requirement Keys](11-requirements-and-suspension.md#requirement-keys).

## Tooling, ABI, And Unsupported Extensions

1. r[module.tooling.abi] The exact Wasm component boundary and registration mechanism belong to the runtime ABI.
2. r[module.unsupported.visibility] hd-lang has no package-private visibility or independent visibility for enum variants and trait methods.

```hd complete
enum Choice:
    Yes
    No

fn demo() -> Choice:
    Choice.Yes   # variants share the enum's visibility
```

See also: [Command Line](../cli/command-line.md), which defines package tooling: package
mode, executables, tasks, and the `hd` commands.

## Runtime Path Dialect

```hd mixed lang/modules/runtime-path-dialect/outside-std.hd
use std.rt.path_is_windows # error: std-only-use

pub fn main() -> void:
    pass
```

1. r[module.rt.path-dialect.fact] The std-only intrinsic `std.rt.path_is_windows() -> bool` returns whether the runtime host's immutable path dialect is Windows rather than POSIX.
2. r[module.rt.path-dialect.pure] This intrinsic requires no capability or requirement row and reads no environment variable.
3. r[module.rt.path-dialect.lazy] The runtime obtains the fact lazily on first use and retains it for subsequent calls in the same guest instance.
4. r[module.rt.path-dialect.unused] An unused intrinsic links no dialect import or cache and performs no host query.

> **Why.** A portable WebAssembly module selects the host path dialect at runtime, without making pure lexical operations require system authority.
