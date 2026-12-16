# AWFY Json

Pinned upstream: [smarr/are-we-fast-yet](https://github.com/smarr/are-we-fast-yet/tree/715573ac44d59a449eea593ceb3709fcb6b0cbf1).
Json, benchmark.js and som.js carry Stefan Marr's MIT notice, preserved in LICENSE and the untouched upstream files.

Source algorithms:

- [json.js](https://github.com/smarr/are-we-fast-yet/blob/715573ac44d59a449eea593ceb3709fcb6b0cbf1/benchmarks/JavaScript/json.js): parser, polymorphic value classes, 32-slot HashIndexTable and RAP data.
- [som.js](https://github.com/smarr/are-we-fast-yet/blob/715573ac44d59a449eea593ceb3709fcb6b0cbf1/benchmarks/JavaScript/som.js): the used Vector operations; fixed-size backing arrays grow by explicit copying at the same capacities.
- [porting guidelines](https://github.com/smarr/are-we-fast-yet/blob/715573ac44d59a449eea593ceb3709fcb6b0cbf1/docs/guidelines.md): non-GC Json values form an owned tree; literal nodes may be allocated for a uniform representation.

main.js wraps the unchanged upstream implementation. The authored Rust/Go/hd ports name their JS source and revision in their headers. They retain the parser's method boundaries, polymorphic node queries, string captures, decimal text storage, custom Vector growth and the tiny hash index. No standard JSON parser or map replaces those algorithms. Rust boxes own each tree node; hd uses counted objects and named-lifetime loans for the identity-returning asObject/asArray methods; Go uses interfaces and GC pointers. Rust and hd allocate literal nodes per occurrence as permitted by AWFY's C++ rules; Go/JS keep the source's literal singletons. Statically non-null strings/owned pointers rule out the corresponding JS null-argument guards.

input.json is extracted from RAP_BENCHMARK_MINIFIED without changes. It is 25,820 ASCII bytes, 3,392 JSON values, maximum value depth 6 and 156 operations. Its SHA-256 and extraction origin are in input-manifest.json. The native ports embed this input at compilation; hd embeds identical text; upstream JS already contains it. The fixed input bounds parser recursion. No depth cap is added.

The adapter reads a repetition count from argv (default 1). Every iteration performs the published verification and adds the operation-array length to a checksum, printed once. This extra checksum query is identical in all four languages. Parsing consumes O(document bytes) work per iteration, with amortized O(nodes) Vector slot copies and O(document bytes+nodes) live memory. Query fallback/error behavior follows upstream; this benchmark is not a replacement general-purpose JSON library.

The hd entry reads the iteration count from argv at run time, as the Rust and Go entries do (default 1). The pinned JSON document remains embedded in every port; the harness passes the selected catalog arguments.

`main.mbt`: our port of `main.rs`: the same parser and value objects behind a trait object. The input is embedded as a raw string, as `include_str!` embeds it.
