# Specialize derived walks against their concrete visitor

Status — proposal, 2026-12-17 · compiler and standard library · not accepted

[#3196](https://github.com/HerringtonDarkholme/hd-lang/issues/3196)
specializes small concrete hooks with today's public traits. JSON takes
**1.78× Rust's cycles**, down 4.2% with full format policy. A simplified
two-format model reached **1.14×** on JSON. The hand-written [1.07× ceiling](https://github.com/HerringtonDarkholme/hd-lang/issues/3183#issuecomment-7794808350)
remains a target.

```text
One derived walk over Contact { name, age, phones }
  keyed reader        read key → resolve slot → read value into slot
  positional reader   take next slot → read value into slot
  both                finish missing fields → construct Contact once
```

## Owner decision

Should container starts return a format-defined frame that the walk
passes to item, field and key hooks? I recommend testing the design in
a private prototype first. Require full diagnostics, checkpoint behavior
and a migration plan for custom formats before changing any public trait.

## Problems

| Program | Today | Proposed |
| --- | --- | --- |
| [json](../../bench/programs/json/main.hd), 170,000 records | A known record still reaches the reader's dynamic top-frame dispatch | Resolve the concrete hook and propagate known frame kind wherever its state is visible |
| Positional table reader | The template can still carry keyed dispatch until the reader choice folds | Fold the positional choice before copying the key loop |
| A derived diagnostic printer | A field handle can outlive the visitor call that reads its name | Propagate the same constant metadata through the printer's hook and drop unread handles |

## What stops specialization

[Structure specialization](../../crates/hd_opt/src/structure_specialize.rs)
already substitutes concrete types, reselects implementations and copies
bounded walker methods. [Fact folding](../../crates/hd_opt/src/fact_specialize.rs)
can expose constant field metadata. A statically dispatched call can still
read dynamic state.

- [TextWriter and StreamReader](../../lib/std/encoding/json.hd) address
  parallel lists by depth. A nested call can change the top slot.
  Knowing the callee leaves the kind, comma flag, key and path in memory.
- A live mark makes old frame values observable. `reset` restores changed
  slots from the trail. Without a live mark the undo entries are unnecessary,
  but a branch on the runtime mark count can survive specialization.
- Ordinary [derived calls](../../lib/std/encoding/serde.hd) are generic.
  `inline_output` deliberately hands out a `dyn Serializer` for flattened
  fields. Resolve it only when its receiver is proven. It does not explain
  the cost of a plain record.

## One general transformation

After substituting a generated walk, build or description, reselect the
next hook with the concrete receiver and field type. Copy small known
bodies once, then fold facts, propagate constants, remove dead branches
and discard unread handles. Keep shared bodies for larger hooks. An
opaque call stays at its original point. No compiler table names formats,
field types or annotations.

Keep renames, skips, defaults, rest handling and variant selection in the
template. Fold only proven facts. Preserve evaluation order, error paths,
drops and every user callback. At each untagged attempt retain the original
mark, reset on failure and release on success. Keep the format's existing
syntax validation on error. No additional read, retry or speculative call.

**Public protocol boundary.** Inlining and promoting proven nonescaping
state require no public change. They cannot move arbitrary format-owned
state across opaque calls. Today `begin_list` returns no handle and
`next_item` receives only the reader. A compiler cannot infer which hidden
writes the next call, a path query or a reset will observe.

If this boundary dominates, the owner decision is whether container starts
should return a format-defined state value. The walk would own that value,
pass it by mutable reference to item, field and key hooks and consume it
at close. Lists, maps, records and variants need the same rule. A reader
must snapshot any live state affected by a mark, restore it on reset and
discard the snapshot on release. Path and cursor remain format-owned.
Changing these signatures breaks custom formats unless adapters preserve
the old calls. This note requests no API change. The model below estimates
the opportunity and cannot establish that a protocol change is necessary.

## What #3196 measured

Comparing `41560adfc7` with `962a928eb6`, 41 alternating release Wasmtime pairs under load 8.8–9.5
gave 443 → 426 million cycles (−4.17% paired) and −1.28% instructions.
A separate pairing against native Rust gave 426 vs 239 million cycles,
**1.777×** (95% paired bootstrap interval 1.768–1.786). To reach 1.5×
requires saving another 67 million cycles. Wasm grew 155,446 → 156,078
bytes. The other 102 programs were byte-identical.

The first revision priced each distinct hook once. On a 50-field JSON
round trip, three writer walks each copied the same method 50 times.
Cold build time rose to 2.672 s and Wasm to 423,194 bytes. Revision
`b6f686cdc9` prepares each hook once and charges every copy against
the same limit. If a repeated hook exhausts the budget, that selection
leaves the calls shared. Across nine fresh builds after warmup, current
main (`c94e5fbb39`) took 2.511 s vs 2.468 s, with 383,136 vs 382,808
bytes. The 103 cold builds totaled 68.45 vs 68.54 s. The JSON benchmark
was byte-identical to the first revision. A repeat under load 16–17
gave −4.11% cycles and −1.28% instructions.

The new selection removed the separate writer record-open hook
(`TextWriter.begin_data`). In the linked Wasm, `List.deserialize` still
calls `begin_list`, `next_item` and the element reader. The 764-line
`next_item` WAT body still dispatches on a depth-indexed kind. Between
items, an arbitrary element reader receives the same mutable reader. It
can open child containers, query paths or reset a mark. The caller owns
no private flag that can survive that call independently. Inlining the
field hook by itself cannot prove the top frame unchanged.

| Scratch change on the earlier build that also copied loops, 31 pairs | Paired cycles |
| --- | ---: |
| Suppress frame-limit tests on this input with no live marks | −0.74% |
| Hold writer kind and count directly on the writer, spill only parents | −0.23% (interval includes zero) |
| Pack the writer's parallel lists into one frame list | +1.62% |
| Also keep the whole active frame directly on the writer | +6.79% |

These controls did not ship. The reader already logs no undo entry without
a live checkpoint. Removing its guards unconditionally would break marked
reads. Caching state on the shared writer still exposes it to every callback.
The scoped model below moves it across that boundary. Its isolated 4–6%
saving does **not** explain the entire gap. Measure a full-fidelity scoped
prototype before committing to migration.

## Cost and evidence

At `c92ae4ff97`, a scratch generic walk was instantiated with two wire
types and two ways to store separator state. One uses a stack of flags,
the other a local flag per open scope. The same code reads JSON keys in
wire order or takes slots in declaration order for a positional text
format such as `({7;"N";true;3;("x")})`. Both reuse string and number
routines. No failed read is retried.

31 alternating pairs per comparison on Apple Silicon, release Wasmtime
`.cwasm`, hardware counters under load. Columns show stacked → local
medians. Percentages are medians of paired changes.

| Format | Million cycles | Million instructions | Wasm bytes |
| --- | --- | --- | --- |
| JSON | 284.6 → 273.2 (−4.2%) | 1,815 → 1,717 | 38,763 → 37,605 |
| Positional | 213.0 → 201.2 (−5.9%) | 1,322 → 1,223 | 37,474 → 36,344 |

The local JSON model took 1.136× optimized Rust cycles (paired 95%
bootstrap interval 1.127–1.147). The baseline full JSON round trip took
437 million cycles against 272 for the model in a separate pairing.
**Only the matched rows isolate frame storage.** The model hand-expands
one schema and omits full diagnostics, annotation machinery and undo
logging. Its size and 38% gain over std cannot be attributed to inlining.
Only the production measurements above include all policies.

| Component | Cost |
| --- | --- |
| Scratch | 317 hd lines including two formats, both state implementations and harness entry points |
| Compiler | 96 lines added and 43 removed. Reuse fact propagation and cleanup |
| Compile time | One additional bounded inspection per exposed hook. Prepare distinct bodies once and charge each copy. No historical build scan |
| Runtime | Same calls and input traversal except eliminated pure work. One local per promoted flag per live scope. Outstanding checkpoints retain required undo state |
| Size | Measure linked code on five and fifty fields and each additional visitor. The web smoke build grew from 2,934,677 gzip bytes (#3194) to 2,934,895, above the 2 MB goal |

## A. Stress test

```hd
@derive(Serialize, Deserialize)
struct Contact:
    name: string
    age: u8
    phones: List[string]
```

Adapted from [serde_json's typed example](https://github.com/serde-rs/json#operating-on-typed-data).
On today's Wasmtime build, decoding `[{"phones":[],"age":256,"name":"N"}]`
as `List[Contact]` gave `expected u8 at $[0].age`. Appending `x` gave
`unexpected character at position 36`. Preserve the position and syntax
precedence. A lost path or unchecked narrowing changes the result.

Both JSON writers matched std byte for byte. Re-encoding both positional
reads as JSON recovered all 13,302,414 bytes from 7,182,414 positional
bytes. All four sums were 85,311,667. Still to test on production code
are renamed duplicates, a skipped default with a side effect and an
untagged first alternative that consumes a sibling before failing.

## B. Prior art

```rust
#[derive(serde::Deserialize, serde::Serialize)]
struct Contact {
    name: String,
    age: u8,
    phones: Vec<String>,
}
fn read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Contact, D::Error> {
    serde::Deserialize::deserialize(d)
}
```

[serde_derive](https://github.com/serde-rs/serde/blob/master/serde_derive/src/de/struct_.rs)
generates map and sequence visitors. [serde_json](https://github.com/serde-rs/json/blob/master/src/de.rs)
provides the concrete access object. Take the specialization boundary.
hd must additionally preserve its checkpoint and syntax-error contracts.

## C. Alternatives

Ordinary std inlining in [#3193](https://github.com/HerringtonDarkholme/hd-lang/issues/3193)
saved 1.4% of cycles and 30% of Wasm. A JSON-only replacement misses other
templates and risks repeating effects. A public scoped protocol costs every
format a migration. The compiler change alone leaves JSON above the 1.5× target.

## D. Today in hd

[Keyed reads](../../spec/std/serde.md#r-std-serde.read.keyed),
[untagged attempts](../../spec/std/serde.md#r-std-serde.enum-tagging.untagged-order)
and [parse-error precedence](../../spec/std/json.md#r-std-json.decode.parse-error.v2)
remain binding. This is a missed optimization with no new diagnostic.

## E. Implementation and rollback

The compiler change adds one bounded selection after #3185. It includes
copied bodies in the cache key and leaves nested derives and fact readers
to their existing specialization. Copying loops also prevented field lookup
folding in the #3103 record clones, so they stay calls. Disabling this selection restores the
prior pipeline. All 27 template probes agreed on output across nine
templates and three shapes. One enum reader ran 0.53% slower with flat
instruction counts. Adding one uncalled function reduced the difference
to 0.09% (interval −0.10 to +0.36%). See the
[placement control](https://github.com/HerringtonDarkholme/hd-lang/issues/3196#issuecomment-7805322991).

If approved, prototype the frame on both formats without changing std.
Compare stacked and scoped frames with identical policy code. Exercise
nested resets, path queries, custom hooks and effectful defaults. Check
callback order, errors and drops in four modes. Price adapters against
migrating every format. If the gain disappears with full policy or the
prototype changes behavior, keep the existing traits.
