# Constant names in derived code

Proposal, 2026-12-23. Compiler internals. Revised after review on [#3374](https://github.com/HerringtonDarkholme/hd-lang/issues/3374).

Compile a pure name lookup on a known member directory the way hd
compiles a hand-written string match. Carry a constant name through
the same handle that already carries facts. A user template can write
the following expression without importing a format.

```hd
members.find(fn(m): m.name == key)
```

For two fields at declared positions zero and one, the decision is equivalent to

```hd
match key:
    "id" => members.at(0)
    "name" => members.at(1)
    _ => .None
```

## Decision

Infer the decision from ordinary code. Keep the existing public API.
Use two general optimizations so handwritten code benefits too.

## Three callers

- Debug writes the same field label on every visit. Pass the address and
  length of the literal already in static data to its builder.
- A user template searches a directory by source name. Replace the
  ordered search with literal dispatch and return the original key.
- A JSON decoder tries a predicted field, scans, then builds an index
  after repeated misses on wide types. Keep the successful prediction.
  Use literal dispatch on a validated plain key after a miss. Keep the
  escaped-key decoder and its error locations.

## How it works

1. Track immutable text as bytes in the origin proof for a factory, keyed
   by the effective directory and slot. Intern each payload once. When
   materializing a caller constant, translate its index into the caller's
   string pool. Include the bytes in the dependency fingerprint.
2. After inlining exposes the directory, evaluate only total, pure
   projections of immutable slots. The existing fact proof supplies
   literal payloads. Preserve a factory call until the existing effect
   analysis proves it removable. An unknown name keeps the original
   lookup for the whole directory.
3. Let [#3378](https://github.com/HerringtonDarkholme/hd-lang/issues/3378)
   unroll a proven short loop, preserving early exits. Independently,
   combine consecutive equality tests on the same value against integer,
   tag or string constants. Stop at intervening effects or a shared entry.
   Keep the first arm for each value and the original default edge.
   String arms reuse the literal decision tree. Preserve the original
   directory slot on each edge since declared positions may have holes.
4. Express the plain-key path as equality on a borrowed, validated range.
   Check the range before loading any word. An escaped or malformed key
   keeps the parser's slow path. Never speculate across a fallible call,
   an observable callback or a mutable borrow.
5. For a lookup with a lazily populated index, require distinct names,
   identical hit and miss values, and private cache state. Replace both
   the scan and index lookup together. If a counter feeds another lookup,
   retain its updates. Remove table construction only when no reachable
   user of the table remains. Start with the pure scan in isolation.

## Cost

Let N count included slots, B count label bytes and R count rows of
the changed caller. Process each changed directory once per projection.

| Component | Budget |
| --- | --- |
| Removed work | Name clones on a proven lookup, then per-type index construction in each decode |
| Added work | One origin per known label and a decision per distinct directory |
| Compile time | Expected O(R + N + B) using interned labels and an iterative worklist |
| Runtime | No allocation for dispatch. Count key bytes read and calls per hit and miss |
| Program Wasm | Compare code and data separately against the literal match and the loop |
| Web compiler | Report gzip delta separately. The #3337 stack already measures 3.15 MB against a 2 MB target |

Limit emitted rows and bytes across specializations. Keep the loop on
budget exhaustion. A warm edit should invalidate only dependent callers.

## A. Stress tests

I changed the [optional-key fixture](../../spec/conformance/lang/annotations/typed-derivation/walk-describe-and-build/structure-optional-keys.hd)
to use the following lookup. All three tests passed with `hd test`,
including the missing key and the gap in declared positions. This checks
the proposed source form. The generated decision remains to be measured.

```hd
key := "right"
found := members.find(fn(m): m.name == key)
```

Use the prediction and miss sequence in std.encoding.json.match_key.
Reverse enough records wider than eight fields to cross the miss threshold.
The reader then builds a table once per type per decode. A static directory can use the same decision on every
miss. A computed rename forces fallback, even when all earlier labels
are constant. Compare escaped and literal spellings of the same key.

A decoder that returns the first equal field cannot use the last index
stored by a map. Preserve the original lookup's tie rule or decline the
rewrite. Omit the first field in a second view of the same declaration
and check the remaining keys by position. Test empty strings, NUL,
non-ASCII names and keys sharing the first eight bytes.

## B. Prior art

[LLVM SimplifyCFG](https://github.com/llvm/llvm-project/blob/main/llvm/lib/Transforms/Utils/SimplifyCFG.cpp#L1200-L1290)
merges comparisons of one value. This simplified example shows the
result after a counted loop has already become a chain.

```text
if tag == 1 then left else test2
test2: if tag == 2 then right else miss
  =>
switch tag
  1 -> left
  2 -> right
  default -> miss
```

hd can apply the same rule to byte strings through its existing match
lowering. Charge each test to one maximal chain and each emitted arm
to the caller's growth budget.

[serde_derive identifier visitor](https://github.com/serde-rs/serde/blob/master/serde_derive/src/de/identifier.rs)
generates a string match. In simplified Rust the selection looks like

```rust
match input {
    "id" => Ok(Field::Id),
    "name" => Ok(Field::Name),
    _ => Ok(Field::Ignore),
}
```

Preserve the caller's unknown-key behavior. hd can infer this decision
from a pure template without generating another visitor interface.

[Blood json_match_lit](https://github.com/anomalyco/blood/blob/68d963823da4b480ad779a595f2712710f83326c/std/meta/json.blood#L239-L275)
uses overlapping head and tail loads. For a 12-byte label the generated
decision is equivalent to this pseudocode.

```text
if remaining < 12:
    return false
head = load64(input, 0) xor literal_head
tail = load64(input, 4) xor literal_tail
return (head or tail) == 0
```

Use this only with a proven range. An eight-byte load past a short
input can trap even if the result would be masked.

## C. Alternatives

A handwritten table for each format duplicates the compiler's existing
literal match logic. A public template intrinsic would require a language
decision. Retain ordinary iteration for dynamic directories.

## D. Today in hd

[MembersRecord.find](../../lib/std/meta.hd) clones each visited member
for its callback. [The JSON reader](../../lib/std/encoding/json.hd)
uses a separate scan and table. [Fact origins](../../crates/hd_mono/src/facts.rs)
track identity independently from payload constants. The current gap
is missed optimization and produces no diagnostic.

## E. Implementation checks

- Carry immutable text, test cross-body pool collisions and edits.
- Fold label projections in Debug and a user template. Count copies and
  prove the same labels reach the output.
- Fold chains in handwritten and unrolled code. Compare generated arms with a hand-written
  match for sparse and repeated names. Verify ownership after rewriting.
- Adapt the reader in a separate final change. Count linked map calls and runtime allocations for
  Deserialize and a user template. Compare ordinary and escaped keys.
- Measure the full workload set and the serde-throughput encode target
  of 0.50 times Node. Disable the rewrite independently if it regresses.
