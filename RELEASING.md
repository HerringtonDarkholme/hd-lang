# Releasing hd

Releases are tagged versions only. There is no nightly channel.
During 0.x, any minor release may break compatibility. Pin an exact
`vX.Y.Z` for a fixed compiler; `latest` is for consumers that accept updates.

## Cut a version

Start with a clean branch based on current main, with tags fetched, an
existing hd with an in-process engine, as a released one has (`HD`, or `hd` on PATH), the repository's
Rust toolchain, and an authenticated `gh` command.
Run:

```sh
bash scripts/hd-tools.sh release 0.0.4
```

The command requires a canonical `X.Y.Z` greater than the highest existing
version tag, which must be an ancestor of the branch. It updates the shared
Cargo version, exact workspace dependency pins and Cargo.lock. It prepends
CHANGELOG.md with commit subjects since the last tag, grouped by their
`Fixes #N` issues and current issue titles. The Breaking list comes from
retired rule IDs in the spec tool's inventories, including older spec
layouts. Ungrouped commits remain under Other changes.

Before running it, rename `## Unreleased` in [BREAKING.md](BREAKING.md)
to `## vX.Y.Z — DATE`, add an empty `## Unreleased` above it, and commit.
BREAKING.md is the readable account of what breaks and how to migrate;
the retired rule IDs in CHANGELOG.md are only the raw list.

It creates the local commit `Release vX.Y.Z` and annotated tag `vX.Y.Z`.
**It never pushes.** Review the manifest, lockfile and changelog before
pushing the commit to main through the normal review process. Once it is
on main, a human pushes its tag:

```sh
git show v0.0.4
# Push only after reviewing the local release commit.
git push origin v0.0.4
```

Do not create a release tag on a different commit: the workflow checks that
the tag names the manifest's version and a commit on main. Main's Test state
at that commit is reported as a notice, not a gate (owner): main
is often red for reasons the shipped binary doesn't show. The release's own
four native builds and archive smoke tests are what gate it.
Packaging runs the repository tools on the release commit's own hd, with
`HD_STD` pointing at the bootstrap std tree until the new SDK has its own.

## What the workflow does

`.github/workflows/release.yml` builds the shipped `dist` profile on four
native runners. The targets are Linux x86_64 and aarch64, macOS aarch64,
and Windows x86_64 MSVC. One more Linux job goes first: it runs an `hd`
that counts its branches on `selfhost`, and the four builds use that profile
(`scripts/hd-profile.sh`), as do the published crates. On Linux the runtime
of standalone programs without the network is linked with musl
(`scripts/static-runtime.sh`). Each runner packs its binary,
`.node-version`, the complete plain `lib/std` tree with its generated
`hd-std.manifest`, and in `lib/stages` the machine code of the compiler's own
programs that the binary does not hold as its own code, which that binary
writes (`hd --stage-images`). It unpacks into a fresh directory and runs
`hd --version` and a hello-world program on `native`, with an empty `PATH`, an
empty cache and no `HD_STD` override. This verifies the shipped SDK without
Node or checkout sources, and that a first run compiles no stage.
No cross-compilation is used. Branch host jobs reuse the same archive producer
with their existing optimized `hd_command/dist` binary, verifying relocation
on each host platform without another Rust build.

The release receives four archives named `hd-TARGET.tar.gz` (`.zip` on
Windows), plus SHA256SUMS. The publisher verifies each transferred archive
against its producing job's SHA-256 before assembling the combined file.
Notes give the commit and the exact version's CHANGELOG.md section.
If that section exceeds GitHub's 125,000-character release-body limit,
the complete text is attached as `CHANGELOG-vX.Y.Z.md`, included in
SHA256SUMS, and linked from the body. No entries are truncated.

For a pushed tag, the registry job first runs the package dry run, then
`bash scripts/hd-tools.sh publish-crates --publish`. The **owner** provides the repository
secret `CARGO_REGISTRY_TOKEN`. Without it, the job emits a notice and skips
both registry steps. Binary releases still work. No token is needed for a
manual dry run.

The workflow header records runner-minute estimates and hard job budgets.
Build caches are target-specific; every archive still receives its own
native smoke test. GitHub's documented native runner labels are used:
[runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners).

## Validate with a draft

Once the workflow is on main, dispatch it:

```sh
gh workflow run release.yml --ref main
```

Manual dispatch takes the same four build, smoke-test, transfer and
checksum steps. It creates a draft named `dry-run-vVERSION-RUN_ID`, with
the source SHA in its notes. It never publishes a version or uploads to
crates.io. A rerun of the same workflow run replaces that draft's assets.
Drafts are not `latest` and are not a substitute for a human pushing a
reviewed version tag.

To try the release-cut command without publishing, use a local test branch,
run it with the next version, and inspect its commit, annotated tag and
CHANGELOG.md. Leave that test version local; do not push its tag.

## Recover a partial release

- A failed version-cut command before committing restores the files and
  index entries it changed. If committing succeeded but tagging failed,
  inspect the release commit and create its annotated tag locally; no
  remote state has changed.
- If one native build failed, fix the cause before releasing; do not drop a
  target. Rerunning all jobs refreshes the complete four-target artifact set.
- If asset upload stopped, rerun the publisher while all four build
  artifacts remain available, or rerun the whole workflow. It reuses the
  release and replaces assets by name, using GitHub CLI's documented
  [clobber behavior](https://cli.github.com/manual/gh_release_upload).
- If a registry upload stopped, rerun that job after fixing the cause.
  The publisher skips crate versions already on crates.io. It verifies
  packaged sources before uploading; no workspace checkout is published by
  accident. A first publication can wait for crates.io's new-crate rate limit.

Never move a published `vX.Y.Z` tag. A source fix gets a newer release.
Only the setup action's convenience `v1` tag moves as that action is updated.

## Consumers

After the first version release is published, the separate
[`HerringtonDarkholme/setup-hd`](https://github.com/HerringtonDarkholme/setup-hd)
composite action installs a verified prebuilt archive. Consumers choose
`latest` or an exact release tag, and can request Node from the archive's
`.node-version`. hd-skill's check-examples workflow is the first consumer.
hd-lang's own CI does not use it: its repository tools run on the
compiler built from the same commit.
