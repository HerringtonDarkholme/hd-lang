# Specialize derived record walks for JSON

Status — proposal, 2026-12-17 · compiler and standard library · not accepted

For compact JSON in memory, generate a direct walk when every reachable
codec is a known derive or a standard scalar or list implementation.
The format still owns token parsing, quoting and errors. Keep the public
`Serializer` and `Deserializer` protocols unchanged. A hand-written walk
on the JSON benchmark reached **1.07× Rust** against 1.82× today.

```hd
use std.encoding.{Deserialize, Serialize}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize)
struct Contact:
    name: string
    age: u8
    phones: List[string]

# Same calls. Read keys in wire order and write in declaration order.
fn compact(text: string) -> string:
    contacts := decode::[List[Contact]](text).expect("contacts")
    encode(contacts).expect("compact JSON")
```

## Open questions

1. Approve an internal specialization at the JSON boundary? Recommend yes, subject to the size gate below.
2. Add format-specific methods to public traits? Recommend no. Other formats keep their existing walks.

## Problems

| Program | Today | With the proposed walk |
| --- | --- | --- |
| [json](../../bench/programs/json/main.hd), 170,000 records | Each field enters the reader or writer frame machinery | A key selects a typed slot. Known output keys are quoted once at build time |
| `compact` above, keys reordered or escaped | The keyed reader tracks the active record and its members | Decode the key before dispatch and keep a local seen set |
| A 50-field numeric record | Repeated format calls can dominate the linked code | Share scalar readers and writers across all fields and retain one ordinary decoder for errors |

## How it works

At monomorphization, inspect the resolved implementations at the root
`encode` or `decode` call. A concrete format alone is insufficient.
Require an acyclic graph of plain named records, lists, strings, booleans
and integers. Every field must be required and have its default wire name.
Exclude custom implementations, user drops, opaque facts, fallible hooks,
defaults, renames, skips, inline fields, variants and special byte encodings.
Reject the **whole plan** before reading input if any child fails the proof.
The original call remains valid for every type.

- **Write.** Borrow the original value. Append punctuation and escaped
  field names to the existing compact sink. Use JSON's own number and
  string routines. Preserve order, escaping, depth limits and cleanup.
  Require a proven infallible write. A user claim of `regular()` alone
  does not prove this.
- **Read.** Start a private cursor at the root. Parse keys in any order,
  walk a trie of decoded key bytes to an exact match, check duplicate bits
  before filling slots and use checked numeric conversions. Publish only
  after all required fields, closing tokens and trailing space match.
- **Miss.** Drop initialized slots and the partial result, then run the
  original decoder once from byte zero with specialization disabled.
  This preserves unknown-field policy, paths, offsets and syntax-error
  precedence. A late miss can cost an extra pass. No user code can run
  twice. The encoder needs no retry.
- **Checkpoints.** Never enter through a live reader, a stream or an
  untagged variant attempt. Their existing mark, reset and release sequence
  runs intact, even if a nested record would qualify in isolation.

## Cost

[Scratch method](https://github.com/HerringtonDarkholme/hd-lang/issues/3183#issuecomment-7794808350),
repeated at `c92ae4ff97`. Both arms place the same model beside the private
JSON helpers. The direct reader retains generic fallback. The writer emits
compact text directly. This is a ceiling for that shape, not a compiler
implementation. Each comparison used 31 alternating pairs on Apple Silicon,
release Wasmtime `.cwasm` and optimized native Rust, with hardware counters
under load. Output was `13302414 85311667`.

| Component | Cost or measurement |
| --- | --- |
| Five-field round trip | 439 → 258 million cycles, 2,698 → 1,608 million instructions. Paired median cycles relative to Rust 1.824 → 1.069 |
| Five-field Wasm | 155,438 → 156,875 bytes. gzip 54,785 → 54,771 bytes |
| Separate 50-integer-field round trip | 383,533 → 222,270 Wasm bytes. gzip 110,133 → 67,783. Both printed `441 1225` |
| Source | 126 scratch lines beyond the model, 25 for output and 101 for input including spacing. No existing path removed |
| Production estimate | 100–150 lines for eligibility and caching, 150–250 for lowering, 100–150 for private helpers and 150–250 for tests. Zero public declarations |
| Compile time | One worklist visit per reachable type, field and key byte plus emitted operations. No scan of past builds. No compile-time measurement yet |
| Runtime | Linear in bytes and visited fields at bounded depth with a generated key trie, plus at most one ordinary decode on a miss. One bit per field plus initialized slots per active record |
| Web compiler | Nearby #3194 web build measured 2,934,677 gzip bytes, already above the 2 MB goal. Compiler delta unknown. Measure separately from program Wasm before landing |

## A. Stress test

`Contact` adapts the [serde_json typed example](https://github.com/serde-rs/json#operating-on-typed-data).
Today `[{"phones":[],"age":256,"name":"N"}]` gives
`expected u8 at $[0].age`. Appending `x` gives
`unexpected character at position 36`. Both were checked with Wasmtime.
Narrowing before validation would silently report age zero. Defer a failed
conversion to the ordinary decoder so a malformed suffix still wins.

The scratch record passed 25 comparisons of re-encoded results or rendered
errors, including escaped keys, reversed fields, duplicates, missing fields,
integer overflow, broken surrogates and deep unknown values. Rejecting an
unrecognized key immediately would lose the format’s unknown-field policy.
The scratch reader defers those cases to the ordinary decoder. The specialized u8 path and checkpoint exclusions still need production tests.

## B. Prior art

```rust
#[derive(serde::Deserialize, serde::Serialize)]
struct Contact {
    name: String,
    age: u8,
    phones: Vec<String>,
}
fn read(input: &str) -> serde_json::Result<Vec<Contact>> {
    serde_json::from_str(input)
}
```

[serde_derive](https://github.com/serde-rs/serde/blob/master/serde_derive/src/de/struct_.rs)
generates a visitor with a slot per field.
[serde_json](https://github.com/serde-rs/json/blob/master/src/de.rs)
supplies map access. Take that division of work. hd additionally defers
failures to its ordinary decoder to preserve whole-text error precedence.

## C. Alternatives

- More inlining in ordinary hd costs least. [#3193](https://github.com/HerringtonDarkholme/hd-lang/issues/3193)
  cut Wasm by 30% but saved about 1.4% of cycles. Frame work survives.
- Public visitor methods could let every format opt in. That needs an owner
  decision on API and checkpoint semantics before implementation.
- A new intrinsic or syntax would expose a compiler dependency for a single
  format. Neither is proposed. If private helper selection needs a new
  compiler-known name or language item, return for approval first.

## D. Today in hd

[Structure derives](../../lib/std/encoding/serde.hd) already specialize
over a reader or writer type. [JSON](../../lib/std/encoding/json.hd)
still traverses frames. The contracts are [parse-error precedence](../../spec/std/json.md#r-std-json.decode.parse-error.v2),
[keyed reads](../../spec/std/serde.md#r-std-serde.read.keyed) and
[untagged attempts](../../spec/std/serde.md#r-std-serde.enum-tagging.untagged-order).
A generic `T < Deserialize` alone gives no proof of a derived implementation.
This is an optimization gap. No source diagnostic changes.

## E. Implementation and rollback

Each step is a separately testable, roughly one-hour investigation after approval.

1. Trace resolved derives before lowering. Prove private helper selection
   without path strings. Test shadowed names, custom implementations and cycles.
2. Intern plans by concrete type, direction, format and policy in the
   current compilation. Use an explicit worklist, shared child bodies and
   declaration order. Test a diamond graph and count visits.
3. Generate compact output. Compare exact bytes, quoting and drops. Keep
   ordinary lowering if estimated emitted size exceeds the inliner budget.
4. Generate the reader and one cold fallback. Test every key order, more
   than 64 fields, late failures, duplicate paths and checkpoint call logs.
5. Compare all 103 programs and both record widths. Require ≤1.5× Rust,
   no measured regression and a reviewed web size delta. Disable the
   selection step to roll back. Retain ordinary implementations throughout.
