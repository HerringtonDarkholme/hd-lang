# Cache

Part of the [compiler design](ARCHITECTURE.md).

## 5. Cache

`selfhost/src/cache` holds the memory and disk stores, the entry framing and
the key functions. The driver (`selfhost/src/driver`, `selfhost/src/graph`) decides
what goes in each entry and when to look one up.

### 5.1 Where Things Live

| Data | Location | Shared | Why |
| --- | --- | --- | --- |
| compiled entries (§5.2) | `$HD_CACHE/obj/` | per user, across worktrees and packages | keys are content hashes, so worktrees on one commit share everything |
| fetched dependency trees | `$HD_CACHE/pkg/` | per user | [Cache](../../spec/cli/command-line.md#cache) |
| std sources | external native tree or browser bundle | per compiler source identity | std's interfaces and checks are ordinary `obj/` entries under a toolchain key that holds std's hash |

`$HD_CACHE` resolves as [`cli.cache.directory`](../../spec/cli/command-line.md#r-cli.cache.directory)
says.

### 5.2 Entry Kinds

| Kind | Content | Written by | Read by |
| --- | --- | --- | --- |
| `iface` | nothing: a unit's interface is its row of its source set's `depfiles` record. The kind keeps old disk indexes valid | none | none |
| `check` | one module and role, in sections: diagnostics with severities and fix-its, metadata with the module's content hash, the module's items, TIR (only when the module has no error), its test cases and what each of its entry points needs of the host (`selfhost/src/check/starts.hd`), the module's flow (what its statements and functions read and call), `dbg` references, frame names with each body's frame sites (each syntax node's code line and newlines past its start, so a warm run's positions read no parse or text), its part of its unit's checks, and the C tables of its host traits; a REPL input adds its bindings | `ModulePrep` | output, the jobs of several modules, D2, `hd check --tests`, `hd test` |
| `lint` | a root module's lint findings, under its `check_key` and the linter's identity; a hit skips the analysis walk | `ModulePrep` when the lint hook runs on the module | `ModulePrep` |
| `uses` | a module's uses index, under its `check_key`: what each name it spells refers to, which references read | `ModulePrep` when the run records uses | hover, definition, references (`selfhost/src/ide`) |
| `parse` | empty: its presence says a file's bytes parse with no diagnostic | `ModulePrep` | `ModulePrep`, before trusting a `check` hit |
| `graph` | empty, per source set and unit-row content (`rows_claim_key`): its presence says a run published those unit rows | a set's last `UnitIface` or `HeaderCheck` | `UnitGraph` |
| `depfiles` | per source set, its last-run record (stamp and skim per file) and, per check run kind, its module rows and unit rows: the unit's interface (§4.11), its anchored diagnostics, private and loop names, module uses, its transitive hash and value units (§5.3) and read list, then its header findings and use diagnostics (`hdr_key`); per directory of packages, what each file holds; per job of a command, its answer (§5.5), but for a program, which is a `link` entry; per job about a build's modules, its answer and the hash of each read (`selfhost/src/modules`) | a run that changed the set's files; a check run that changed a row or missed its result | every later run (§5.5) |
| `link` | the program's Wasm, keyed by `prog_key`; the module that a build writes or a test runs, made from it, under the run key of §5.5; the REPL prelude with its session exports | `Link`; `hd build`, `hd run`, `hd test` | D2, the REPL; the same commands |
| `owned` | one body after the ownership passes, in the wire form's owned section, and its hash. A std body is keyed by the toolchain (std's hash), pipeline, build profile, the checked and verify settings and the checked body's TIR hash. A std generic instance whose arguments name only std declarations (every nested type, closure capture, trait binding and row) is keyed as a std body plus its canonical arguments, so programs share it, as rustc shares upstream monomorphizations. A dev build's package body and any other generic instance add the root package's key and settings; an instance adds its instance key. Their entry lists the bodies the passes read, each by path and TIR hash, and the non-std declarations the body, those bodies and the owned form name, with the instance's type arguments, each by its deep hash (`selfhost/src/program/declared.hd`), checked on load, so an added function no body names keeps every entry. A body the compiler writes in a dev build (`selfhost/src/program/stored.hd`) is keyed by the body as written, its canonical type arguments and the same settings, and lists the same reads. A release component's and inlined body's entry records the same declarations as `Decl` reads. An entry of a whole body also holds what collection's scans of it, one per sub-body, asked for (`docs/compiler/back-half.md` §13.2), and a dev build's what the walk of the program reads of it, with what the back end was told of the body apart from its code, so a build reads the code of the bodies that it links again | `Collect`, after the passes on a miss | `Collect`, before running them |
| `decls` | the deep hash of each declaration of a program, by its path hash (`selfhost/src/program/declared.hd`), which `owned` and `unit` entries hold. Keyed by the bytes of its modules' items, so an edit in a body keeps it | the first ownership walk of a build | the same |
| `effects` | in a release build, what a call of one instance does as the inliner reads it, the digest of what each callee does, and what was read of the program (`selfhost/src/program/effects.hd`). Keyed as the instance's owned form is, so an edit that leaves what a body does leaves its callers' entries | the search that finds a summary, when it ends | the same |
| `unit` | one instance's emitted unit in a dev link, before the link's finish (`docs/compiler/wasm.md` §23.41), in sections: each other instance its emission read with that instance's content hash then, checked on load; the type tables of its types; the unit. Keyed by the run (toolchain, pipeline, profile and settings), the link's program-wide facts, the instance key and the instance's content, which holds the deep hash of each non-std declaration its body, type arguments, call targets and loan rows name (`selfhost/src/program/declared.hd`), so an added function no unit reaches keeps every key | `Link`, after emitting a unit | `Link`, before emitting it |
| `linked` | keyed by the run and the program (its package and what is built of it), not by content; the next link checks hashes, and replaces the entry when they are others. In a release build, one an instance: what the link made of its unit, step by step, each with a hash of what the step read. In a dev build of 1,024 functions or more, two: the hash of each unit of the last link from units, and what that link settled, with its module, which a later link patches (`docs/compiler/wasm.md` §23.45) | `Link`, for the units its passes ran on; a dev `Link` from units | the next `Link` of the program |
| `collected` | the last collection of one program (`selfhost/src/program/coordinator.hd`), in sections: the instances whose bodies it asked for; each question it asked, in order, with a hash of the answer without syntax nodes, and of an answer that names a package's section the deep hashes of the declarations it asked for, so an added function no body names keeps the entry; the program it gave. Keyed by the run, the program and the job that starts the collection, not by content: a build asks the questions again and compares, and replaces the entry when an answer is another | `Collect`, after collecting | the next `Collect` of the program |
| `deep` | the row of a type at each eighth level of a type's nesting, which the bodies of `owned` entries name by its hash. Keyed by its content. A body whose rows are not all there is a miss | the optimizer's instances, as they write bodies | the readers of `owned` |
| `clpack` | the engine's machine code of every function of one program, by the engine's key, keyed by what names the program over its edits and the engine's compilation settings; a private entry (mode 0600, read only when the reader owns it alone) | `selfhost/src/native/pack.hd`, after a compile that compiled a function | the next compile of the same program for `native`, edited or not |

`EntryKind` names only the kinds above; a kind's discriminant is part of
the entry layout.

**Sections, not entries.** An entry's lookup and publication cost more
than the work inside most small entries. So the unit of an entry is the unit of invalidation, never a
smaller one: a module's diagnostics, items and TIR are sections of one
`check` entry, all functions of `check_key(m)`. A reader takes only the
sections it needs.

- **What was judged of several modules.** The order of a unit's module
  cycles, that no units overlap, and that a unit's modules have no error
  together are rows of the package's module record (`ORDER`, `APART` and
  `JOINT` of `selfhost/src/graph/rows.hd`), without bytes of their own: the
  row of an order holds its runs in the index. The first is keyed by the flow
  of each module of a cycle, so an edit of a body that reads the same keeps
  it; the second by the hashes of every interface; the third by the
  `check_key` of each module that has a part, so a program judges std's units
  in the first build of a toolchain alone. One with an error has no row, so
  every run reports it again. The errors of the crossing closures have none
  either: a look at what each check found says that most programs need no
  such job.

### 5.3 Key Composition

Every key is `H(kind tag, fields...)` over canonical bytes, with
xxh3-128. The keys of interfaces, headers and checks are hd's
(`selfhost/src/graph/keys.hd`), made in the run's loop
(`selfhost/src/graph/run.hd`), which also decides what is taken from a
record and what is built; the others are in `selfhost/src/cache/keys.hd`. The built keys:

```text
toolchain_key = H("tc", compiler id, target ("wasm32" or "wasm64"), layout version, "xxh3-128",
                  options: lowering mode and the std sources hash);
                one for each stage that stores what it makes (below)
package key   = root: H("pkg", name), plus the traits of a non-default runtime profile;
                a dependency: H("pkg", its identity); a dependency's module check
                hashes both the root's key and its own
reads_key(F)  = H("iface-reads", toolchain_key, package key, unit path,
                  [(module path, role, api_text_hash) for each file of F], use roots hash)
iface_key(F)  = H("iface", reads_key(F), [(module path, answer) for each read of F's lowering])
check_key(m)  = H("check", toolchain_key, package key, module path, role, token_hash(m),
                  open(own unit), [(found(F), beside(F)) for each unit F that m reads],
                  [spelled(m, M) for each module M that a use of m names],
                  called(m), template text hashes, REPL library and earlier inputs)
strict_check_key(m) = H("strict-check", check_key(m),
                  [(unit path, reads(F), names hash of F's closure) for each unit F that m reads])
spelled(m, M) = [(name, deep(the part that it leads to), or that it leads to none)
                  for each name that a use of m spells of M]; named(M's unit) for a namespace,
                  and the whole closure of a namespace root
deep(p)       = H(the records of the part p, [deep(q) for each part q that they name]);
                  parts that name each other are one
called(m)     = [deep of each method of the word w, of a unit that m reaches,
                  for each word w that m writes after `.` or `::`]
found(F)      = the sum of the deep of each ambient part of a unit that F reaches
open(F)       = H("open", api_hash(F), [deep of what F's parts name in other units], found(F),
                  [beside(G) for F and each unit G it uses])
beside(F)     = unit path, rest_hash(F), [deep_hash of each unit whose function's closure
                  type a header of F names]
visible(F)    = H("visible", unit path, visible_hash(F), [visible(G) for G F uses])
named(F)      = H("named", api_hash(F), [(unit path, deep_hash) for each unit
                  whose function or binding F's interface names])
reads(F)      = H("reads", named(F), visible(F),
                  [(unit path, named(G)) for each unit G F uses; a namespace
                   root's whole closure instead])
parse_key(f)  = H("parse", toolchain_key, source_hash(f))
hdr_key(F)    = H("header", own source key, heads_hash(F), open(F),
                  [spelled(m, M) for each module m of F])
strict_hdr_key(F) = H("strict-header", own source key, deep_hash(F), heads_hash(F),
                  names hash of F's closure, reads(F))
depfiles_key  = H("depfiles", toolchain_key, identity of a source set whose files cannot change)
prog_key      = H("prog", toolchain_key, steps, goal and link settings, host contract,
                  [(module, content hash, whether its package is fetched)])
```

- **Std.** The toolchain key holds the hash of std's sources, and std uses no
  other package. So where a run has the toolchain's std (`Given.of_std`),
  `reads_key`, `iface_key`, `hdr_key` and `check_key` of its units and modules
  hold the toolchain key, the path and what the run asks of a check, and no
  answer, spelled name or called method: a run hashes a few words for each,
  whatever std's modules hold. A std that is built as a package of its own keys
  as any package.
- **A module's content hash.** `prog_key` holds, per module, a hash of
  everything in its `check` entry that linking reads: each body's TIR
  hash, the init summary, the encoded items, and the test registrations
  without their positions. The items are there because the link reads
  declarations a body edit need not touch: a profile handle trait's
  methods, a boundary type's fields.
- **Roles.** The role is `lib`, or `test` for the root package's modules
  in a test run. A source module with no `tests:` block keys as `lib` in
  a test run too, since the block is the test role's only extra input,
  so `hd check` and `hd test` share its entry. An entry module's role gets `+entry`, since its entry
  holds the entry-point findings. A module whose top level runs as its
  program's entry behavior in this run gets `+entry-behavior`: the goal
  decides it (`hd FILE` and `hd check FILE` run a script's body, a test
  run runs none), and the entry holds the init checked either way, so
  one command's entry never answers another's.
- **Token hash and positions.** `check_key` hashes the module's token
  hash (each code line from its first to its last token, plus `##`
  comment lines; plain comments, blank lines and trailing whitespace
  left out), and the entry stores positions as (code line, offset). So
  diagnostics follow an edit that shifts lines, and a comment edit costs
  the skim and one parse. A comment can still change the parse (one
  between a `##` block and its item detaches it), so a `check` hit also
  needs the `parse` entry of the file's current bytes. A module without
  one is checked with its broken items left out (`grammar.recovery.item`),
  and its `check`, `iface` and header entries are neither read nor
  stored, so a warm run reports what a clean one does. A comment or
  blank-line edit rechecks nothing.
- **Dependency closures.** `closure(m)` is m's own unit (a strongly
  connected group of modules, `docs/compiler/resolution.md` §4.8) plus every
  unit reachable from it through the module graph's dependency edges, a
  memoized fold over the unit graph. A
  role-`test` `check_key` folds the test role's closure, which adds every
  unit that test code reaches, dev dependencies included. So each key lists
  every unit whose impls its check can see. A `tests:` block's uses,
  of the same package or another, make no unit edge
  (`module.cycle.test-code`), so they never widen `closure(m)`.
- **Early cutoff at an unchanged item.** A unit's interface is split into
  parts (`selfhost/src/resolve/parts.hd`): a type, a trait, a free function
  or binding, and each method of an implementation without a trait. A part
  is hashed over all that it leads to: a function's over its parameters'
  types, a type's over its fields' types, a method's over its signature. A
  check reads the parts that its module's uses spell and that its own
  unit's interface names, and the methods whose names its module writes.
  So a new type, trait or function in `a` rechecks `a` alone, a new
  method the modules that write its name, and an edit of a type the
  modules that come to it. A path is followed through a re-export to the
  declaration. A namespace (`use pkg.a`, `use dep.markers as m`) lets a
  path name anything below it, so it spells every name, and one that is a
  package's root gives its whole closure. The names come from the module
  graph (`selfhost/src/modules/spelled.hd`), and one that is not there is
  in the key as absent, so declaring it later is a miss. A unit's header
  check reads the same way, so `hdr_key` folds the same. The units of the
  language are in every key whole.
- **Where an implementation is read.** One of a trait belongs to its
  target's part when the unit declares the target, else to the trait's:
  a check that asks whether a type has a trait came to both. One that
  belongs to neither, such as an `impl` of one unit's trait for the type
  of another in a third, is in the unit's ambient part, which every check
  that reaches the unit reads (`found`).
- **How methods are read.** The words are those of the module's text after
  `.` or `::` (`selfhost/src/syntax/skim.hd`), so a method that a check
  can call is one of them, whatever its receiver's type. The bodies of a
  template that the module writes out add theirs.
- **Precedent.** GHC's interface files hold a fingerprint per declaration
  over those it names, with a cycle of them as one, count an instance with
  the declaration that anchors it, and give the orphans one hash for all
  who import them. Scala's Zinc hashes names for members, so that adding
  one invalidates the sources that write its name. As in rustc's
  red-green marking, what gave the same fingerprint leaves its dependents
  green.
- **Cost.** A unit's parts are hashed as its interface is built, with each type
  hashed once and standing in the records by its hash, linear in
  its records and what they name. A key looks once at each name that its
  module's uses spell and each word that it writes, and at the units with
  a method of that word by blocks of 32
  (`selfhost/src/graph/found.hd`).
- **A report may name anything.** A hint offers a name close to the one
  that was written, a private one, or a trait that no use brings, so what
  a check reported depends on names that no use spells. Such a check
  (`REPORTS` in `selfhost/src/check/kept.hd`) is stored under its
  strict key (`Keys.strict`, `selfhost/src/graph/keys.hd`), which holds every name that it could read. An entry
  without sections under its `check_key` leads there. A clean check needs
  no such key: a name that it does not spell cannot make it report.
  Header checks have a strict key for the same reason, and a package's
  row keeps the strict key beside the plain one. Findings of the linter
  and the maps of names (`EntryKind::Uses`) are under the strict key
  alone.
- **Interface keys hold what the headers read.** A unit's `deep_hash`
  folds its own `api_hash` and the deep hashes of the units its
  interface mentions (§4.11.3). That set is known only after the build,
  and it misses what F's lowering read without naming: a `pub use`
  chain's middle unit, a row alias's unit, a lookup that failed. So
  `iface_key(F)` holds the lowering's recorded reads. The resolver's `World`
  (`selfhost/src/resolve/world.hd`) notes each module path asked about and
  each unit whose interface was opened. Binding F's uses reads quietly: a use's
  reads count only when a lookup during the lowering consults a name it
  binds, and are then read again, recorded. That read list is in F's
  unit row (§5.5), beside the interface, under `reads_key(F)`. On a run,
  `UnitIface(F)` reads the list, answers each read now, and takes the
  row's interface when those answers give its `iface_key(F)`. A miss
  builds F and rewrites the row.
- **A read's answer.** For a module path: its unit, whether a use may
  name it, whether it is test-only code, and, when its unit's interface
  was opened, that interface's `rest` hash. The names that a use of F
  spells of an opened unit are added, as `spelled`, and the ambient parts
  of the units that F uses, as `found`. For
  an interface that holds diagnostics, the answer has the opened
  interface's deep hash and names hash (the hash of its private-name and
  loop-name sections) instead of its `rest`, because a failed lookup
  reads those names: `private-import` and `re-export-loop` come from
  them. A unit that F's uses reach but its headers never consult, such
  as one F or a dependency imports only for bodies, is in no read. So an
  API edit there rebuilds no interface of F's, and a name removed there
  is still reported, by `HeaderCheck(F)`.
- **The use roots.** A use whose root fails (`dep.NAME` with no such
  dependency) reads nothing, so `reads_key` holds the hash of each
  module's `UseRoots`: the package root, the relative bases and the
  dependency names.
- **A REPL input keeps its closure.** Its session scope reads the
  earlier inputs outside the `World`, so its `iface_key` lists every
  other unit of its closure with its deep hash, and its
  row's read list is not consulted.
- **What a recorded read costs.** A warm `UnitIface` reads its row of
  the set's record, which a run reads once; the record is written only
  when a row changed.
- **Argument-owned impls need no extra hash.** A goal with an open trait
  argument reads impls owned only through a trait argument, from any
  unit in the asking context's closure
  ([type-checking.md (trait solver) §3.2](type-checking.md#32-owner-units)).
  Such an impl belongs to neither its target nor its trait, so it is in
  its unit's ambient part, which `found` holds. So adding one rechecks
  exactly the contexts whose closure holds its unit.
- **Coherence.** A unit's own checks report its overlaps with every
  implementation that its heads can name
  ([resolution.md §4.12.3](resolution.md#4123-coherence)),
  so they are in its `check` entries. One job compares what is left,
  the implementations in units that do not name each other. Few programs
  have one, so its row has one key, over every built interface, and keeps
  no row per trait: the units of such implementations are read again when
  any interface changes.
- **The solver memo is never persisted** and is never part of a key. It
  lives for one run (docs/compiler/type-checking.md (trait solver) §7.1). A
  goal that reads the candidate directory holds its context's
  impl universe, a run ID computed from the closure that the key
  lists.
- **Header checks (stage B)** read interfaces only, no bodies, so
  `hdr_key` names interface hashes. A tuple template's member steps come
  from its body, so the template text hash of each user tuple-template
  module is added: its API text, its template method bodies, and every
  body whose signature a caller infers. A check that read other private items would have to widen the
  key.
- **Use diagnostics.** `HeaderCheck(F)` also reports what F's uses
  report when they name nothing: `unknown-import`, `private-import`,
  `unknown-module`, `ambiguous-import`, `test-only-use` and
  `cyclic-test-dependency`: the interface build's when it ran this run
  (its second row, `made 2 U`), else a job that asks for them alone
  (`uses U`). They read every unit F's uses reach, which
  `iface_key` does not list, and F's own uses, which a body-only use
  edit changes without changing F's interface. So `hdr_key` folds the
  unit's source key and the names that its uses spell, and
  its strict key (`Keys.strict_header`) the names hash of every closure unit too. What they
  report is a second section of the unit's header row, as anchors. No
  body waits for them: a module's `ModulePrep` notes whether a use of
  the module reported an error, which is what its check asks. `re-export-loop` stays in the interface entry: it
  reads only F's own source, and is reported once per loop.
- **Template text hashes.** No interface carries a template body
  ([resolution.md §4.10](resolution.md#410-unit-interface-construction)),
  so a `check` key takes the template text hash of each user template
  module whose template the module may instantiate: every tuple
  template, and a derivation template when the module's text names
  `derive` or `Structure` and a name of its trait. A body edit outside
  the template, in a function whose signature is written, rechecks no
  other module.
- **Locations are not semantic.** `iface_key` ignores source positions,
  so a whitespace edit above a declaration keeps it. A unit's interface
  row therefore stores no absolute position: a span in it is a **token
  anchor**, a declaration's stable path, a token index and count among
  that declaration's tokens, and byte offsets inside the first and last
  token ([data-structures.md §3.7](data-structures.md#37-spans-and-files)).
  Whitespace and comments are not tokens, so an edit that keeps a
  declaration's API hash keeps every anchor into it.
- **What a key never contains:** absolute paths, the working directory,
  the `hd` binary's location, mtimes, user names, thread counts, run IDs,
  and environment variables that do not change the result. Output
  options (`--format`, `--max-errors`) are not in keys, since entries
  hold structured diagnostics and rendering happens at output.
- **What changing an input reaches.** The std sources, the target, the
  lowering mode and the entry layout version are in every `toolchain_key`, so
  changing any of them misses every entry. A change of the compiler misses
  the entries of the stage that changed and of the stages after it.
- **Hermetic by API.** A module's check receives its source and the
  interfaces its key names. It cannot reach the file system or another
  module's source, so it cannot read an input its key misses.

- **A toolchain key for each stage.** A run has three toolchain keys: `front`,
  `bodies` (what `opt` makes) and `program` (the whole compiler). An entry's
  kind says which one its key and its header hold. Each names the stage that
  made the entry and those before it, and leaves out a stage only where the
  key holds by its content all that the entry took from it. The table of the
  kinds is beside the code that makes the keys
  (`selfhost/src/driver/run.hd`).

  rustc and GHC put one version of the whole compiler in every key, and their
  users change compilers every few weeks. This compiler is edited all day, and
  after an edit of `opt` or `code` the checks of std are still those that the
  edited compiler would make. A released `hd` has its stages from one build,
  so its three keys change together. The cost there is two more hashes of a
  line for each run.
- **The toolchain.** The compiler id includes the build id, so the host
  profile table and the semantic limits (body fuel, resolution depth and
  the rest of §4.15), all compiled in, are covered without fields of
  their own. No separate hashes are needed while no flag sets a
  limit. The build id hashes the crates' sources, the
  workspace's `Cargo.toml` and `Cargo.lock`, the crate's enabled
  features, whether debug assertions run, the host target and the
  `rustc -vV` that built it, as rustc's tracked options do: two builds
  that differ in any of them never read each other's entries.
- **The semantic project configuration.** The package key
  (`selfhost/src/modules/settings.hd`) hashes the package name and
  non-default runtime-profile traits, and the host contract when package
  host providers are declared. Dependency units enter through their deep hashes.

A warm `hd check`, `hd lint`, `hd build`, `hd run`, `hd FILE` or
`hd test`'s build with no edit reads one entry: its stored package
result, or the CLI's stored report, artifact or build half (§5.5).

### 5.4 Entry Format And Atomic Publish

```text
obj/
  pack-v3/
    <32 hex>.new              a lease marker being created, before its lock
    <32 hex>.pending          zero-byte marker, exclusively leased by its writer
    <32 hex>.data             unpublished payload, written without locking its data
    <32 hex>.pack             HDCE frames, then a footer of their keys; a
                              crowded run appends to its own until it ends
    index/<1 hex>.lock        writer exclusion, separate from readable data
    index/<1 hex>.log         one of 16 index shards, by a key's top four bits:
                              a header (fold epoch, head copy, running total)
                              and appended record batches
    index/<1 hex>/            the shard's folded pages
      head                    linear hash level, split pointer, rows, fold epoch
      <16 hex>                one bucket: a page of sorted rows stamped with
                              the fold epoch that wrote it, replaced whole
      packs                   the pack table: the packs whose home is this shard
      <32 hex>.seg            a segment: changes the log spilled, by bucket
    run, run-lock, solo       run membership (each entry computed once)
    claims/<kind><key>        a claim's lock file, removed by its holder
    compilers/<32 hex>        an executable's path, and the toolchains of its
                              last two builds
    runs/<32 hex>             a run record: the location of each entry the
                              last run of one command in one directory used
    waits                     announced waits, removed by the last run to leave
    group                     when runs met, removed by the last run to leave
  clpack/<2 hex>/<32 hex>      private native code, with the existing owner checks
  gc                          the collection lock and the last collection's time and cap
```

The images of the stages `hd` runs, by content, and the Node host that starts
them are native code, so they are in `native/stages/`, beside `obj`: outside
the cap, and removed by `hd clean --cache`. An image that nothing has used for
five days goes when a command makes one (`crates/hd_command/DESIGN.md` §7.6).
`native/node/` has a directory for each version of the JavaScript host, by the hash of its
files (`selfhost/src/unified/node_host.hd`): those files, which one rename makes appear, and
in `code/` V8's code of them (`host/start.ts`), a private file for each module that Node starts
and version or flags of V8, which checks these again. A run that writes such a file removes the
versions of the host that nothing used for 30 days. A program that still runs writes what it
needs of its version again.

- **Logical framing is unchanged.** Each range in a data pack is one complete
  HDCE frame: the same 64-byte header, 16-byte section rows, length-prefixed
  payloads and checksum as before. The disk store checks the checksum once, as it
  reads a frame (`is_whole`), and the driver still checks kind, key,
  toolchain and layout; packs did not change `LAYOUT_VERSION`. Pack IDs and offsets are
  storage addresses, never semantic cache keys. The storage namespace
  (`pack-v3`) versions the container independently.
- **The store is an hd program.** `selfhost/src/cache/` decides every
  read, write, claim, merge and collection. The threads of a command share one (`selfhost/src/unified/cache.hd`), whose index
  the first thread keeps (`clerk.hd`): it says where each entry lies, and the thread
  that asked reads the entry's bytes itself, at their offset in a file they all hold
  open (`chunk.hd`), as LLVM's ThinLTO cache gives each backend thread its own buffer.
  So large entries aren't read one after another. A command that only looks
  something up starts no thread. When a build misses its linked program, the clerk
  reads ahead, on a thread of its own, what the last run's record names. Rust keeps only what makes a file safe to
  run: the private native code (`LooseStore` in `crates/hd_host/src/code_store.rs`)
  and the lock that unlocks before it closes (`LockFile`).
- **One pending batch, one pack.** `Store` retains a command's
  writes in memory, and its reads see those waiting entries. A key written
  again before the batch is sent keeps its first place and takes the new
  bytes, so a batch writes each key once. After reporting, or when 16 MiB
  wait (`WAITING_BYTES`), it writes the pending batch. The bytes of a batch that is on disk are then
  forgotten, since a read finds them in the pack: a cold check of the
  compiler's own sources puts 106 MB, all of which it held at its peak
  before. RocksDB's `write_buffer_size` bounds its memtable for the same
  reason. A batch is one data pack. Explicit
  publishes can create more than one pack in a command, except beside other
  runs (next item). A same-key update replaces that key's index location;
  keys are not assumed insert-only.
- **A large entry has its own pack.** An entry of 1 MiB or more gets a pack
  of its own, whose ID ends in `a10e`. Those are the entries of a whole
  program or source set, which each edit writes again. In one pack with a
  build's other entries, the replaced ones were dead bytes that only a
  collection removed, since no merge takes a pack over 8 MiB. Now the run
  that replaces such an entry removes its pack as it settles, and no merge
  copies one. RocksDB does the same: BlobDB keeps values over
  `min_blob_size` in blob files, and drops a file that is all garbage. A run
  that dies first leaves the pack to the collection. Cost: one lease, one
  rename and one commit per large entry, one page read per `depfiles` row
  written, and one `stat` and unlink per entry replaced.
- **A program is kept in parts.** Each build stores the program that it wrote
  and the state that the next one patches, and an edit changes little of
  either. So a `link` or `linked` entry of 4 KiB or more is cut where its
  bytes say so, every 12 KiB on average and 32 KiB at most
  (`selfhost/src/cache/parts.hd`). Each part is a `link` entry whose key is
  made from its bytes and the name of the command's run record, so a command
  keeps equal parts once and lets go of none that another command needs. The entry itself keeps
  its header, its length and sum, and the keys of its parts. A lost or damaged
  part makes the whole a miss, and the next build puts it again. Five edits of
  one number in the arena program added 7.3 MB and add 0.6 MB. restic and Borg
  cut files by content too. Cost: one pass over a program's bytes as it is
  put, one index lookup per part, and, as it is read, one hash of the whole and
  one file read for each run of parts that lie side by side.
- **The functions of a module are compressed.** All sections of a `check`
  entry but its items are packed with LZ4 as they are put, in blocks of 32 KiB,
  the first of 4, 4, 8 and 16 KiB, so a reader of one body unpacks the blocks
  that it lies in and no more. A block stays plain unless that saves a third,
  and so does a section that gets no shorter. This halves the kind that takes
  most room. What every edit reads of the whole program stays plain: packing
  the items and the `owned` entries too takes another 8 MB of 42 away and
  makes an edit 5 ms of 100 slower. The short entries of `unit` would save 2%
  for 1% of a clean build. RocksDB and Turbopack compress by the block for the
  same reason. Cost: about 15 ms of processor time in a clean build of the
  arena program, over all threads.
- **One pack per crowded run.** Beside other runs a store publishes each
  claimed entry as it is put, so packs per batch would leave a pack per
  entry. Instead a
  crowded run keeps one leased pack open and appends each publication's
  frames to it, as Bitcask appends to its one active file. Each
  publication writes its frames past the pack's end, then commits its
  rows; the first also renames the pack into place and tracks it. A
  reader whose row ends past the length it opened re-reads the length.
  The run ends the pack at settlement: it writes the footer, records the
  final length and drops the lease. GC and merges skip a leased pack, so
  appends never race a copy. Cost: one lease per run, and per
  publication the frames, one seek and the shards' commits.
- **Lease, then publish, shard by shard.** Each new pack has its
  own lease marker. Create a zero-byte `<id>.new` marker, lock it and
  rename it `.pending` before creating the separate `<id>.data` payload.
  A free or absent marker proves its writer ended. Write the frame bytes
  and footer without locking the payload. The index is 16 shards by a
  key's top four bits. Each has a readable `index/<x>.log`, writer exclusion
  on the separate `index/<x>.lock`, and folded pages under `index/<x>/`.
  The pack's ID carries its home shard, that of its first key, in its top
  four bits, then its creation time in Unix milliseconds (44 bits), then
  80 random bits, as UUIDv7 and ULID do. Commit
  the home shard first: under its lock, grow its total by the pack's bytes,
  rename `.data` to `.pack`, then append one framed record batch. Commit
  the other shards in order, one lock and one append at a time. Release,
  close and remove the marker after the last commit. Readers can read any
  visible pack while its writer continues indexing other shards. GC keeps
  a leased pack whole: it cannot delete or compact its unindexed frames.
  Free orphan markers and payloads are reclaimed; a crash before locking a
  `.new` marker uses the existing age guard. No `fsync` is needed for
  derived data: a crash can lose an entry; invalid framing is a miss.
  Namespace `pack-v3` isolates this protocol from version 2, which locked
  readable logs and payloads. Windows enforces those locks against readers;
  Unix treats them as advisory. Each changed shard opens one additional
  zero-byte lock file, and each published pack opens one additional marker.
  Unchanged readers add no work. Older namespaces' entries are misses,
  and GC leaves their directories alone: the build ID in every key makes
  them unreadable, and `hd clean --cache` removes them.
- **Run records: a warm run reads no page for what it read last time.**
  A warm run's keys are content hashes, spread over every bucket, so it
  read about one page file per bucket, and the buckets grow with every
  entry the cache holds, other toolchains' too: on md-reader a warm dev
  edit read 1,256 to 1,672 pages and took 140 ms longer on a cache of
  several hd builds than on one of a single build. A command names its
  run (`Settings::record`; the CLI hashes the working directory,
  the command line and the executable), and the store keeps, under
  `runs/`, each key that run read or published with its location, as
  rustc's on-disk query cache keeps each result's position in one index
  and ninja loads its deps log once. The next run with that name reads
  the record once and looks each key up there first, with no shard lock
  and no page; the index answers only the keys the record lacks, the
  changed units. A location stays valid while its pack lives, since
  packs are immutable and rows never move into an existing pack; a pack
  gone is a miss of the record. A key another run wrote again lies
  elsewhere, and the record still reads the old bytes, so it holds only
  the kinds whose bytes their key fixes or whose reader checks them
  against its own inputs (`Kind.recorded` in `key.hd`, which lists why for
  each), where a stale location costs a recompute. The record is written
  at settlement only when its set changed: one row of 58 bytes per key
  the run used. A run that finds its answer in an entry above, as an
  unchanged build finds its program, reads none of those below, and the
  next edit needs them. So an unused row goes only when the run wrote an
  entry of its kind. Its bytes count in the cap: the write moves the running
  total of the shard its name falls in, and a collection's walk counts
  the file and evicts rows to what the records leave. A run marks its
  record used, as it marks a pack, and a collection removes records no
  run used for a week. The host has the record too: a warm build finds
  and reads some 78,000 entries by itself, on every thread at once and
  without the stage, whose one job at a time they waited for before, and
  tells the stage at the end which rows it used.
- **Logs and folds.** A batch is framed: its op count and a
  checksum of its 59-byte ops (set a row, remove a row, track or untrack a
  pack, name a segment). A torn or failing batch ends the log; readers
  skip it and the next writer cuts it. Ops are absolute, so replaying ones a fold already
  applied changes nothing. Once a shard's records pass 4,096 bytes (about
  one page), the writer that crosses it spills or folds them under the
  lock (next item). A fold applies the segments and the records to the
  pages with the split and merge below, writes the changed pages, table and head
  stamped with the next epoch, writes a header naming that epoch and head,
  then shortens the log, so a log never shows an old epoch without the
  records its fold applied, and last removes the segments.
  A collection folds every log. A reader reads a shard's log once, header
  and all, instead of a head; a change in it or its segments wins over a
  page no later fold wrote, and a page a later fold wrote already holds the
  change. A page newer than the reader's log, or gone, that lacks the key
  is checked as a seqlock reader checks: the log is read again, and an
  unchanged epoch means the fold is still writing, so the log's answer
  stands; a changed one means a fold committed, and the read starts over.
  A torn header is rebuilt by the next writer from the head file, with the
  total unknown.
- **Segments: a fold waits until it pays.** A fold rewrites a whole
  page per bucket a change falls in, and changes are content hashes, so
  once a shard has more buckets than a log has changes, a fold wrote about
  one 4 KiB page file per changed row, where a cold publication fills a
  page per 35 rows. md-reader's warm build after a declaration edit
  publishes 2,024 new unit keys, and its publish phase grew from 124 to
  287 ms over 10 builds. So a fold waits until the shard's pending rows
  reach 35 per bucket, 35 to 70 by shard so shards that grow together fold
  in different commands. Until then a full log spills: its changes become
  a segment, an immutable file of ops grouped by `2^l` buckets of their
  key's low bits, about 35 per bucket, behind a directory of each
  bucket's first and end op and their checksum. The newest segments up to
  twice the spill merge into it first, so each segment is over twice the
  next, at most `log2` of the rows segments, and a row is copied once per
  size it climbs: the logarithmic method of Bentley and Saxe, LSM tiering.
  The pack tracking goes to the table, and the log is replaced by one
  naming the segments, at the same epoch; merged segments go after it. A
  reader looks a key up in the log's records, then the segments newest
  first, one directory entry and one bucket each, read once per command,
  then the page. A segment gone means a spill or fold replaced the log
  since: the reader reads the log again, as for a vanished pack. A segment
  that fails its checksum is a miss, never an older location; a fold loses
  its rows, as a corrupt page's. Segments are written and named under the
  shard's lock, so a collection removes the segment files its walk found
  and no log names, a crash's. Cost: a fold writes at most one page per 35
  changed rows at any index size, the segments add `log2` copies of each
  59-byte row, and a reader up to `log2` bucket reads per key. An older
  hd's writer cuts a log at its first segment record, as at any foreign
  batch, losing those rows; entries are never shared across builds.
- **The paged index** is a linear hash table. Bucket `b` holds the
  rows whose key's low `i` bits are `b`, or low `i + 1` bits once `b` is
  below the split pointer `s`; there are `2^i + s` buckets. A row added
  past 35 rows per bucket on average splits bucket `s` into `s` and
  `s + 2^i`; eviction merges the last bucket back under half that, and an
  index with no rows has no files. Each bucket is one page file of 70 row
  slots (4,092 bytes), whole pages when a bucket overflows.
- **A split stays readable.** It writes the old bucket with its moved rows
  still in it and the new bucket, then the head, then the old bucket
  without them. A reader or a crash at any point finds every row in the
  bucket the stored head names; a writer drops rows a page holds for
  another bucket. A merge writes the merged bucket, then the head, then
  removes the last page.
- **A lock ends at its unlock, not its close.** Every file this
  crate locks is a `LockFile`, whose drop unlocks before it closes; std's
  file lock methods are disallowed elsewhere (`clippy.toml`). A lock
  belongs to the open file, and a child any thread spawns shares that
  file from its fork to its exec, so a lock released by its close alone
  stays held for that moment: a peer's try-lock fails, and a free claim
  or lease looks live.
- **Readers take no publication or lease lock.** A command reads each
  shard's log once and each page it needs once, and reads only the addressed frame
  ranges. A process-local mutex protects those pages and cached file
  cursors; it is not shared with other processes. Every store in a
  process shares one window of open pack and segment files, read at
  positions, so two stores reading one pack hold one handle. The window
  holds at most a quarter of the process's open-file limit (64 when the
  limit is unknown) and closes the least recently used file to open
  another, as git's pack window does (`close_one_pack`). A REPL holds a
  store for its session and one for Tab's completion, so a window per
  store could run out of macOS's default 256 descriptors. A concurrent replacement or eviction leaves an older
  reader whole frame bytes or a miss, never a partial publication. A merge
  or GC deletes a pack only after committing an index that no longer names
  it, so a pack a reader's pages name but it cannot find means another
  process committed since: the reader reads the head and its pages again,
  once per vanished pack, as git rescans its packs when one disappears.
- **Gone includes delete pending.** On Windows a file removed
  while another handle holds it stays *delete pending* until the last
  handle closes: its name stays, and opening, querying, removing or
  renaming onto it fails with `ERROR_ACCESS_DENIED` (`PermissionDenied`).
  A reader holds the packs it read until its command ends, and a segment
  while its view of the log names it (a store kept across commands, as a
  REPL's, holds no segment a spill or merge replaced), so another
  reader whose older log names one a merge removed meets that state, not
  `NotFound`. Readers and merges treat both as gone
  (`FileError.gone`): they read the log again, or skip the source. No
  removal waits for every reader instead: a language server holds its
  store for hours, and RocksDB's deferral (a file is obsolete once no
  `Version` refers to it, `Version::~Version`) counts references in one
  process only. Packs and segments get fresh names, so none is created
  at a pending name. A rename onto a page, head or table name, whose
  readers hold it for one read, retries while it is in use with git's
  waits (0, 1, 10, 20, 40 ms; `retry_ask_yes_no`, `compat/mingw.c`), as
  SQLite's `winDelete` retries a delete a scanner blocks. Cost: nothing
  until a file is pending, then one log read, as for a removed file.
  Tests give a root these semantics on any host
  (`windows` of `cache/testing.hd`).
  A pack, once renamed into place, is removed only by GC under the lock,
  also when the commit that follows fails.
- **Each entry computed once.** A claimed entry is published as soon as
  it is put (`selfhost/src/cache/run.hd`). Every store takes a shared lock
  on the `pack-v3/run` regular file at its first read. The `run-lock` file
  serializes joining and probing membership, for a constant number of lock
  calls only. A probe explicitly releases its own shared lock, tries an
  exclusive lock, releases it if granted, and restores its shared lock.
  This uses neither directory locking nor lock conversion: Windows stacks
  overlapping locks on one handle. The gate keeps another join or probe
  out of that temporary membership gap. A successful probe runs alone
  and claims nothing, since a claim costs a file: it notes the miss in
  memory, and its first such probe takes the `solo` regular file's lock
  exclusively, inside the gate. A run whose probe finds another
  member waits for `solo` before its first claim; it holds no claim, so
  the wait closes no cycle. The lone run probes again at its next miss
  and at the put of a noted miss. Finding the other run, it claims each
  noted miss not yet published, a put one as computed so that it is
  published at once, and lets `solo` go. The joiner then waits on those
  claims as on any other, so no entry a lone run computes is computed
  twice, and a joiner waits at most one entry's computation per lone
  run. A lone run whose noted misses are all published or abandoned
  lets `solo` go at once, and takes it again at its next lone miss: a
  parent that publishes its build before it starts a child never makes
  the child wait. Cost alone: one `solo` lock per batch of lone misses,
  one probe per miss and per put of a miss, no claim file; the claims
  are made once, and only when another run joins.
- **No wait outlasts its deadline.** A lone run blocked on the
  run that joined it, as `hd test` is on the test child it starts, never
  misses again, so it never claims or lets `solo` go; a claim holder
  blocked on its waiter never publishes. So every cross-process wait of
  the claim protocol, for `solo` and for a claim, polls its lock with
  SQLite's busy-handler sleeps (1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50,
  then 100 ms; `sqliteDefaultBusyCallback`) for at most 1 s. A holder
  that keeps its lock that long shows no progress: the waiter goes on,
  computes the entry itself (a bounded duplicate, never a hang), and
  appends a line to `pack-v3/stalls`, which starts over past 64 KiB.
  A store that stalled waits for no run again, so a run waits out at most
  one deadline. A duplicate writes the same content-addressed entry, so it
  changes cost, never correctness, and breaks the holder/waiter cycle.
  Price: waiting longer than computing the entry only pays
  when the holder is about to finish, so the deadline is the largest
  entry's time with headroom for a loaded machine. 1 s is 19 polls; a
  free lock is seen within 100 ms of release.
  Beside other runs, a miss of
  `parse`, `iface`, `check` or `graph` locks
  `claims/<kind><key>`. A holder removes the file as it lets the claim
  go, as Nix's `PathLocks` do (`deleteLockFile`): it unlinks the file,
  writes one byte to it, then unlocks. A waiter that locks a file holding
  a byte opened it before the unlink, so it reads the index again, and
  opens the name anew at most three times before it computes without a
  claim. So a claim file lives only while its entry is computed.
  - If the lock is free, the store reads the key's shard again: its
    snapshot may predate another run's publication. If the entry is still
    missing, the run computes it. At its put, the store publishes it
    with everything put before it, in order (an interface before its read
    list), and the claim goes. A claim is held only while its entry is
    computed.
  - If another run holds it, this run polls the lock within its deadline,
    reads the index again and hits. If the holder died (the system
    releases its lock) or published nothing, it computes under the claim
    it now holds; past the deadline it computes without one.
  - A computation that produces no cacheable entry calls
    `CacheStore::abandon` before another query. A `parse` entry certifies a
    clean parse, so a rejected source releases its claim without writing
    that marker. The disk store removes only the addressed unfinished
    claim, O(log claims); a completed put stays claimed until its
    publication. Overlay and counting stores forward the call;
    a single-flight run cancels only its own flight and wakes its waiters.
  - A contended reader announces its wait before checking its own
    completed claims. A concurrent completion therefore either sees the
    announcement and publishes, or is found by the reader's flush check.
    That check's request to publish and read again belongs to the reader's
    thread: another worker's put cannot take it, or the reader
    would take its miss as its own and compute beside the holder.
    The store records the wait-file length before acquiring its first
    claim. Any later announcement keeps publication eager until this
    store ends: publishing an unrelated entry cannot consume the interest
    of a reader waiting for an unfinished entry. Historical announcements
    do not force a later command to publish eagerly.
    This follows the lost-wakeup discipline of
    [Linux futex compare-and-block](https://man7.org/linux/man-pages/man2/futex.2.html),
    using portable file locks and durable interest instead of shared memory.
    Cost: one wait-file open and length read before the first claimed
    miss; ordinary hits and solitary runs add no work. A contended wait
    appends one byte before its flush check. After contention, each put
    may publish its current batch until the command ends.
  - A store that finds other runs beside it after running alone publishes
    what it put while alone at its next put or miss.
  - Runs of different programs wait only for keys both miss, such as
    std's: keys are content hashes.
  - `depfiles` is not claimed. A run writes its source records and
    answers as it ends, so a claim would make other programs wait
    for that whole command. A set's unit rows (interfaces and header
    findings) are claimed by content instead: `UnitGraph` claims
    one empty `graph` key per set it builds units of, over those units'
    paths and source hashes, its dependency sets' and its record's key
    (`Run.claim` of `selfhost/src/graph/run.hd`). The holder publishes the set's unit record at the
    set's last unit task, then puts the key, in the record's shard, so a
    waiter that finds the key reads the record. Runs that build other
    content of a set do not wait for each other. A holder keeps the claim
    for the set's whole unit phase, so a phase longer than the deadline
    (a package of many units) is computed beside it, a logged stall. Native std lexical facts come directly from
    its build manifest, without a separate std-skims cache record. Browser
    std uses the ordinary stamped source-set record.
- **The last run to leave cleans up.** The first run to find another
  beside it creates `group` holding the time, under the `run-lock` gate.
  A store that ends releases its shared `run` lock and, under the gate,
  tries `run` exclusively. Granted, it is the last run: it removes
  `waits`, the empty `claims` directory and `group`. It then merges the
  group's small unleased packs, those whose ID time is no earlier than
  `group`'s, into one, as `git repack` consolidates a burst of small
  packs, so a crowded burst leaves the packs of one run. Cost: one gate
  lock and one try-lock per store; for the last run, the pack tables and
  the copy of the group's packs, whose size the burst bounds.
- **Why claims cannot deadlock.** A claim is held from a miss to the put of
  the same entry. Every place the front half misses a claimed kind, and what
  it reads while it holds the claim (`selfhost/src/front/coordinator.hd`):
  - `parses` (`parse`): it parses one module's text and reads no entry.
  - The start of the loop (`graph`, each built set's unit rows): it claims its
    sets in key order before it adds any task, so it holds only sets
    earlier in that order while it waits: two-phase locking in one global
    order, which closes no cycle among sets. The holder keeps each claim
    to its set's last `UnitIface` or `HeaderCheck`. While it does, it
    waits only for `parse`, `check` and package `graph` claims. Their
    holders are past their own `UnitGraph`, or parse, so none waits for
    a set. The two themselves claim nothing.
  - `check_module` (`check`): `check_key` needs every dependency in
    memory. Its `parse` and `lint` reads come before the `check` miss.
    The lookups, the bodies and the put are one job of the front stage.
    REPL input tasks depend on earlier inputs and the library's complete
    check. Bodies within a module fork and join on the pool, and a join
    lets its worker run another task, such as another module's
    `check_module`, while this one is suspended under it.

  Each of these misses returns a guard that
  abandons the claim when it drops, so a computation that stops before
  its put, on an internal stop or a key it no longer puts, ends its claim
  on that return. A command's store that publishes
  after a contested miss reads the key again; when that read hits, the
  entry another run published meanwhile stands, no put follows, and the
  store ends the first read's claim there. The package graph's claim passes to its part
  tasks, and the last part ends it, with or without the put.
  `Store::abandon` keeps the claim of an entry that is put and
  waits for publication.

  So a holder waits for no claim, except a set's unit-row holder, as
  above. Every wait follows a
  dependency edge, and no wait forms a cycle; no order of process IDs is
  needed. A cycle through something outside the cache, such as a parent
  that waits for the child process it started, is what the wait deadline
  ends. A store never waits for a claim it holds itself, and a store's
  threads never wait for each other. The driver runs each task at a depth,
  which a claim records.
  A task the pool runs inside another's join, while that suspended task
  holds a claim of a smaller depth, does not wait for another run's claim:
  it computes the entry, which another run may compute too. Waiting
  there could close a cycle, since the suspended task resumes only after
  this one returns. Before a thread waits, a debug build checks that the
  only unfinished claim of its own depth or deeper is a `graph` key, a
  package's or a set's unit rows'; a
  release build lets any other such claim go.
- **Cost per run.** A run that reads `k` keys reads at most `k` shard
  logs (a 112-byte header and at most about 4 KiB of records each), at
  most `k` pages, and per key one bucket of each segment, `log2` of the
  shard's rows at most; one that writes `j` entries or marks `j` hits
  appends one batch to each shard they fall in, 59 bytes per change, and
  spills or folds a log that passes 4,096 bytes, at most one page per 35
  changes and `log2` copies of each; a warm run whose hits are all fresh
  writes nothing. Only the logarithms depend on the number of entries.
- **Encodings and limits.** Pages and the pack table share a 32-byte
  little-endian header: magic (`HDPAGE02`, `HDPKTB01`), row count (`u32`),
  the page's fold epoch or the table's zero flags (`u32`) and the 128-bit
  `StableHasher("cache-storage-index-v1", rows)` checksum. Sorted unique
  58-byte page rows hold kind (`u16`), key (`u128`), pack ID (`u128`),
  offset, length and last-use Unix seconds (three `u64`s); table rows hold
  pack ID and length. The 64-byte head is magic `HDHEAD01`, level (`u32`),
  zero flags, split pointer and row count (`u64`s), a 128-bit
  fold epoch and a checksum of the rest. A pack's footer holds 34-byte rows
  (kind, key, offset, length), then the row count, their checksum and magic
  `HDFOOT01`; readers never read it. Every file is limited to 64 MiB before
  allocation; every row's kind, ordering, arithmetic and checksum are
  checked. A frame read is limited to 64 MiB and to the opened pack's
  bounds; compaction streams payload ranges instead of collecting a whole
  pack in memory. An entry over the limit is left out of its
  batch, a miss for its next reader; the rest of the batch is kept. A
  caller whose value can be larger stores it in parts, each its own entry
  under a key made from its bytes, and one entry that lists them
  (`selfhost/src/unified/test_modules.hd`): the build of a large package's tests.
- **Crash recovery and GC races.** The collection walks with no lock,
  then deletes a pending file only when it can take its lock. A lease is
  locked before it is named `.pending`; a `.new` file an hour old is a
  crash between creating and locking one. A live lease is retained; process death releases it,
  so no age heuristic delays orphan recovery. A corrupt page or head reads
  as misses and is replaced under the writer lock on the next write/GC (a
  corrupt head starts an empty index); active leases remain protected.
  Missing or truncated packs/ranges are misses. Recognized stale temporary
  files, and pages past the last bucket, are removed under their shard's
  lock because their writer also held it. A pack the walk found and no
  row names is removed only when no run holds its lock and no key of its
  footer has a row naming it, checked shard by shard; rows never move
  into an existing pack, so a key once found elsewhere stays elsewhere.
  Foreign filenames and symbolic links stay.
- **Write failures** warn once and disable further puts for that command;
  the build still succeeds. If GC cannot write, it reports the physical
  bytes it could not remove rather than pretending the packed cache is
  empty. Deduplication of compilation across processes is not coordinated.
- **Private native code is separate.** Clpack keeps its loose paths, owner,
  regular-file identity, single-link and mode-0600 checks. The new data
  index cannot name a Clpack entry. GC deletes any other loose record
  once `pack-v3` exists; a binary racing that cleanup sees a miss.

Portable-Wasm execution caches machine code function by function, one
`clpack` per program. Separately, release builds for `native` publish reusable
`.native` native artifacts outside this cache, with compatibility and source
keys. Their loader confines unsafe deserialization to the native-artifact
boundary; it maps the open file without translating Wasm. See
[compile caches](engines-and-test-runner.md#182-compile-caches).

### 5.5 The Stat Manifest And Change Detection

A warm run reads no source file it does not check, and hashes none.
It works as follows.

- **What the files hold.** A source set lists each file with the hash of
  its bytes (`SourceEntry::stamp`). For the files on a disk the program
  `hd` finds the hashes as it loads the packages
  (`selfhost/src/command/contents.hd`), so the one command that compiles
  asks nothing of the disk but the files that changed. For each directory
  that it listed it keeps a table: one entry of the store that holds per
  file its change stamp and the hash of its bytes. A file whose stamp the
  table has is not read. The change stamp (`selfhost/src/disk/stamp.hd`)
  hashes the file's size, modification and change times, inode and device,
  which the listing asks for anyway. Any write moves the change time, which
  no tool can set back, so an edit that keeps the size and restores the
  modification time is seen; an editor's save by rename and a
  `git checkout` bring a new inode. The racy-clean rule: a file whose times
  are not 2 s (above the 2 s FAT granularity and the kernel's coarse-clock
  lag) before the time the load began gets no stamp, so it is read and gets
  no row, as git compares its racily clean entries again. A write after that
  time lands in a later timestamp tick than any trusted time. The time is
  the host clock, not a file-system stamp: `hd check` writes nothing into
  the package (`build/` stays absent), and on a local file system the kernel
  stamps files from that clock. A network file system whose server clock
  lags the client's by more than that on a coarse timestamp could trust a
  racy file; a host that gives no change time has no stamps. Cost: one table
  read per directory and one lookup per file; a read per racy or changed
  file. A table is written again only when it lacked a row or a file is
  gone, after the command has printed. The driver compares the hash of each
  file that it reads with the listed one: a file that was saved in between
  stops the run, and nothing is kept of it. An in-memory set
  (`MemorySources`) hashes a file when it is added.
- **The last-run record.** Per source set with an identity
  (`SourceSet::identity`: the disk set's real directory path, a
  single-file program's real file path, one name for every standard
  input, `MemorySources::named`), one `depfiles` entry keyed by
  `depfiles_key(toolchain, "src:" + identity)` holds, per stamped file,
  its path, stamp and skim, which `selfhost/src/modules/skims.hd`
  reads and writes: the hashes the keys read (source, API
  text, template text, tokens, docs), the length, the code lines, which no
  stage is given of a set without a record, the
  written `use` paths, the flags the driver otherwise scans the text for
  (`tests:` block, `main`, a host marker, `derive`, a fence), the
  newlines of a text that may register a test case. A module whose
  listed stamp is the recorded one takes its skim from the record, so
  every key (`reads_key`, `check_key`, `hdr_key`, the unit deep
  hashes) is computed without its text. The unit and module keys are
  recomputed from the skims each run, as hashes of hashes; they are not
  stored. A run writes the record again only when it skimmed a stamped
  file the record lacked or a recorded file is no longer listed, from
  this run's skims and the old rows; a partial listing (a test program's
  `retain`, `SourceSet::partial`) keeps the rows of the files it does
  not list. Dependencies' sets are disk sets of their own, so a fetched
  dependency has a record the same way. Native std reads precomputed
  skims from its build manifest; browser std uses a stamped source-set
  record under its bundle identity.
- **Module rows** (`selfhost/src/graph/rows.hd`). Per source set
  with an identity and per check run kind (`hd check`, `hd check
  --tests`, each under the root package's key), one `depfiles` entry
  holds per module: its last check key, the hash of the text it checked,
  and the `check` entry's diagnostics, meta, entry points, init
  summary, `dbg` references and generic edges, sorted by path. A module
  whose key and text hash match its row takes the row: no `check` entry
  is read, and no `parse` entry, since a row is made only from a stored
  entry, whose text parsed. Only a check run makes rows: it collects no program, and what an entry point
  needs is in the row, so it reads no whole entry. An evicted entry is an
  ordinary miss. A caller that asks for diagnostics only (`hd check`,
  a run without `F_WANTS_POSITIONS`) keeps no whole entry in memory for a freshly
  checked module that gets a row; the default also keeps it for positions. As rustc keeps a fingerprint per node of the previous dep graph
  (`SerializedDepGraph`) and loads a node's result from the on-disk cache
  only when asked (`OnDiskCache::try_load_query_value`), but without
  rustc's end-of-session promotion of every green result
  (`exec_cache_promotions`): the entries stay in the store, named by key.
  A build takes no rows; it reads every entry it collects. The record is
  written again only when a row was made that it lacked, or a file it
  holds is gone; a module not checked keeps its row; a partial listing
  keeps the rows of the files it does not list.
- **Unit rows** (the same file, its `INTERFACE` and `HEADER` rows). Beside the module
  rows, under their own kind, one `depfiles` entry holds per unit, by
  its path: its `reads_key`, its interface key, the read list and the
  interface's sections, then its last header key and the header
  findings. Every set has these rows, the only store of both: a set with
  no identity (a REPL session outside a package, a test's or a fixture's
  memory set) keeps them under its package's name, and each row checks
  its own keys. A REPL input's listing is partial: it lists the
  session up to that input, so the later inputs' rows stay. A unit whose `reads_key` matches and whose read
  answers give the row's interface key takes its interface from the row;
  a header check whose key matches takes the findings. So a warm run
  reads no entry for an unchanged unit. The keys hash each unit's closure through a digest folded once
  per unit (`Keys` of `selfhost/src/graph/keys.hd`), not its closure's units
  one by one. An entry is the index of its rows, which hd reads and writes
  (`selfhost/src/graph/rows.hd`).
- **Parts.** The bytes of the rows and of the skims are in entries beside the
  record's own, its parts, so a run writes what it made and not the rest
  (`selfhost/src/modules/parts.hd`). The index names each part by its slot and
  by a hash that the part starts with. When another run has put its own part
  in that slot, the rows that were there are made again. The driver keeps the
  bytes of the rows and never moves them through the stage.
- **Texts on demand.** Module texts are read on first use (`selfhost/src/unified/later.hd`), once a run: by a check that misses its
  entry, a parse whose `parse` entry misses, a module that may opt in to a user
  derivation template, a file whose skim holds a fence (`hd test`'s doc tests),
  and a diagnostic's position.
- **New and deleted files.** The listing finds them: a new path has no
  row and is read; a deleted one is not listed, and its row is dropped.
  A renamed unit is new paths. Directory modification times would
  spare the listing of an unchanged directory, but not the `stat` of
  each file that an edit needs, so the listing stays.
- **Kept answers** (`hd_command::asked`). What a job makes of a program is
  a function of the program and of the job's own settings, so the job keeps
  its answer in one `depfiles` entry whose key (`disk::Program::key`) is the
  hash of all of them: the toolchain and the target, the entry, each file of
  the root package with its hash, and the hash of everything else that the
  program `hd` loaded (the manifests, the dependencies and what their files
  hold), which `contents.hd` makes in one step for each program. A later run
  with the same key answers at once, with no record decode and no per-module
  lookup. `hd check` and `hd lint` keep their whole report, source allows,
  rendered doc links and doc tests included; `hd check --tests` keeps the
  library's report by itself too, under the key that `hd check` has, so an
  edit of a test does not check the library again. `hd build` and `hd run`
  keep the module of a build that reported nothing, under one key: the
  instruction sets are those the build uses, so spelling out the engine's
  own changes nothing. A run that does not panic resolves nothing. A
  single-file program (`hd FILE`, `hd check FILE`, `hd test FILE`) and
  standard input take the same path: the key holds the FILE as the command
  line wrote it, since a report names it. `hd test` keeps only its build
  half: each test program's module, its selected cases, the source parts of
  its `--affected` fingerprint and the build's warnings. Its outcomes are
  never kept, since they depend on capabilities, not only on the sources.
  The files that documentation includes are known only once a run has found
  them, so the answer names them (path, real path, hash), and a run that
  takes it reads each again, as a build tool does with a depfile. Nothing is
  kept of a run with an internal error, which may come from a damaged entry
  and not from the sources.
- **Fingerprints** of `hd test --affected` hold content hashes, never
  stamps: a source file's from the build's skims, any other package file's from
  `build/test-records/stamps` (path, stamp, content hash), read again
  only when its stamp moved.

Per-run cost, n files of which k changed: one listing per source
directory and one `stat` per file (metadata only; git's status does the
same, and nothing short of a file-system watcher sees an edit with
less); one read of the record, O(n) skim bytes; O(n) key hashing over
skims; in a check run, one read of the module rows, O(n) row bytes, and
a binary search per module, with no `check` or `parse` entry read for a
module whose row matches; the reads, skims and record rewrite of the k
changed files (the rewrites are O(n) bytes, on a run that changed
something); plus whatever those k changes make the checker redo. Still
O(n) beyond the record reads: the unit interfaces each key's deep
hashes come from. A no-change run reads no source
file and writes nothing; an `hd check` run makes one cache lookup per
directory of packages (its table) and one more (its report), hashes each
listed path and content hash once, and
reads the files its replayed diagnostics are located in.

### 5.7 Eviction And The Size Cap

The disk store removes idle entries even below the size cap. It caps
`obj/` at 10 GiB by default, evicting
least-recently-used entries (`cli.cache.obj.cap`, `cli.cache.obj.evict`).

- **Entry recency.** A packed entry's last-use timestamp is refreshed when
  over an hour old and merged at publication/settlement into its page, at
  most one page write per marked entry per hour. Compaction preserves every surviving entry's
  age. The collection orders live
  entries by age, ties by kind and key, down to 90% when the live set exceeds
  its available cap. Dead records/orphan bytes alone do not evict a live set
  that already fits. A command's own eviction (below) orders whole packs
  by file mtime instead.
- **Age before size.** A collection drops ordinary entries only as a
  group for age. Any use in the last 30 days keeps the toolchain's whole
  group eligible for reuse.
  Size eviction still applies to the survivors. After age eviction the
  fold resets each shard to the bucket count a fresh index would need
  at its normal load, at least one bucket. This avoids paying for a
  retired toolchain's empty buckets on later lookups.
- **Finding idle toolchains.** A command requests collection when the
  last collection is over seven days old, or before the first collection
  when the index directory is over 30 days old. This takes at most two
  metadata lookups. Like Cargo's shared-storage collector, hd keeps a
  group alive while any member is recent. Cargo tracks owners in its
  database. To avoid a second index, hd pays more at collection time.
  If any row is old, it sorts rows by pack and offset and reads each
  frame's fixed header for the toolchain ID. An inconsistent inventory
  or a failed pack read skips age eviction for this collection.
- **A replaced program goes.** A `link` key holds the program's content, so
  each edit left the last program behind whole; cargo overwrites one file
  instead. The run record names the programs of one command in one
  directory. A run that links keeps in its record, with a last use of 0, the
  programs that its last run used and it did not, and removes the rows of
  those that already had 0. So an undone edit still hits, and a command
  keeps the programs of its last two links. A run that links nothing, such
  as one with an error, removes none. A program that another directory still
  wanted is linked again from its units.
- **A replaced compiler's entries go.** Every key holds the compiler's
  build up to the stage that made the entry, so a rebuilt `hd` reads nothing
  that a replaced stage wrote, and age alone kept it for 30 days.
  `compilers/` has a file for each path that an `hd` ran from, with the
  toolchains its last two builds published or read under, so a build that
  takes its checks from the one before keeps them; std's hash is part of a
  build. The run that adds a third removes the
  packs of the oldest, and those of a path that is gone, unless the file of
  another path names the toolchain, as Nix keeps what a live root reaches.
  Two builds, so that switching back and forth between two versions hits.
  Cost: nothing for a run that publishes nothing, one small read for one
  that does, and on a new build a read of `compilers/`, two entry headers of
  each kind per tracked pack (each entry's of a pack under 8 MiB, which a
  merge may have mixed), and the victims' eviction. Four builds of `hd` in turn, each
  building one executable of `selfhost/` from cold, leave 231, 452, 473 and
  483 MB: the packs of two builds, and an index whose pages wait for the
  next collection to fold.
- **What n edits leave.** The live program, two linked ones, and the
  entries of the edited bodies and their modules. One executable of
  `selfhost/`, after n edits of one function's body each, hd 0.0.16, x86-64
  Linux (#3396):

  | Command | cold | n = 10 | n = 40 | n = 40 before |
  | --- | ---: | ---: | ---: | ---: |
  | `hd check` | 101 MB | 103 MB | 108 MB | 466 MB |
  | `hd build` | 231 MB | 239 MB | 243 MB | 1,149 MB |
  | `hd build --release` | 330 MB | 337 MB | 342 MB | 1,007 MB |

- **Physical accounting.** Final pack files, including dead/unindexed
  records, and the index count toward the compiled-data cap. Pending leased
  writes and the 32-byte lock are not
  committed entries. Unindexed
  final packs and dead pending files are reclaimed by lease-aware GC.
- **Running total.** Each shard's log header records that shard's
  physical share (its folded index files and the packs whose home it is),
  under the header's checksum, written only under the shard's lock; the
  total is their sum. A commit grows the total by its pack before renaming it; a fold
  grows it by its page growth before writing, and records the exact change
  after. A collection records its walk's total plus the tracked packs
  published since. A command reads the headers with no lock; a torn header
  fails its checksum and the total is unknown. A shard a writer creates
  starts with a known zero. Deletions without an index change only lower
  the true total. The total read adds each log's length, from the open
  log's `fstat`, so the logs count toward the cap as the files do.
- **Compaction.** In a collection, a referenced pack over 25% dead, or any
  pack with dead bytes when the walk found the cache over the cap, is
  copied by live frame range into a new leased pack. The copy takes no
  lock. The commits, one shard lock at a time, repoint each row still at
  its old range, and the old pack goes once no key of its footer names it.
  A row replaced or evicted meanwhile keeps its new state; a copy no row
  takes is dropped with its lease. An older reader can retain the old
  descriptor; Windows may postpone deletion until that descriptor closes,
  and a later collection retries it.
- **Ordinary pack count.** Each ordinary publication adds a pack, so its
  settlement merges small packs without a walk: the pack table (in the
  index, read only by a publishing run) groups packs under 8 MiB by power
  of two, and once a class holds four, their live frames, found from each
  pack's footer and its rows' pages, are copied into one pack and the four
  removed. Each shard's pack table lists the packs whose home it is; a
  publishing run merges within the home shards it published to, so packs
  stay bounded per shard. The copy is the compaction's: no lock while copying,
  each shard's lock for its commit and at most four unlinks. A frame is copied once per
  class it climbs; packs stay at most three per class plus the 8 MiB packs,
  which the cap bounds. 1,000 publishing commands leave at most 14 packs.
  A leased pack, a crowded run's open one, is not a source.
- **Private accounting.** Private Clpack code keeps no size
  record: a command that publishes a loose entry asks for a collection,
  which lists every loose shard. When all of them together are over half the
  cap, it removes the files used longest ago, down to 90% of that. The order
  is over all shards: one file is a whole program's code, and a share of the
  cap per shard, 40 MiB, removed the 200 MB of a large package's tests after
  the run that wrote them. Half, so that the packs keep a place. Between
  collections loose bytes may pass that by one interval's writes, as ccache's
  cleanup lags its counters.
  A selected root may alias its directory; kind and shard links remain
  excluded. A collection measures the loose bytes first and gives the
  packed store the rest of the cap. Automatic collection counts an
  unreadable loose store as empty; explicit `hd cache gc` returns its
  error before packed reclamation. The two stores do not each get a fresh
  10 GiB.
- **A command evicts what it must.** The collection runs at most once
  an hour, and a hundred edits' checks take seconds, so a cap held only
  by it could be passed many times over. A command's settlement therefore
  holds the cap itself. Over the cap, it removes whole packs, least
  recently used first, until the total fits 90% of it, as CacheLib's
  flash cache evicts whole regions in LRU order and ccache cleans down to
  `limit_multiple` by mtime. A pack's last use is its mtime: written at
  publication, kept by a merge as its sources' newest, and renewed when a
  run first opens a pack older than its start or an hour. A victim's
  rows that still name it go first, shard by shard under each lock, then
  the file; a leased pack stays. Entries stored together go together, so
  this is coarser than the collection's row order. When the index and
  logs alone pass 90% of the cap, no pack eviction reaches it, and the
  command asks for a collection, as it does when the total is unknown.
  Cost: each pack table and one `stat` per tracked pack, including the
  separate program packs; the victims' footers and pages, one commit per shard,
  and an unlink per victim. Nothing when under the cap.
- **A command never walks.** A command's settlement applies its
  recency marks and, after a publication, one small-pack merge: O(entries
  written and marked). It then reads each shard's 112-byte log header with
  no lock, and evicts as above when over the cap.
  It also asks when it published a private loose entry.
  The only wall-clock deadline is a wait for another run's claim or
  `solo` lock.
- **Collection, once per interval.** `<obj>/gc` holds a lock and the
  start time and cap of the last collection. A request is dropped when
  that collection started less than an hour ago under a cap no
  smaller, or when another process holds the lock (`try_lock`), so no
  command waits. The CLI starts a detached `hd cache gc` with
  `HD_CACHE_GC=auto` for it, as `git gc --auto` detaches
  (`gc.autoDetach`); it is the only collection, written in hd
  (`selfhost/src/cache/collect.hd`). It walks `pack-v3/` and its index
  shards and reads every page, with no lock, retrying while the head
  changes. It evicts the oldest rows until the live set and its index
  fit 90% of the cap, in one commit per shard, under that shard's
  lock, that keeps rows hit or replaced since the read. Then it
  removes unnamed packs with no lock, compacts, merges one size class,
  sweeps crashed files, walks again and records the total. Every loose
  shard is cleaned too. Cost: O(packs + rows) once per interval, plus
  the bytes it reclaims; a shard lock covers that shard's index
  commits only. Writes within the interval pass the cap only where a
  command's own eviction cannot reach it.
- **References.** cargo's global cache GC runs at most once per
  `gc.auto.frequency` (a day), its last run recorded in its SQLite
  tracker, and holds the package-cache lock that other cargos wait for;
  hd's collector holds a lock no publisher or reader takes. ccache keeps
  per-directory size counters and cleans a full directory down to
  `limit_multiple` of its share, since its entries are small; hd's loose
  files are few and large, so one order covers them, without counters. The
  packed store needs a whole walk to find orphans, so it collects whole, per
  interval. sccache's single server walks once at startup and
  evicts on insert; hd has no server, so LRU order lives in the shared
  index. rustc's incremental GC try-locks other sessions' lock files and
  deletes only those it can lock, as hd's lease and collection locks do.
  CacheLib's navy engine evicts whole regions, not items, for the reason
  hd's command evicts whole packs: an item's bytes free only with its
  region.
- `hd cache gc` takes the collection lock, waiting for a running
  collection, has no time limit and prints physical bytes before/after,
  subject to outstanding readers preventing deletion.
- **The cap** comes from `HD_CACHE_MAX_SIZE` (bytes, with `K`, `M`, `G`
  suffixes). The default, 10 GiB, is sccache's. ccache's is 5 GiB, for
  object files alone. Go's build cache has none and removes what no build
  used for 5 days; Bazel's disk cache has none unless
  `--disk_cache_gc_max_size` sets it; cargo never trims `target/`. A dev and
  a release build of one executable of `selfhost/` take about 0.5 GB, and
  two builds of the compiler twice that, so the cap holds some ten such
  working sets, and it is per cache directory. GC follows no links, removes
  only recognized managed names, and never touches fetched versions in
  `pkg/`.

### 5.8 The `CacheStore`

```rust
pub trait CacheStore: Sync {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>>;  // synchronous
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]);
    fn touch(&self, kind: EntryKind, key: &Hash128);
    // The claim hooks of §5.4, defaulted for a store that claims nothing:
    // abandon, claims.
}
pub struct MemoryStore { entries: Mutex<HashMap<(EntryKind, Hash128), Arc<[u8]>>>, new: Mutex<Vec<..>> }
```

- The core never awaits storage. `MemoryStore` is the tests' store. The
  playground's compiler keeps its entries in `selfhost/src/unified/cache.hd`
  ([design](../../website/playground/DESIGN.md)).
- Keys are the same as native. `toolchain_key` keeps a new compiler build
  from reading old entries.
