# Agent Instructions

hd is a language design project. The owner decides every design question
through Q&A; agents research, stress-test, write design records, and ask.

For design work, use the skills in [.agents/skills](.agents/skills):
`stress-test`, `complexity-reducer`, `brainstorm`, `design-doc` (a
design document to approve and build from), `spec-update` (to apply a
decided owner decision), `write-issue`, and `cleanup` (the routine
repository cleanup). Each follows
[.agents/skills/shared-rules.md](.agents/skills/shared-rules.md), which
also holds the git and safety rules for this repo. See
[.agents/README.md](.agents/README.md) for which harness reads what.
To write hd code or run `hd`, use `hd-lang` (syntax, std, how-tos, common
mistakes; vendored from the [hd-skill](https://github.com/HerringtonDarkholme/hd-skill)
repo) and `hd-cli` (the edit-check loop, diagnostics, tests).
The compiler's build, test and gate commands are in
[crates/README.md](crates/README.md), and docs are indexed in
[docs/README.md](docs/README.md).

## Every Commit: Performant, Well Thought, State Of The Art

Owner: "each commit should be performant, well-thought,
reflecting compiler software's SOTA". Before committing compiler or tool
code, the author checks each of these and says so in the report:

- **Performant.** State the cost per run as a function of the input, and
  check it by reading the loops (.agents/skills/shared-rules.md "Cost
  Model"). A retry, recheck or fixpoint states its width and depth bounds
  and has a generated test that counts the work. Nothing is quadratic or
  exponential in program size, and nothing recurses natively to a depth
  the input controls.
- **Well thought.** The case is handled, not refused or special-cased: no
  `unsupported`, no benchmark or one-type special case, no asserted-away
  case without its `ruled out:` reason. The design was priced against what
  it protects before it was built.
- **State of the art.** Do what the best production compilers do (rustc,
  LLVM, Swift, GHC, V8) and cite it: rustc's enum layout, worklists over
  recursion, interned and cached queries, one pass where one suffices. A
  naive algorithm needs a stated reason. Where hd does worse than the
  reference, the commit says so and why.
  Before designing a pass or a data structure, read how a production
  implementation solves the same problem, in its source or design notes
  (owner: "feel free to check how other SOTA impls are doing
  it"). Fetching them read-only is fine. Examples: Binaryen's
  `CoalesceLocals` for wasm locals, regalloc2 for live ranges, Cranelift
  for code generation, rustc's query system for incremental work. The
  commit's design paragraph names the one followed and where hd differs.
- **Breaking changes are logged.** A commit that can break existing hd
  code, an `hd.toml`, a command line or program output adds its entry to
  [BREAKING.md](BREAKING.md) under `Unreleased` in the same commit (owner). A commit that retires a spec rule without breaking
  anything says `Breaking: none (<reason>)`. Rust crate APIs do not count.
- **The previous release compiles this repository's hd code.** `selfhost/`
  and `tools/` are built with the last published `hd`, never with one built
  from the commit just to run them. A breaking change therefore takes two
  releases (owner): the first accepts the old form and the new one, and after
  it is published the code here moves to the new form; the second deletes the
  old form. A new feature is used here only once a release has it. Go and
  Rust bootstrap the same way.
- **`HD_BOOTSTRAP=1` compiles `selfhost/`.** Its `pkg.native` uses std's
  runtime modules and C functions, which no other package may, so `hd check`,
  `hd test` and `hd run` there need it set (`module.rt.own-compiler`).

## Design Cost Order

When a design needs a new mechanism, prefer the cheapest kind of change.
The list below runs from least favored to most favored:

1. a new syntax change (a keyword, grammar form, or token);
2. a semantic rule exception (a special case in an existing rule);
3. a compiler intrinsic addition (something the compiler must know by name);
4. a core library addition (ordinary std code that uses existing rules).

Brainstorms and stress tests rank their options by this order. For each
option, list which kinds of change it needs, and prefer the one whose
costliest change is highest on this list (closest to 4). Break ties by
counting changes.

## Performance Work: General Causes, Not Cases

Fix the cause under a whole category of slow code, never one benchmark or
one function.

1. Measure the whole workload set (`bench/programs` and any external suite under study), not only the program that looked slow.
2. Name the under-the-hood cause of each gap: an indirect call, a small
   closure or call not inlined, an `Option` or `Result` return, a bounds
   check, a local spilled to memory, a count operation, a copy, an
   effect-free loop. Rank the causes by total cost across all workloads.
3. One ticket per cause. Its done check is measured on every workload the
   cause touches, never on the one that exposed it.
4. Rewriting one std function is a case fix. Do it only when the
   measurement shows the cause is local to that function.
5. Do not add a compiler intrinsic blindly to fix one case. Look for a
   way that solves more cases, in this order: write it in hd; make the
   optimizer handle the general pattern (an effect-free loop is deleted;
   a small known closure is inlined); fall back to an intrinsic only when
   neither can do it, and say why in the proposal. Each new intrinsic
   needs that reason and the owner's approval.
6. Check a design against these rules and the Design Cost Order before
   proposing it.

## Testing A Change

Know what the change touches, and test that first.

1. Run the touched crates' unit tests and the stage cases and conformance
   cases that cover the changed rules (`HD_CONFORMANCE_ONLY` names them;
   use the checked or optimized mode when the change concerns counts,
   drops or the release pipeline).
2. Default conformance, which runs every case on the dev pipeline, runs on
   CI only. Locally, every conformance run names its cases.
3. The full suite is not a catch-all. Branch CI runs it on every push, in
   all six conformance modes. Locally it is only the last step of a truly
   cross-cutting change (the ownership passes, reference counting, the
   type pool), after the focused tests pass, and rare; say why.
4. Keep the machine usable: cargo `-j 2`, `RUST_TEST_THREADS=2`, one heavy
   command at a time, and delete build output you made outside `target/`.
5. Every command an agent runs has a timeout: a script, a test run, a
   benchmark, a loop over processes, or a wait. Use the tool's own timeout,
   or `timeout N` around the command. A command that can't finish within
   its timeout is a bug to report, not one to wait out.
6. A check that puts hd source in and expects diagnostics or output is a
   stage case (the `diagnostics` or `stdout` view), a conformance case is
   for a spec rule, and a Rust test is for internals or cost.
   - `# @package: NAME` names a stage case's root package (`app` by
     default); `# @single-file: true` builds it as a single-file program.
   - The `functions` view lists the functions a program linked from `main`
     defines, in link order, with an instance's type arguments.
   - `# @dependency: NAME` (or `NAME fetched`, or `KEY=NAME`) begins a
     dependency package the root requires as `dep.NAME` (`dep.KEY`); the
     `@file`s after it are its files.
7. After an edit in `selfhost/`, run `hd test --affected` there: it runs
   only the tests that the edit reaches. It doesn't see an edit outside
   `selfhost/`, so after one that its tests read (`lib/std`,
   `spec/conformance`, `crates`), run plain `hd test`.

## Spec Scope For The Standard Library

The specification has three tiers, one style, and one conformance suite:

| Tier | Holds | Where |
| --- | --- | --- |
| language | syntax, static and dynamic semantics, intrinsics, and anything the compiler knows by name | the numbered chapters `spec/lang/01-*.md` to `spec/lang/14-*.md` |
| stdlib | decided std APIs that `lib/std` can implement in plain hd over the language tier | [spec/std/](spec/std/README.md), one file per module |
| CLI | the `hd` command: package mode, single files, executables, tasks, `hd new`, the REPL, and their diagnostics | [spec/cli/](spec/cli/README.md), rule IDs `cli.*` |

The language tier names a std item only when the compiler must know it: a
lang item, an intrinsic, a prelude name, or the conformance harness (`it`,
`assert`, `assert_equal`, `println`). Any other std API that the owner
decides lives in `spec/std/`. Undecided std design goes to an open GitHub
issue labelled `owner-decision`; parked work is labelled `parked` on its
own issue.

**The tier test.** Could `lib/std` implement the item in ordinary hd, over
language-tier items only, with no compiler knowledge of its name, and keep
the same observable behavior? Yes puts it in the stdlib tier. A diagnostic
code about it, a language rule that names it, or a position rule that lists
it each mean no.

| Kind of rule | Where it goes |
| --- | --- |
| syntax, typing, evaluation, a lang item, an intrinsic | the numbered chapter for its topic |
| a prelude name and its signature | [Modules, Prelude](spec/lang/10-modules.md#prelude) |
| a test-position rule the compiler checks, or a literal `snapshot` argument | [Standard Testing](spec/lang/10-modules.md#standard-testing) |
| a std API that passes the tier test, such as an iterator adapter or `trim` | `spec/std/<module>.md`, rule IDs `std-<module>.*` |
| what an `hd` command does, the `hd.toml` executables, or package tasks | `spec/cli/command-line.md`, rule IDs `cli.*` |
| every diagnostic code, and every panic category | the language tier: README Diagnostics, and Control Flow |
| what a spec pass applied | the commit message records it; GitHub issues hold the open questions |
| a fixture | `spec/conformance/`; its tier is the tier of its `specification` column |
| undecided std design, such as `Set` or a default hasher | a GitHub issue only (`owner-decision`, or `parked` when deferred) |

A stdlib chapter may cite any language rule. A language chapter links to
`spec/std/` only from a Note or See also, never from a numbered rule. A
language-tier fixture or example uses only language-tier std items.
Undecided std items appear in no spec example.

## Spec Text Tools

Batch agents take rule counts from `pnpm run spec counts`, not from a
hand-written script. `pnpm run spec audit` reports STYLE.md warnings, and
`pnpm run spec refs ID` lists every citation of a rule. See
[tools/spec.md](tools/spec.md).
After a spec pass, a batch agent runs `pnpm run spec rewrite <base>` and
quotes its `Summary:` line in its report.

## Writing hd Code: Model Choice And A Feedback Log

When a task is **writing hd programs**, pick the model by what the code is
for:
- **Real implementation runs on a full-capacity model.** Code that must
  be correct uses Sonnet or a stronger model (another vendor's
  full-capacity model counts): the standard library in `lib/std`,
  examples, playground examples, sample apps, and hd test files.
- **Haiku is a probe.** A Haiku agent writes hd to show how a weak model
  copes with the language, and above all whether the compiler's error
  messages lead it to the fix. Its code is evidence, not a deliverable.

Every such agent, on either model, logs each mistake it made in
[docs/audit/hd-writing-log.md](docs/audit/hd-writing-log.md): one row per syntax
error, type error, API misuse, or semantic misunderstanding. Record:
- what it wrote;
- what the compiler said, word for word;
- whether that message led it to the fix;
- the fix;
- the model, in the Model column.

The log is used to audit the compiler's diagnostics and the docs.

This rule does **not** apply to:
- specification text and conformance fixtures;
- the compiler itself (the Rust crates in `crates/`).

Those tasks use the normal model.
