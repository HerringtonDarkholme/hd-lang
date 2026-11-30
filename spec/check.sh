#!/bin/sh

set -eu

spec_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo_dir=$(CDPATH= cd -- "$spec_dir/.." && pwd)
manifest="$spec_dir/conformance/cases.tsv"
examples="$spec_dir/conformance/examples.tsv"

fail() {
    printf '%s\n' "spec check failed: $*" >&2
    exit 1
}

for file in "$spec_dir"/*.md "$spec_dir"/lang/*.md "$spec_dir"/std/*.md "$spec_dir"/cli/*.md \
    "$spec_dir"/conformance/*.md; do
    fences=$(awk '/^```/{ count += 1 } END { print count + 0 }' "$file")
    [ $((fences % 2)) -eq 0 ] || fail "unbalanced code fence in $file"
done

# cases.tsv and examples.tsv against the fixtures and the specification, in
# one process (a per-row shell loop took most of this script's time).
node --experimental-strip-types "$spec_dir/check-fixture-index.ts" "$spec_dir"
node --experimental-strip-types "$spec_dir/tools/generate-pointer-loan-matrix.ts" --check
# Every eligible fixture is formatted (conformance/README.md "Formatting
# Fixtures"): one formatter pass over the suite, no file written.
cargo run -q -p hd_fmt --example conformance -- "$spec_dir/conformance" >/dev/null ||
    fail "conformance fixtures need formatting: cargo run -p hd_fmt --example conformance -- --write"

tab=$(printf '\t')

if grep -R -n -E '^# expect-(error|warning|panic):' "$spec_dir/conformance" --include='*.hd'; then
    fail "legacy file-level fixture expectations found"
fi

if grep -R -n -E '^# [a-z][a-z-]*:' "$spec_dir/conformance" --include='*.hd' |
    grep -v -E ':# (test|expect|fixture-runtime-profile|fixture-runtime-scenario|fixture-runtime-pending-function|fixture-package-role|fixture-test-layout|fixture-package-tree|fixture-target|expect-stdout|expect-empty-stdout): ' |
    grep -v -E ':# expect-stdout:$'; then
    fail "fixture uses a header directive not defined in conformance/README.md"
fi

# Package sources (packages/ and trees/ under the lang and std tiers) are
# inputs of the package-role and package-tree environments, not cases: no
# index row and no directives. The conformance harness checks that they parse
# (crates/hd_driver/tests/conformance/examples.rs).
for packages_dir in "$spec_dir/conformance/lang/packages" "$spec_dir/conformance/lang/trees" \
    "$spec_dir/conformance/std/packages" "$spec_dir/conformance/std/trees"; do
    if [ -d "$packages_dir" ] &&
        grep -R -n -E '^# [a-z][a-z-]*:|# (diagnostic|warning|panic): ' "$packages_dir" --include='*.hd'; then
        fail "package sources under ${packages_dir#"$spec_dir/"} must not carry fixture directives"
    fi
done

# A package tree header names an existing tree of the fixture's tier and a
# path the tree leaves free.
grep -R -l -E '^# fixture-package-tree: ' "$spec_dir/conformance" --include='*.hd' | sort | while IFS= read -r file; do
    value=$(sed -n 's/^# fixture-package-tree: //p' "$file")
    tree=${value%%/*}
    case_path=${file#"$spec_dir/conformance/"}
    trees="$spec_dir/conformance/${case_path%%/*}/trees"
    [ -d "$trees/$tree" ] ||
        fail "fixture ${file#"$spec_dir/conformance/"} names a missing package tree $tree"
    [ ! -e "$trees/$value" ] ||
        fail "fixture ${file#"$spec_dir/conformance/"} takes $value, which the tree already holds"
done

# Fixture Targets (conformance/README.md): wasm32 is the only target.
if grep -R -n -E '^# fixture-target: ' "$spec_dir/conformance" --include='*.hd' |
    grep -v -E ':# fixture-target: wasm32$'; then
    fail "fixture names a target other than wasm32"
fi

if grep -R -n -E '^# expect: ' "$spec_dir/conformance" --include='*.hd' |
    grep -v -E ':# expect: (parse|accept|test)[[:space:]]*$'; then
    fail "fixture uses an undefined # expect: value"
fi


node --experimental-strip-types "$spec_dir/check-spec-anchors.ts" "$spec_dir" "$manifest"
# Dead rule citations (tools/README.md): citing a rule ID the chapters no
# longer define fails in spec/, fixtures, website/guide/, and lib/std, unless the line
# records history; records and src/ comments only warn.
node --experimental-strip-types "$spec_dir/tools/spec.ts" refs --dead --brief ||
    fail "a dead rule citation in spec/, a fixture, website/guide/, or lib/std (pnpm run spec refs --dead)"
# Glossary duplicates (S12): two entries must not name one term.
node --experimental-strip-types "$spec_dir/tools/spec.ts" glossary --check ||
    fail "duplicate glossary terms (pnpm run spec glossary --check)"
# Tiers (conformance/README.md): a language-tier fixture imports no item that
# conformance/stdlib-items.tsv lists, except as conformance/tier-crossings.tsv
# records; each crossing row must still hold.
node --experimental-strip-types "$spec_dir/check-spec-tiers.ts" "$spec_dir" ||
    fail "a language-tier fixture uses a stdlib-tier item, or tier-crossings.tsv is stale"
# Style lint (spec/STYLE.md): long paragraphs and sentences only warn; rule ID
# syntax, placement, prefixes, and uniqueness fail.
node --experimental-strip-types "$spec_dir/check-spec-style.ts" "$spec_dir"

# The compiler's stable diagnostic enum is generated from the normative table.
node --experimental-strip-types "$spec_dir/tools/diagnostic-codes.ts" --check ||
    fail "compiler diagnostic codes are stale"

# A fixture's phase must agree with its diagnostic's ownership, derived
# from the conformance index and the specified boundary failures.
node --experimental-strip-types "$spec_dir/tools/spec.ts" phase-audit ||
    fail "a fixture's phase disagrees with its diagnostic code"

# Fuzzer (spec/tools/fuzz): the import gate. Its smoke run against the
# compiler is `pnpm run fuzz:smoke`.
node --experimental-strip-types "$spec_dir/tools/fuzz/check-imports.ts" ||
    fail "spec/tools/fuzz imports something outside Node built-ins and spec/"

awk -F "$tab" '
    NR == 1 {
        if ($0 != "specification\tblock\tclassification\tfixture") exit 1
        next
    }
    NF != 4 || $1 == "" || $2 !~ /^[1-9][0-9]*$/ || $3 == "" || $4 == "" {
        exit 1
    }
    seen[$1 SUBSEP $2]++ { exit 1 }
' "$examples" || fail "malformed or duplicate conformance/examples.tsv entry"

# Examples (STYLE.md, Examples): that every hd and text fence of a numbered,
# stdlib, or CLI chapter is inventoried, and each complete example checks as
# printed, is the conformance harness's `spec_and_doc_examples_check_as_printed`.

grep -Fq '```ebnf' "$spec_dir/lang/02-grammar.md" ||
    fail "02-grammar.md does not contain consolidated EBNF"

for production in data_decl use_decl requirement_clause context_scope \
    decorated_decl enum_variant generic_parameter; do
    grep -Eq "^${production}[[:space:]]*=" "$spec_dir/lang/02-grammar.md" ||
        fail "02-grammar.md is missing $production"
done

if grep -Eq '^struct_decl[[:space:]]*=' "$spec_dir/lang/02-grammar.md"; then
    fail "02-grammar.md still defines the old struct declaration"
fi

[ ! -d "$spec_dir/provisional" ] ||
    fail "accepted language chapters must not remain under spec/provisional"
[ ! -d "$spec_dir/conformance/provisional" ] ||
    fail "accepted conformance fixtures must not remain provisional"

if grep -R -n -E '(^|[^[:alnum:]_])(v1|MVP|provisional)([^[:alnum:]_]|$)' \
    "$spec_dir" \
    "$repo_dir/website/guide/OVERVIEW.md" \
    "$repo_dir/website/guide/WORKING_WITH_DATA.md" \
    "$repo_dir/website/guide/LEARN_IN_10_MINUTES.md" \
    --include='*.md'; then
    fail "versioned or provisional language labels found"
fi

if grep -n -E '^## (Open|Unresolved)|remain(s)? (open|unresolved)|not yet specified' \
    "$spec_dir"/lang/[0-9][0-9]-*.md "$spec_dir"/std/*.md "$spec_dir"/cli/*.md; then
    fail "specification chapter contains an unresolved design marker"
fi


node --experimental-strip-types "$spec_dir/check-example-overlap.ts" "$spec_dir" "$examples"

git -C "$repo_dir" diff --check
printf '%s\n' "spec check passed"
