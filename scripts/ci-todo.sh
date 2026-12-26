#!/usr/bin/env bash
# The job families that one run of the Test workflow has to run
# (.github/workflows/test.yml, the Already tested job).
#
#   scripts/ci-todo.sh EVENT REF SCOPE [JOBS]
#
# SCOPE holds the `key=value` lines of scripts/ci-scope.sh. JOBS holds the
# jobs that ran for the same tree before, one `{name, conclusion}` a line.
# Prints `todo=` and a JSON list of the families, whose jobs ask for their
# own name with `contains(fromJSON(needs.dedupe.outputs.todo), NAME)`.
#
# A family is left out when every job of it that ran for this tree
# succeeded once, as Bazel skips a test whose inputs passed before. Most
# commits land on lane/batch and then on main: on 2026-12-26 main tested 8
# of 10 trees again in full, 170 runner minutes each, 7 of them only because
# no macOS machine had come for the first run.
#
# main always runs Build: a branch reads only its own caches and main's, so
# what Build saves on main is what every agent branch starts from. The host
# jobs save theirs in the scheduled runs, twice a day.
#
# cost: one jq pass over the jobs, about 25 for each earlier run.
set -euo pipefail
event=${1:?usage: scripts/ci-todo.sh EVENT REF SCOPE [JOBS]}
ref=${2:?no ref}
scope=${3:?no scope file}
jobs=${4:-/dev/null}

jq -rn --arg event "$event" --arg ref "$ref" --rawfile scope "$scope" --slurpfile jobs "$jobs" '
  ($scope | split("\n") | map(select(contains("=")) | split("=") | {(.[0]): .[1]}) | add // {}) as $in
  | ($jobs | group_by(.name) | map({name: .[0].name, green: any(.conclusion == "success")})) as $ran
  # A family that never ran has no job here, so it is not green. A job that
  # was skipped before its matrix was known has a name with "${{" in it.
  | def green($pattern): $ran | map(select(.name | test($pattern))) | length > 0 and all(.green);
  def wanted($family; $in_scope; $green): if $in_scope and ($green | not) then [$family] else [] end;
  ($event == "schedule") as $scheduled
  | ( wanted("checks"; $scheduled | not; green("^Checks"))
    + wanted("website"; $scheduled | not; green("^Website"))
    + wanted("tests"; $scheduled | not;
        green("^Rust tests \\((?!driver |\\$)") and ($in["driver-tests"] == "false" or green("^Rust tests \\(driver ")))
    + wanted("conformance"; ($scheduled | not) and $in.conformance != "false"; green("^Driver conformance \\((?!\\$)"))
    + wanted("package"; $in.packages == "true"; green("^Crate packages"))
    ) as $built
  | ( wanted("windows"; $in.run == "true"; green("^Host tests on windows"))
    + wanted("macos"; $in.run == "true"; green("^Host tests on macos"))
    ) as $hosts
  # Every family but the host ones runs what Build made.
  | (if ($scheduled | not) and (($built | length) > 0 or $ref == "refs/heads/main" or (green("^Build$") | not))
     then ["build"] else [] end) as $build
  | "todo=\($build + $built + $hosts | tojson)"
'
