#!/usr/bin/env bash
# Collect only the thirteen conformance summaries of one commit. This step
# alone gets actions:read credentials. Never execute or interpolate log text.
# main runs no job that was green for the same tree on lane/batch
# (scripts/ci-todo.sh), so each summary is read from the newest run that has it.
# cost: one listing of runs, one of jobs for each, and thirteen logs.
set -euo pipefail
sha=$(git rev-parse HEAD)
api="repos/$GITHUB_REPOSITORY/actions"
runs=$(gh api "$api/workflows/test.yml/runs?head_sha=$sha&event=push&per_page=20" |
  jq -r --arg sha "$sha" '.workflow_runs[] | select(.head_sha == $sha and .event == "push") | .id')
[ -n "$runs" ]
run=$(head -n 1 <<<"$runs")
jobs=$(for id in $runs; do gh api "$api/runs/$id/jobs?filter=latest&per_page=100"; done |
  jq -cse --arg sha "$sha" '[.[].jobs[] | select(.head_sha == $sha and .status == "completed")
    | select(.conclusion == "success" or .conclusion == "failure")
    | select(.name == "Rust tests (host)" or (.name | startswith("Driver conformance (")))
    | {name,id,conclusion}]
    | reduce .[] as $job ({}; if has($job.name) then . else .[$job.name] = $job end) | [.[]]')
# The CLI cases run on an hd with the engine `native`, which excludes the
# fixtures that require a build without it. Count registered fixtures only.
excluded=$(jq 'select(.without_native == true) | input_filename | split("/")[-2]' \
  spec/conformance/cli/*/native-release.json | jq -s 'INDEX(.[]; .)')
cli=$(awk -F '\t' 'NR>1 {print $1}' spec/conformance/cli-cases.tsv |
  jq -Rn --argjson excluded "$excluded" \
    '[inputs | select($excluded[.] == null)] | length')
# One anchored summary per job. Ignore unrelated output, including nested
# test names. The importer checks mode, shard identity and manifest counts.
for id in $(jq -r '.[].id' <<<"$jobs"); do
  gh api --allow-escape-sequences "$api/jobs/$id/logs" |
    jq -Rnc --argjson id "$id" --argjson jobs "$jobs" '
      ($jobs[] | select(.id == $id)) as $job |
      [inputs | select(contains(" conformance on ")) | capture("^[^ ]+ (?<label>(?:CLI|driver) conformance on [^:]+): pass (?<passed>[0-9]+), known (?<known>[0-9]+), fail (?<failed>[0-9]+), unsupported (?<other>[0-9]+), total (?<total>[0-9]+)\\r?$")
        | . + ($job | {name,conclusion}) | (.passed,.known,.failed,.other,.total) |= tonumber]
      | if length == 1 then .[] else empty end'
done | jq -sc --argjson cli "$cli" --arg commit "$sha" --arg url "$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$run" \
  '{cli: $cli, commit: $commit, url: $url, rows: .}'
