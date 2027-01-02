#!/usr/bin/env bash
# The second half of CI's Build job (.github/workflows/test.yml), beside the
# packing and the uploads of the test binaries: std beside the built `hd`, the
# list of files that every job needs, and the smoke test of the release
# archive. The first `hd` command compiles the compiler's stages, and the
# archive holds them too, so this takes most of a minute, and nothing in it
# reads what the uploads do.
#
#   scripts/ci-sdk.sh start  runs it as a process of its own and returns
#   scripts/ci-sdk.sh files  waits until target/ci-files.txt is whole
#   scripts/ci-sdk.sh smoke  waits for the end, prints the log, and fails if
#                            any part failed
#
# It reads target/ci-build.json, ci-build.tsv and ci-test-files.txt, and
# target/release/hd as `hd` on PATH.
#
# cost: each part once a run; a wait looks for one file five times a second,
# for 10 minutes at most.
set -euo pipefail
cd "${BASH_SOURCE[0]%/*}/.."
log=target/ci-sdk.log
ready=target/ci-sdk.ready
status=target/ci-sdk.status

# Waits for a file of "$@", the last of which is there at the end.
await() {
  local file
  while [ "$SECONDS" -lt 600 ]; do
    for file in "$@"; do
      if [ -e "$file" ]; then return; fi
    done
    sleep 0.2
  done
  echo "::error::the SDK was not ready after 10 minutes"
  cat "$log"
  exit 1
}

case "${1:-}" in
  start)
    rm -f "$log" "$ready" "$status"
    nohup bash scripts/ci-sdk.sh run > "$log" 2>&1 < /dev/null &
    ;;
  run)
    # Under its name only when it is whole.
    trap 'echo "$?" > "$status.new"; mv "$status.new" "$status"' EXIT
    node scripts/bootstrap-tools-std.ts target/ci-build.json
    export HD=hd HD_STD="$PWD/target/tools-bootstrap/lib/std"
    bash scripts/hd-tools.sh std-assets native target/ci-build.json target/release/lib/std
    bash scripts/hd-tools.sh std-assets native target/ci-build.json target/tools/lib/std
    # The compiler's suites, whose program some tests in Rust ask too.
    cp "$(HD="$PWD/target/release/hd" bash scripts/hd-suites.sh --program)" target/tools/
    # Everything but the test binaries, which the job packs by shard.
    {
      cut -f3 target/ci-build.tsv | sort -u | comm -23 - target/ci-test-files.txt
      echo target/ci-tests.tsv
      echo target/tools
      echo target/release/lib/std
      echo target/stages/hd-stages.manifest
      printf '%s\n' target/stages/*.wasm
      bash scripts/hd-tools.sh std-assets artifact target/ci-build.json
    } > target/ci-files.txt
    touch "$ready"
    unset HD_STD
    # The release's, which the smoke test packs and runs.
    bash scripts/static-runtime.sh
    bash scripts/hd-tools.sh release-workflow smoke-native target/ci-build.json
    ;;
  files)
    await "$ready" "$status"
    if [ ! -e "$ready" ]; then
      cat "$log"
      exit 1
    fi
    ;;
  smoke)
    await "$status"
    cat "$log"
    exit "$(cat "$status")"
    ;;
  *)
    echo "usage: scripts/ci-sdk.sh start|files|smoke" >&2
    exit 2
    ;;
esac
