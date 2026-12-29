#!/usr/bin/env bash
# The scopes of one push: which job families its changed paths can affect.
# The Already tested job writes them to its outputs, and the jobs skip on
# a `false` (.github/workflows/test.yml).
#
#   scripts/ci-scope.sh BASE [HEAD]   the paths `git diff BASE HEAD` names
#   scripts/ci-scope.sh --each [HEAD] one verdict per path read from stdin
#
# Prints `key=value` lines:
#   run           the Windows and macOS host jobs
#   packages      the crate package job
#   conformance   the eight driver conformance shards
#   driver-tests  the three driver Rust test shards
#
# The driver scopes follow the crate graph, as Bazel's and Buck's
# affected-target selection does: a change runs a job when it touches a
# crate in the job's dependency closure, or a file outside the crates
# that the job reads. The closure starts at hd_driver: its normal, build
# and dev dependencies, then the normal and build dependencies of each
# crate reached, read from every crates/*/Cargo.toml at HEAD. The files
# outside the crates are named below, from what the driver's tests read
# today (include_str!, CARGO_MANIFEST_DIR joins, the examples inventory).
# check-ci-scope-fixtures fails when a crate in the closure names a
# repository path this list does not cover.
#
# cost: one `git diff`, one `git show`, one `git ls-tree` and one
# `git cat-file --batch` per run, then one awk pass over the manifests and
# the changed paths: O(manifest bytes + changed paths).
set -euo pipefail

each=false
if [ "${1:-}" = --each ]; then
  each=true
  head=${2:-HEAD}
else
  base=${1:?usage: scripts/ci-scope.sh BASE [HEAD] | --each [HEAD]}
  head=${2:-HEAD}
fi

if [ "$each" = true ]; then
  changed=$(cat)
else
  changed=$(git diff --no-renames --name-only "$base" "$head")
  # `grep -q` stops at its first match. Through a pipe that fails the
  # writer of a long list, and `pipefail` then reads as no match, so grep
  # reads the list from a here-string.
  if grep -qE '(^|/)(Cargo\.toml|Cargo\.lock|build\.rs)$|^(tools/(tasks/publish-crates|src/publish_crates)\.hd$|scripts/ship-host\.ts|host/|\.github/|rust-toolchain)' <<< "$changed"; then
    echo "packages=true"
  else
    echo "packages=false"
  fi
  if grep -qE '^(vendor/|crates/hd_engine/|crates/hd_native/|crates/hd_host_abi/|crates/hd_run_native/|crates/hd_cache/|crates/hd_run_wasmtime/|crates/hd_run/|crates/hd_command/|crates/hd_stages/|crates/hd_stages_code/|crates/hd_stages_wasmtime/|selfhost/src/durable/|tools/(src/conformance/|tasks/cli-conformance)|host/|\.github/|Cargo\.lock$|Cargo\.toml$|rust-toolchain)' <<< "$changed"; then
    echo "run=true"
  else
    echo "run=false"
  fi
fi

# The programs that every link of the driver runs, the lexer of short texts,
# the columns of std, the program that reads each hd.toml, and the one that
# writes the host bindings, as cargo embeds them: their lines of
# selfhost/STAGES name each input, a file or a folder.
stages=$(git show "$head:selfhost/STAGES" | awk '
  $1 == "front:" || $1 == "syntax:" || $1 == "opt:" || $1 == "code:" || $1 == "lex:" || $1 == "std:" || $1 == "packages:" || $1 == "host_abi:" {
    for (i = 2; i <= NF && $i != "of"; i++) print "selfhost/" $i, "selfhost/" $i "/"
  }
' | tr '\n' ' ')
[ -n "$stages" ] || { echo "ci-scope: selfhost/STAGES lists no stage of the driver" >&2; exit 2; }

manifests=$(git ls-tree --name-only "$head" crates/ | sed 's|$|/Cargo.toml|')
{
  printf '%s\n' "$manifests" | sed "s|^|$head:|" | git cat-file --batch
  printf '%s\n' '@@changed'
  printf '%s\n' "$changed"
} | LC_ALL=C awk -v each="$each" -v stages="$stages" -v files="$(printf '%s\n' "$manifests" | tr '\n' ' ')" '
  # Inputs outside the crates. A prefix ending in "/" names a tree.
  BEGIN {
    nfile = split(files, file, " ")
    split("lib/ host/ vendor/ .cargo/ .github/ scripts/ci- scripts/build-stages.sh scripts/stage0.sh scripts/ship-host.ts selfhost/STAGES selfhost/STAGE0 " stages " Cargo.toml Cargo.lock rust-toolchain.toml KNOWN_FAILURES.tsv package.json .node-version", conformance_inputs, " ")
    split("spec/ bench/ examples/ selfhost/ README.md website/guide/ website/tour/ docs/compiler/ docs/examples.tsv .agents/skills/hd-lang/ crates/hd_command/tests/cases/samples/", test_inputs, " ")
    part = "manifest"; index_ = 0; remaining = -1
  }
  function covers(prefix, path) {
    return prefix ~ /\/$/ || prefix == "scripts/ci-" ? substr(path, 1, length(prefix)) == prefix : path == prefix
  }
  # git cat-file --batch: "<object> blob <size>", the bytes, then a newline;
  # "<name> missing" for a crates/ entry without a manifest.
  part == "manifest" && $0 == "@@changed" { part = "changed"; close_graph(); next }
  part == "manifest" && remaining < 0 && / missing$/ { index_++; next }
  part == "manifest" && remaining < 0 && $2 == "blob" {
    index_++; dir = file[index_]; sub(/\/Cargo\.toml$/, "", dir)
    remaining = $3 + 1; section = ""; next
  }
  part == "manifest" && remaining >= 0 {
    remaining -= length($0) + 1
    if (remaining <= 0) remaining = -1
    line = $0; sub(/[ \t]*#.*/, "", line)
    if (line ~ /^\[/) {
      section = line
      # [dependencies.NAME] and [target.X.dependencies.NAME]
      if (match(line, /dependencies\.[A-Za-z0-9_-]+\]$/)) {
        name = substr(line, RSTART + 13, RLENGTH - 14)
        edge(dir, kind(line), name)
      }
      next
    }
    if (section == "[package]" && match(line, /^name[ \t]*=[ \t]*"[^"]+"/)) {
      value = substr(line, RSTART, RLENGTH); sub(/^name[ \t]*=[ \t]*"/, "", value); sub(/"$/, "", value)
      package_dir[value] = dir
    }
    if (section ~ /dependencies\]$/ && match(line, /^[A-Za-z0-9_-]+[ \t]*(=|\.)/)) {
      name = substr(line, RSTART, RLENGTH); sub(/[ \t]*(=|\.)$/, "", name)
      edge(dir, kind(section), name)
    }
    next
  }
  function kind(header) { return header ~ /dev-dependencies/ ? "dev" : "normal" }
  function edge(from, k, to) { edges[from] = edges[from] " " k ":" to }
  # A worklist over the manifests: hd_driver with its dev dependencies,
  # then every crate reached with its normal and build dependencies.
  function close_graph(   stack, top, here, n, i, part_, k, to, target) {
    if (!("hd_driver" in package_dir)) { print "ci-scope: no hd_driver manifest" > "/dev/stderr"; exit 2 }
    top = 1; stack[1] = package_dir["hd_driver"]; root = stack[1]
    while (top > 0) {
      here = stack[top]; top--
      if (here in closure) continue
      closure[here] = 1
      n = split(edges[here], part_, " ")
      for (i = 1; i <= n; i++) {
        k = substr(part_[i], 1, index(part_[i], ":") - 1)
        to = substr(part_[i], index(part_[i], ":") + 1)
        if (k == "dev" && here != root) continue
        if (!(to in package_dir)) continue
        target = package_dir[to]
        if (!(target in closure)) stack[++top] = target
      }
    }
  }
  function in_closure(path,   dir) {
    if (path !~ /^crates\//) return 0
    dir = path; sub(/^crates\/[^\/]+/, "&\n", dir); sub(/\n.*/, "", dir)
    return dir in closure
  }
  function conformance_input(path,   i) {
    if (in_closure(path)) return 1
    if (substr(path, 1, 17) == "spec/conformance/" && substr(path, 1, 21) != "spec/conformance/cli/") return 1
    for (i in conformance_inputs) if (covers(conformance_inputs[i], path)) return 1
    return 0
  }
  function test_input(path,   i) {
    if (conformance_input(path)) return 1
    for (i in test_inputs) if (covers(test_inputs[i], path)) return 1
    return 0
  }
  part == "changed" && $0 != "" {
    c = conformance_input($0); t = test_input($0)
    if (each == "true") print $0 "\t" (c ? "true" : "false") "\t" (t ? "true" : "false")
    any_c = any_c || c; any_t = any_t || t
  }
  END {
    if (part != "changed") exit
    if (each != "true") {
      print "conformance=" (any_c ? "true" : "false")
      print "driver-tests=" (any_t ? "true" : "false")
    }
  }
'
