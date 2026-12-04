# hd Writing Log

Mistakes that agents made while writing hd code, used to audit the
compiler's diagnostics and the documentation. The rule is in
[AGENTS.md](../../AGENTS.md#writing-hd-code-model-choice-and-a-feedback-log).

**Consolidated 2026-12-04** from 1796 rows (2026-09-29 to 2026-12-03).
The raw rows are in git history at `90a97ea597`, `docs/audit/hd-writing-log.md`.
New mistakes go in the table at the end; the next consolidation folds them in.

## By diagnostic

"Helped" counts whether the message alone led to the fix (yes / partly / no). A code marked
*gone* no longer exists in `crates/hd_diag/src/codes.rs` (removed, renamed, or a runtime panic name).

| Code | Rows | Helped y/p/n | Last seen | Recent example: wrote → fix |
| --- | ---: | --- | --- | --- |
| (no diagnostic) | 721 | 530/86/77 | 2026-12-03 | Made the Read implementation itself affine to attach finalization → Keep a Copy file facade over counted MemoryOpenState; the !Copy state owns Drop… |
| `syntax-error` | 176 | 122/33/21 | 2026-12-03 | Closed a multiline if condition at its continuation indentation, equal to its body's. → Put the closing parenthesis and colon at the if header's indentation. |
| `type-mismatch` | 98 | 72/19/7 | 2026-12-03 | `hits & !seen` to complement a mask → `~seen`: `Not` is the `~` operator; `!` is boolean only |
| `unknown-method` | 80 | 35/26/18 | 2026-12-03 | Called `Path::new("not-executed")` → `Path("not-executed")` |
| `unsatisfied-trait-bound` | 54 | 33/13/8 | 2026-12-01 | `v ^ Simd::splat(0)` with `v: Simd[u8, 16]` → `v ^ Bytes16::splat(128)`, naming the type |
| `unknown-name` | 51 | 36/12/3 | 2026-12-03 | `bytes_len(text)` and `bytes_at(text, i)` in a package → `text.len()`; a byte through `Bytes16::load_str_or(text, i, 0).lane(0)`, since … |
| `missing-let` | 43 | 41/2/0 | 2026-11-30 | Used `files: *mut dyn FsWrite := $.use(FsWrite)` → Use `let files: *mut dyn FsWrite = $.use(FsWrite)`. |
| `assertion-failed` *gone* | 40 | 23/13/4 | 2026-12-03 | Called value-receiver `source.take(2)` on a counted concrete Cursor expecting its origina… → Use Rust's explicit `by_ref().take(2)` ownership pattern, retaining the counted… |
| `local-reference-escapes` | 39 | 32/4/3 | 2026-11-29 | Passed inferred `$.use(FsRead)` to a `*mut dyn FsRead` parameter. → Use a borrowed `&mut dyn FsRead` parameter; the query retains nothing. |
| `unknown-trait` | 25 | 23/2/0 | 2026-11-29 | `impl From[Cents] for Dollars:` with no `use` of `From` → `use std.convert.{From}`; the message does not name the module |
| `missing-requirement` | 21 | 14/6/1 | 2026-12-03 | ``textual := generic_factory(text)`` → ``Parenthesize generic_factory's function return type`` |
| `mixed-signedness` | 21 | 18/3/0 | 2026-11-01 | Summed an `i32` result into `let mut total = 0`, whose type became `usize`. → `let mut total: i32 = 0`; the hint converts the wrong side. |
| `unknown-module` | 18 | 2/6/9 | 2026-11-28 | Dependency files `lib.hd` and `marks.hd` outside `src/` → Follow the dependency fixture example: `src/lib.hd`, `src/marks.hd`, and root `… |
| `mutable-receiver-required` *gone* | 17 | 7/10/0 | 2026-10-19 | `let stack: mut List[Frame]`, then `stack[i].body.push(x)` with `body: mut List[Node]` → `mut List[mut Frame]` |
| `missing-contextual-enum-type` | 15 | 11/4/0 | 2026-11-30 | `(parse_i32(w), parse_i32(f))` matched with `(.Ok(w), .Ok(f))` → nest two `match` expressions |
| `mutable-upgrade` | 15 | 11/4/0 | 2026-12-01 | `slot := Slot { .. }` then `self.slots.push(slot)` into a `mut List[mut Slot[K, V]]` → `let slot: mut Slot[K, V] = Slot { .. }` |
| `cannot-infer-type` | 14 | 6/6/2 | 2026-11-30 | `samples * Simd::splat(gain)` → `Simd::[i16, 8]::splat(gain)`: an operator's right operand gets no expected type |
| `not-writable` | 13 | 12/0/1 | 2026-11-30 | Treated a list pattern binding as a mutable reference to the matched list → Match a non-Copy wrapper through a reference and write through that wrapper's b… |
| `references-not-yet-checked` | 13 | 8/5/0 | 2026-11-22 | `fn seed_probe_uniq_peer_slot() -> &'static UniqMap[i32, i32]` → An ordinary token dependency also rejected global storage; the final test retur… |
| `mut-on-primitive` | 10 | 10/0/0 | 2026-11-21 | `let mut number = +7` → use an aggregate `Number` for the explicitly mutable global control |
| `std-only-use` | 10 | 7/3/0 | 2026-12-03 | `hd test lib/std/time.hd` to run std's doc tests → Copy each doc block into a scratch test file; no command runs std's own doc tes… |
| `unknown-type` | 9 | 5/2/2 | 2026-11-25 | `StringBuilder::new()` and `parse_f64(..)` with no `use` → `use std.text.StringBuilder`, `use std.num.parse_f64`; the message names neithe… |
| `discarded-must-use-value` | 8 | 8/0/0 | 2026-11-22 | discard an Option/Result-returning call as an expression statement → Explicitly discard with `_ := call(...)` when checking API availability |
| `unknown-import` | 8 | 3/2/3 | 2026-11-27 | Invoked a binary embedding the pre-edit std → Rebuild the native dev compiler before checking new std items |
| `trait-method-signature` | 8 | 5/2/1 | 2026-11-04 | Reran conformance after editing packed std without rebuilding `hd_command` → Rebuild `hd_command` after every `lib/std` edit because the executable embeds t… |
| `missing-capability` | 8 | 8/0/0 | 2026-11-29 | Generated every bench package with only `Console = true`. → Grant Clock for dyn_iter, matching the study harness. |
| `argument-count` | 7 | 5/1/1 | 2026-11-29 | Called the callback after its `Fn` bound failed to resolve. → Import `std.ops.Fn` to resolve the callable bound. |
| `invalid-result-propagation` | 7 | 5/0/2 | 2026-11-28 | Checked a propagated regex construction with unresolved raw-string prefix → Resolve the missing `r` import; the propagation then checks unchanged. |
| `private-type-leak` | 7 | 6/1/0 | 2026-11-18 | `pub enum`-less `enum CliError` returned by `pub fn main!`, plus `From` used without impo… → `pub enum CliError` and `use std.convert.From`; the third error is a follow-on … |
| `missing-entry-point` | 7 | 6/1/0 | 2026-12-03 | `hd build pure.hd` with `pub fn main` inside a package dir expecting a standalone module → built it as its own package with `src/main.hd` |
| `explicit-panic` *gone* | 7 | 4/1/2 | 2026-12-03 | Used `stat!(path).is_ok()` as existence → Flatten Result's optional Entry before checking presence. |
| `integer-literal-range` | 6 | 3/3/0 | 2026-11-02 | `threshold := (0xFFFFFFFFFFFFFFFF - count + 1) % count` with `count: u64` → `let largest: u64 = 0xFFFFFFFFFFFFFFFF` first; a literal on the left of `-` doe… |
| `non-reassignable-binding` | 6 | 5/1/0 | 2026-11-28 | Tried to change a value held directly by a `using!` binding → Bind a mutable value, then register its `&mut` reference with `using!`. |
| `marker-template` | 6 | 6/0/0 | 2026-11-25 | Give a `by Structure` union template a constant-only body → Use a Noop walker and call `Structure::walk` before returning. |
| `unknown-field` | 6 | 3/3/0 | 2026-11-30 | Accepted formatter output that moved `.send` out of a bang call → Bind the request before calling `request.send!()`; check the formatted fixture. |
| `reference-result-without-source` | 6 | 1/5/0 | 2026-11-13 | `fn seed_probe_uniq_peer_slot() -> &'static UniqMap[i32, i32]` → An ordinary token dependency also rejected global storage; the final test retur… |
| (syntax check only) | 5 | 0/0/5 | 2026-09-29 | `{ ... }` blocks in match arms, as in `0 => { 1 }` → an expression after `=>`, or an indented body |
| `readonly-argument-to-mutable-parameter` *gone* | 5 | 5/0/0 | 2026-10-17 | `let p = Parser { .. }` then `expr(p, 0, vars)` where the parameter is `p: mut Parser` → `let mut p = Parser { .. }` |
| `missing-eq` *gone* | 5 | 5/0/0 | 2026-10-05 | `enum Currency` compared with `==` in match without trait → `@derive(Eq)` on enum definition |
| `expected-expression` *gone* | 5 | 2/3/0 | 2026-10-06 | `assert_equal(to == ..=5, false, ...)` → bind the range first: `let to_five: RangeTo[i32] = ..=5` |
| `missing-result-type` | 5 | 1/4/0 | 2026-11-24 | `pub fn step_with_row(self, n: i32) $ Jobs:` → Make the recursive helper private; keep its result inferred and retain its writ… |
| `bang-call-outside-suspension` | 5 | 5/0/0 | 2026-11-21 | `pub fn main()` calls `write_text!` → declare `pub fn main!()` |
| `integer-overflow` *gone* | 5 | 3/2/0 | 2026-11-24 | `out[label(i)] = i * i` for `i` up to 100000 in `i32` → `i * 3`, which stays within `i32` |
| `not-callable` | 5 | 2/2/0 | 2026-12-03 | `u32(point)` for a char in a header-value validator → Validate the UTF-8 bytes directly; char has no public constructor-style numeric… |
| `prelude-name-shadow` | 5 | 5/0/0 | 2026-11-25 | `fn never() -> bool` → Renamed the helper to `falsity`. |
| `conflicting-access` | 5 | 3/2/0 | 2026-11-18 | `let loan: &i32 = owner; owner = box(+9); _ := *loan` was expected to succeed by retainin… → Withdraw the permissive runtime fixture; the explicit `&*owner` baseline diagno… |
| `no-common-type` | 4 | 3/1/0 | 2026-11-24 | match arms `f32(c.int(1, 1000)) * 1.4e-45` and `c.float(-1.0, 1.0) * 3.4028235e38` in a f… → bind each constant first: `let tiny: f32 = 1.4e-45` |
| `private-member` | 4 | 4/0/0 | 2026-10-15 | `pub data Dollars:` with `amount: i32`, built as `Dollars { amount: 0 }` in another module → `pub amount: i32` |
| `readonly-root` *gone* | 4 | 3/1/0 | 2026-10-19 | `let m = Matrix::filled(2, 3, +0)` (returns `mut Matrix[T]`) then `m[(1, 2)] = +7` → `let mut m = ..` (types.bind.let-readonly); the message does not name `let mut` |
| `binding-not-yet-visible` | 4 | 4/0/0 | 2026-11-14 | Injected `pattern_compile_count` below `Regex::new` → Put the test counter before `impl Regex` |
| `invalid-test-statement` | 4 | 1/1/2 | 2026-11-12 | `tests: it("an early loop exit copies no shared buffer"):` in an injected std runtime mod… → Import `std.testing.{assert, assert_equal, it}` inside `tests:`, as other injec… |
| `structure-outside-template` | 4 | 3/1/0 | 2026-10-31 | `impl[T < Structure] Eq for T by Structure` as the compiler-recognized union-template form → Bind the template with the sealed compiler-supplied `UnionType` marker and keep… |
| `bare-parameter-impl-target` | 4 | 4/0/0 | 2026-11-24 | `impl Local for T` inside `fn measure[T]` → Implement the local traits for Item; make failed method lookup on unbounded T t… |
| `unknown-manifest-key` | 4 | 4/0/0 | 2026-11-29 | `version = "0.1.0"` in scratch `hd.toml` → Remove the unsupported package version field. |
| `invalid-inline-decorator` | 4 | 4/0/0 | 2026-11-25 | `@inline(Always)` → `@inline(.Always)` |
| `redundant-let-mut` | 3 | 3/0/0 | 2026-11-07 | `let mut current = text` for a captured string changed by assignment only. → Use `let current = text`; no `&mut current` is taken. |
| `private-main` | 3 | 2/1/0 | 2026-10-28 | `fn main() -> void:` as a single file's entry point → `pub fn main() -> void $ Console:` |
| `unknown-variant` | 3 | 1/2/0 | 2026-10-26 | `retry!(backoff, when=HttpError.is_transient)` → `fn transient(error: HttpError) -> bool: error.is_transient()` |
| `type-used-as-value` | 3 | 2/1/0 | 2026-11-25 | `let t = Clock.now()` → `now()` from `std.time`, or `$.use(Clock).now()` |
| `folder-cycle` *gone* | 3 | 1/2/0 | 2026-11-11 | Put a std program importing `std.rt.checked_report.pairs` in the root `main.hd` folder. → Put the focused program in its own `rt_count_pair_tests/mod.hd` folder, as the … |
| `host-contract` *gone* | 3 | 3/0/0 | 2026-11-10 | Run a pending package-host `block_on` call under plain Node. → Give the blocking-Pending driver regression an explicit JSPI-enabled host. Keep… |
| `duplicate-binding` | 3 | 3/0/0 | 2026-11-23 | Declare `found := ...` twice in the same loop scope → Use distinct front_item and back_item names in both directions |
| `missing-supertrait-implementation` | 3 | 3/0/0 | 2026-12-01 | Declared `pub trait Replacer` with its unintended default Copy supertrait → Declare `pub trait Replacer < ?Copy` so native replacement values and mutable r… |
| `inline-always-uncopyable` | 3 | 3/0/0 | 2026-11-27 | Marked a bang function `@inline(.Always)` while testing heuristic bang inlining → Use `@inline(.Auto)`; preserve the existing Always diagnostic policy |
| `nonconstant-generic-argument` | 3 | 3/0/0 | 2026-11-21 | `isize`/`5isize` → replace the assumed `isize` family with the specified `string` family and `"ok"` |
| `unreachable-match-arm` | 3 | 3/0/0 | 2026-11-28 | Added a match arm after the prior wildcard in src/features.hd:219 → Make the prior wide-value arm explicit as case 17. |
| 62 other codes, under 3 rows each | 77 | | | `ambiguous-method`, `index-out-of-bounds`, `duplicate-tests-block`, `doc-comment-without-target`, `trailing-block-position`, `unclosed-delimiter`, `unreachable-code`, `time-limit`, `overlapping-impl`, `internal-error`, `invalid-assignment-target`, `missing-return-value`, … |

## Recurring habits from other languages

Counted over the rows' "Wrote" column.

- `Some(x)`/`None` written without the leading dot (`.Some(x)`/`.None`): 42
- std paths that do not exist (`use std.x.y`): 31
- tuple fields as `.0`: 30
- `.unwrap()`: 25
- string formatting in another language's form: 15
- `Type::new(...)` constructors: 14
- a stale compiler or embedded std: 9

## New rows

Append one row per mistake. Kind is `syntax`, `type`, `api` or `semantic`; Helped is `yes`, `partly` or `no` (did the message alone lead to the fix?); keep Wrote and Fix to one line where possible.

| Date | Task | Kind | Wrote | Compiler said (verbatim) | Helped? | Fix | Model |
| --- | --- | --- | --- | --- | --- | --- | --- |

| 2026-12-01 | #2514 Wasm-size port | type | Wrote `let at = .Some(index)` without an expected enum type | `missing-contextual-enum-type`: "`.Some` needs an expected enum type" | yes | Annotate `let at: usize?` | GPT-6 (Codex) |
| 2026-12-01 | #2514 Wasm-size port | api | Called `length.min(200)` on usize | `unknown-method`: "no method `min` on usize" | yes | Import `std.cmp.min` and call `min(length, 200)` | GPT-6 (Codex) |
| 2026-12-01 | #2514 Wasm-size port | semantic | Bound a test result as `report`, shadowing the function before another call | `not-callable`: "Json is not a function" | yes | Name the result `empty` | GPT-6 (Codex) |
| 2026-12-01 | #2514 Wasm-size port | semantic | Copied the raw-byte scan for an active data offset end marker | Compiler accepted it; format-source review and a valid 22-byte offset-11 module exposed that an immediate can contain `0x0b` | no diagnostic | Decode integer/global immediates and extended-const operators before recognizing the end opcode | GPT-6 (Codex) |
