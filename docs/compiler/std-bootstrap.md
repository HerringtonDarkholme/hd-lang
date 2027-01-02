# Standard-Library Bootstrap

A run receives std as a source provider of its own (`selfhost/src/unified/library.hd`).
No compiler binary embeds `lib/std`. Native distributions ship the original
plain source tree, documentation and tests beside `hd`, plus a matching
`hd-std.manifest`. `HD_STD` overrides that directory; development builds use
the checkout and generated manifest. `cargo install hd-lang` copies the same
tree and manifest to `$HD_HOME/std/<hash>/` (`~/.hd` by default) at build
time; that `hd` reads it when `HD_STD` is unset and no `lib/std` sits beside it.

The native manifest stores precomputed content hashes and the lexical
facts of each file's skim. Loading reads it without rehashing source files;
hd reads a file's skim when a check first asks for it, and only needed
source text is read, once per file per process. These facts are
not checked interfaces. Std interfaces and checked bodies still use the
ordinary compiler cache.

The last release writes both files from `lib/std`
(`selfhost/src/bin/std_files.hd`, run by `scripts/build-stages.sh`).

Browser builds emit a separate content-addressed source bundle, stripping
comments, tests and native-only sections. The worker fetches that asset
alongside the compiler and initializes its std before compiling.
Both providers add the compiler's virtual `rt/entry/mod.hd` from
`lib/rt_entry.hd`; this compiler-generated glue remains embedded.

## Prelude

`lib/std/prelude.hd` is the prelude as fixed `use` lines;
`lib/std/prelude/testing.hd` adds `it` to test code only.

| Origin | Names every ordinary module sees | Source |
| --- | --- | --- |
| `std.core` | `never`, `bool`, `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, `usize`, `f32`, `f64`, `char`, `string`, `void`, `Any`, `AnyVal`, `AnyRef`, `Option`, `Result`, `panic`, `box` | `selfhost/src/resolve/seed.hd` and `core/mod.hd`; `Option` and `Result` also have methods in `option.hd` and `result.hd` |
| `std.collections` | `List`, `Map` | `collections/` |
| `std.format` | `Display`, `Debug`, `debug`, `dbg` | `format.hd`; `dbg` is `@track_caller` hd over `debug_texts` |
| `std.cmp` | `Eq`, `PartialOrd`, `Ord`, `Ordering` | `cmp.hd`; `Eq` is declared in `core/mod.hd` and re-exported; primitive impls use intrinsic methods |
| `std.hash` | `Hash` | declared in `core/mod.hd`, re-exported by `hash.hd` |
| `std.iter` | `Iterator`, `Iterable`, `DoubleEndedIterator`, `ExactSizeIterator` | `iter.hd` |
| `std.console` | `Console`, `ConsoleError`, `println` | `console.hd`; `println` calls `Console.write_sync` |
| `std.task` | `Suspend` | `selfhost/src/resolve/seed.hd` |
| `std.ops` | `Copy`, `Clone` | `ops.hd` |
| `std.testing` | `it`, test code only | `selfhost/src/resolve/seed.hd` |

Built-in inherent methods use the fixed homes in `selfhost/src/resolve/inherent.hd`.
Numeric primitives use `std.num`, and `char` and `string` use `std.text`.
`List` and `Map` use their collection children; `Option` and `Result` use their own modules, while `bool` stays in `std.core`.

### Compiler-Supplied Names Outside The Prelude

The modules below have seeded items. Each is an
ordinary interface item of its module; a source declaration of the same name
wins.

| Module | Supplied names | Why source alone is not enough |
| --- | --- | --- |
| `std.task` | `all` | `join!` has no writable signature; the emitter lowers it through the `task_all` key |
| `std.ops` | `Fn`, `SuspendFn` | function-type syntax lowers to these constructors; `Tuple` stays in `ops.hd` |
| `std.meta` | `Structure` and its members | derivation templates receive this sealed view from the compiler |
| `std.testing` | `it` | intrinsic body (`test_case`) |
| `std.rt.entry` | `entry_status`, `entry_status_error`, `entry_status_dyn_ref`, `host_provider`, `entry_write` | hd functions in the virtual `rt/entry/mod.hd` (`lib/rt_entry.hd`) report entry and test results over the `entry_write` intrinsic |

| Fixed, non-exporting prelude use | Why the compiler needs it |
| --- | --- |
| `std.convert.From` | postfix `?` converts through it without a user import |
| `std.ops.{Add, Sub, Mul, Div, Rem, Neg, Not, BitAnd, BitOr, BitXor, Shl, Shr, Index, IndexSet, Apply, Update, Range, RangeFrom, RangeTo, RangeFull}` | operators, indexing, callable values and ranges resolve these |
| `std.text`, `std.option`, `std.result`, `std.collections`, `std.num` | inherent methods on built-in types live here |

## Primitive Functions

`selfhost/src/resolve/intrinsics.hd` lists every `@intrinsic("key")` std
may name and the signature shapes the compiler implements for it
(`trait.impl.intrinsic.shape`); lowering reports a declaration of another
key or shape as `invalid-intrinsic`. The emitter writes the code of most
(docs/compiler/back-half.md §12.2); `PRIMITIVES` of `selfhost/src/host_abi/table.hd` names those
that are host primitive imports of module `hd:prim`. A byte, text
or panic primitive that several std modules call is a `pub` function of the
runtime module `std.rt.bytes` (`rt/bytes.hd`), which only std may use
([`module.rt.bytes`](../../spec/lang/10-modules.md#r-module.rt.bytes)); the
others are private to the one module that calls them.

The table covers the scalar, text, collection, task, memory and panic
keys. The `simd_*` keys lower `std.simd`
([lowering catalog](lowering-catalog.md#simdt-n-and-maskt-n)); the atomic
memory, count, crossing and remaining runtime keys are listed only in
`INTRINSICS`.

| Key | Declaration in `lib/std` | Lowering |
| --- | --- | --- |
| `bytes_len`, `bytes_at`, `bytes_slice` | `(text: string) -> usize` in `core/mod.hd`; `(text, index: usize) -> u8` and `(text, start, end: usize) -> string` in `rt/bytes.hd` | compiler |
| `string_from_bytes` | `(bytes: List[u8]) -> string`, in `rt/bytes.hd`; it owns its argument and takes over an unshared buffer | compiler |
| `bytes_index_set` | `(text: string, from: usize, w0: u64, w1: u64, w2: u64, w3: u64) -> usize`, in `rt/bytes.hd`; the body there is the reference, and the linear backend calls `std.rt.scan.bytes_index_set` | compiler |
| `bytes_index` | `(text: string, from: usize, byte: u8) -> usize`, in `rt/bytes.hd`; the body there is the reference, and the linear backend calls `std.rt.scan.bytes_index` | compiler |
| `bytes_mismatch` | `(left: string, right: string) -> usize`, in `core/mod.hd`; the body there is the reference, and the linear backend calls `std.rt.scan.bytes_mismatch` | compiler |
| `bytes_index_pair` | `(text: string, from: usize, first: u8, last: u8, gap: usize) -> usize`, in `rt/bytes.hd`; the body there is the reference, and the linear backend calls `std.rt.scan.bytes_index_pair` | compiler |
| `char_scalar` | `(value: char) -> u32`, in `core/mod.hd` | compiler |
| `char_from_scalar` | `(point: u32) -> char?`, in `rt/bytes.hd` | compiler |
| `f64_to_bits`, `f64_from_bits`, `f32_to_bits`, `f32_from_bits` | `(value: f64) -> u64` and its inverse, the same for `f32` and `u32`, in `num.hd` | compiler |
| `int_min`, `int_max` | `[N < Integer]() -> N`, in `num.hd` | compiler |
| `int_wrapping_add`, `int_wrapping_sub`, `int_wrapping_mul` | the methods `wrapping_add`, `wrapping_sub`, `wrapping_mul` of `impl[N < Integer] N`, in `num.hd` | compiler |
| `int_count_ones`, `int_leading_zeros`, `int_trailing_zeros` | the methods `count_ones`, `leading_zeros`, `trailing_zeros` of `impl[N < Integer] N`, in `num.hd` | compiler |
| `int_rotate_left`, `int_rotate_right` | the methods `rotate_left`, `rotate_right` of `impl[N < Integer] N`, in `num.hd` | compiler |
| `format_int` | `format_int_into[N < Integer](value: N, destination: Ptr[u8]) -> (usize, usize)`, in `format.hd`; `rt/bytes.hd` declares the key too | compiler |
| `map_hash_seed` | `() -> u64`, in `rt/mod.hd`; the compiler mixes the `hd:rt` `hash_seed` import with a per-run counter | compiler |
| `fn_call`, `fn_mut_call` | the bodies of `Fn.call` and `FnMut.call_mut`, in `ops.hd` | compiler |
| `ref_identity` | `identity_of[T](target: &T) -> RefIdentity`, in `cmp.hd` | compiler |
| `mem_ref_address` | `address_of[T](target: &T) -> usize`, in `rt/memory.hd`; `rt/crossing.hd` keeps a private copy | compiler |
| `mem_keep` | `keep_alive[T](value: &T)`, in `rt/memory.hd`: a use of a value that no pass removes, with no code | compiler |
| `caller_location`, `caller_args` | `Location::caller()` and `Location::caller_args()`, in `meta.hd` | compiler |
| `descriptor_glue_mask` | `() -> usize`, in `rt/checked_report/mod.hd` | compiler |
| `snapshot_update` | `(site: string) -> bool`, in `testing.hd` | host primitive |
| `host_child` | `(process: i32, runs: bool) -> void`, in `rt/sys.hd`; the `hd:rt` `child` import | compiler |
| `host_idle` | `(watch: i32) -> i64`, in `rt/sys.hd`; the `hd:rt` `idle` import | compiler |
| `host_names` | `(name: string, to: i32) -> void`, in `rt/sys.hd`; the `hd:rt` `names` import | compiler |
| `host_scope` | `(capability: string) -> string`, in `rt/sys.hd` | host primitive |
| `host_served` | `(asks: i32, at: usize, bytes: usize) -> i64`, in `rt/sys.hd`; the `hd:rt` `served` import | compiler |
| `host_stop` | `(to: i32) -> void`, in `rt/sys.hd`; the `hd:rt` `stop` import | compiler |
| `panic` | `panic_with(category: string, message: string) -> void`, in `rt/bytes.hd`; `rt/alloc.hd` and `rt/checked/mod.hd` keep private copies that return `never` | compiler |
| `facts_of` | `[F](f: F) -> Facts`, in `meta.hd` | compiler |
| `downcast_ref`, `downcast_mut` | inherent methods of `dyn Inspectable` in `meta.hd` and `dyn Error` in `error.hd` | compiler |
| `type_id_of` | `TypeId.of[T < Inspectable]() -> TypeId`, in `meta.hd` | compiler |
| `block_on`, `task_cleanup_frame`, `task_abandon`, `task_pending_frame`, `task_race_frame`, `task_all_frame`, `task_wait_frame` | `task.hd`; `time.hd`, `ready_internal.hd`, `host.hd` and `sync.hd` declare `task_wait_frame` too | compiler |
| `task_wait_cell`, `task_wait_signal`, `task_idle_hook` | `rt/wait.hd` | compiler |
| `debug_texts`, `dbg_printer`, `dbg_write`, `repl_write` | `format.hd` | compiler |
| `panic_message`, `task_all`, `test_case`, `entry_write` | seeded items and `rt/entry/mod.hd` | compiler |
| `mem_pages`, `mem_grow`, `mem_load_u8` to `mem_load_u64`, `mem_store_u8` to `mem_store_u64`, `mem_copy`, `mem_fill` | `rt/memory.hd`, the `pub` functions of the runtime module `std.rt.memory` (spec 10 `module.rt.memory.*`) | compiler; only std can use these runtime memory intrinsics |
| `ptr_size_of`, `ptr_read`, `ptr_write`, `ptr_ref`, `ptr_mut`, `ptr_offset` | `rt/memory.hd`: `size_of[T]` and the methods of `Ptr[T]` in `std.rt.memory` (spec 10 `module.rt.ptr.*`); the checker makes `read` and `write` a `Read` and a `Store` of the pointer's target | compiler; only std can use this typed memory |
| `mem_string_bytes`, `mem_new_string` | `rt/memory.hd`: `string_bytes`, `new_string` and `new_string_after` in `std.rt.memory` (spec 10 `module.rt.string.*`); `Buffer` is hd over the allocator (`module.rt.buffer.*`) | compiler; only std can use these |
| `string_lower`, `string_upper` | `rt/bytes.hd`: `host_lower`, `host_upper` | host primitive |

## Intrinsic And Built-In Methods

| Member | Where | Lowering |
| --- | --- | --- |
| `add`, `sub`, `mul`, `div`, `rem`, `neg`, `bit_and`, `bit_or`, `bit_xor`, `not`, `shl`, `shr` | `@intrinsic` methods of the numeric impls in `ops.hd`; `shl` and `shr` have one impl per unsigned count type | TIR `Prim` |
| `eq`, `partial_cmp`, `cmp` | `@intrinsic` methods of the number, `char` and `bool` impls in `cmp.hd` | TIR `Prim` |
| `Index.index` on `string` | `ops.hd`; its body is the built-in indexing (`self[key]`) | built-in indexing, with its panics |
| `List`, `Map` | std structs in `collections/list.hd` and `collections/map.hd` over `std.rt.memory`'s `Buffer` | hd |

Every `List` and `Map` method is hd over `std.rt.memory`; string
methods and `Display.to_string` are hd over the `bytes_*` primitives and
ordinary impls. Keeping them in hd shrinks the compiler to a few kernels
and lets a program that never
calls a method compile none of its code.

## Host Capabilities

`selfhost/src/host_abi/table.hd` mirrors std's capability traits (`Console`,
`ConsoleInput`, `Clock`, `FsRead`, `FsWrite`, `Random`, `Http`,
`HttpServer`, `Workers`, `Net`, `Process`, `Sys`, `Signals`, `Env`,
`Args`, `WorkerPort`) with every host method; its `runners` are the test
runner traits, and its `handles` the traits of the handles those capabilities
give. The program that generates it checks it against std. It is not an intrinsic
registry.

## Annotations And Derivation

| Syntax used by `lib/std` | Declarations or targets |
| --- | --- |
| `@annotate::[F](.Fn)` | `std.ops.NumSuffix[F]`, `std.ops.StrPrefix[F]` |
| `@annotate(.Variant)` | `std.ops.DefaultVariant` |
| `@annotate::[F](.Field)` | `std.testing.arbitrary.With[F]` and the field rules of `std.validate` |
| `@annotate(.Fn, .Method)` | `std.durable.Step` |
| `@annotate(.Data, .Enum)` | `std.meta.Annotate` itself (the spec's self-bootstrap rule) |
| `@str_prefix` | `std.text.r` |
| `@num_suffix` | `std.time.ms`, `s`, `min`, `h`, and one in `num.hd` |

std also uses `@derive` and `@error`, which it derives itself as any
package does.

`by Structure` templates are in `cmp.hd` (`Eq`, `PartialOrd`, `Ord`,
`DeepEq`), `format.hd` (`Debug`, `Display`, `DbgStructural`), `ops.hd`
(`Default`), `hash.hd` (`Hash`), `encoding/serde.hd` (`Serialize`,
`Deserialize`, `MapKey`), `testing.hd` (`Arbitrary`), `validate.hd` (`Validate`),
`cli.hd` (`Cli`), `error.hd` (`Error` of a union) and `remote.hd`
(`WireStructural`).

## Layers

| Layer | Modules | Uses layers |
| --- | --- | --- |
| `std.core` (`lib/std/core`) | `std.core` from `core/mod.hd`: the seeded names, and `Copy`, `Eq`, `Hash`, `Hasher` | ordinary module imports |
| `std` (`lib/std`) | the root files other than `prelude.hd` and `testing.hd` | `std.core`, `std.rt` (`std.rt.bytes`) |
| `std.rt` (`lib/std/rt`) | the runtime modules, such as `std.rt.bytes`, `std.rt.memory`, `std.rt.alloc` and `std.rt.cycle` | `std.core` |
| `std.rt.entry` (virtual `rt/entry/mod.hd`) | `std.rt.entry` | `std`, `std.core` |
| `std.rt.checked` (`lib/std/rt/checked`) | `std.rt.checked` | `std`, `std.rt`, `std.core` |
| `std.rt.checked_report` (`lib/std/rt/checked_report`) | `std.rt.checked_report` | `std.rt.checked`, `std.rt`, `std.core` |
| `std.testing` (`lib/std/testing`) | `std.testing` from `testing.hd`, plus `std.testing.arbitrary` | `std` |
| `std.prelude` (`lib/std/prelude`) | `std.prelude` from `prelude.hd`, plus `std.prelude.testing` | `std`; `std.testing`, through the test-only re-export of `it` |

Module loops follow the sibling-group rule. `testing.hd` and
`testing/arbitrary.hd` are a parent and its child, so their loop is legal
([`module.cycle.sibling-group.siblings`](../../spec/lang/10-modules.md#r-module.cycle.sibling-group.siblings)).
The compiler's units are module groups, not these layers
(`docs/compiler/resolution.md` §4.8); the table shows std's layers.

`std.core` declares the traits that `List` and `Map` name, which `std.ops`,
`std.cmp` and `std.hash` re-export. It follows ordinary module imports.
Core and runtime modules see only `std.core`'s prelude row; explicit
imports determine their other dependencies. The entry
glue (`lib/rt_entry.hd`, module `std.rt.entry`) and the checked
runtime use `std.format`, `std.process`, `std.error` and `std.encoding.json`, so
each is a layer of its own under `rt/`, above the root. Every other
prelude origin is in layer `std`, so the fixed uses give every other
layer an edge to `std`.
