#!/usr/bin/env bash
# One measured run for #3384, not for main: the command tests of this branch on
# Windows, with the `hd` that a scheduled run built.
#
# Usage: windows-timing.sh rounds | tries
# `rounds` runs each mended file 30 times, in six parts, beside busy loops.
# `tries` runs the files whose skips went, three times, and then each file
# that skips Windows with no skip, to see which reasons hold.
set -uo pipefail
tests=crates/hd_command/tests/command/tests
logs=$PWD/target/timing-logs
mkdir -p "$logs"

# Runs each of the files after NAME and COPIES so many times in one program.
# The report shows only when a test fails, so one fails on purpose.
part() {
  local name=$1 copies=$2 chosen="" file copy
  shift 2
  for file in "$@"; do
    for copy in $(seq "$copies"); do
      cp "$tests/$file.hd" "$tests/copy${copy}_$file.hd"
      chosen="$chosen copy${copy}_$file"
    done
  done
  printf 'it("shows the report"):\n    panic("on purpose")\n' > "$tests/shows_report.hd"
  echo "::group::$name"
  HD_COMMAND_TESTS="$chosen shows_report" timeout "${LIMIT:-1200}" \
    bash scripts/ci-tests.sh '^crates/hd_command/all$' the_tests_of_the_command_pass \
    > "$logs/$name.log" 2>&1
  echo "$name ended with $? after $SECONDS s"
  echo "::endgroup::"
  grep -aE '^PANIC|^test result|^ +panic: ' "$logs/$name.log" | cut -c1-400
  rm -f "$tests"/copy*_*.hd "$tests/shows_report.hd"
}

case $1 in
  rounds)
    for _ in 1 2 3 4; do (while :; do :; done) & done
    for k in 1 2 3 4 5 6; do
      LIMIT=700 part "rounds-$k" 5 sockets native_engine node_host_exit durable_runs c_providers
    done
    kill $(jobs -p)
    ;;
  tries)
    part back 3 durable_runs durable_faults c_providers node_host_exit native_profile lsp engine_parity
    sed -i 's/^        skip("on Windows: $why")$/        _ := why/' crates/hd_command/tests/command/src/lib.hd
    grep -q '_ := why' crates/hd_command/tests/command/src/lib.hd || echo "::error::the skip stays"
    part unskipped 1 check_cmd fmt_links files work_report test_cmd test_runner sockets children \
      commands http_server metrics_fixtures engine_parity fifo durable_runs shared_cache lints
    part unskipped-deps 1 deps host_packages
    ;;
esac
exit 0
