# AWFY Havlak

Pinned source: [smarr/are-we-fast-yet at 715573ac44d59a449eea593ceb3709fcb6b0cbf1](https://github.com/smarr/are-we-fast-yet/tree/715573ac44d59a449eea593ceb3709fcb6b0cbf1).

- `benchmarks/JavaScript/havlak.js`: Google Inc., Apache-2.0.
- `benchmarks/JavaScript/som.js` and `benchmark.js`: Stefan Marr, MIT.

The original files and package metadata remain byte-identical in `upstream/`; LICENSE contains both licences. The JS executable changes the CommonJS import setup and output adapter, retaining the published Havlak body and custom SOM containers. Authored Rust, Go and HD ports name the exact JS revision in their headers. They retain Vector capacity/copying, linear Set/IdentitySet membership, IdentityDictionary split buckets, DFS numbering, predecessor processing, the starting-receiver-parent findSet update, loop collapsing and nesting calculations. No standard map/set or alternative loop-finding algorithm is substituted.

Input is the dummy-loop count from argv; the published verification inputs are 1, 15, 150, 1500 and 15000. The other published main arguments remain 50, 10, 10, 5. Output is the actual retained loop count followed by the CFG node count, one per line, after the published verification.

The CFG owns blocks/edges, the LSG owns loops and the finder owns union-find nodes. Rust and HD use stable non-owning indices for graph links, avoiding owning-reference cycles; Go and JS use GC references. Each block index is its unique cached name, preserving customHash and identity equality. Rust boxes the owned records; HD uses counted mutable boxes with value-oriented Vector/Set fields. These representation differences preserve the published graph and container algorithms.

HD follows `main.rs` in using dense lists of boxed records for the IdentityDictionary entries and the union-find nodes. Rust uses `Vec<Box<_>>` and HD uses `List[*mut T]`. Dictionary buckets still store optional indices and split on resize. Both ports keep the SOM Vector for CFG blocks and edges, loop records, predecessor collections, Set members and worklists. Append grows a full vector before writing the next slot. Growth transfers each old slot into the new storage, leaving an empty slot behind (`Option::take` in Rust and `replace` in HD).

For input 1, construction produces 5,213 blocks and 7,836 edges; 52 finders run (one dummy, one retained, fifty discarded). The retained LSG contains 1,605 loops. Thus DFS has at most 5,213 simultaneous frames and nesting traversal at most 1,605, bounded by this fixed graph. No new depth cap is added. The source's `MAXNONBACKPREDS = 32 * 1024` is retained as its published algorithm safeguard.

Construction takes O(V+E) work and space. Loop recognition retains the source's parent traversals and linear membership scans: work is proportional to the number of find iterations times graph traversal plus the total lengths of those walks/scans, rather than a new linear-time claim. Live storage is O(V+E+P+L), where P counts propagated predecessor-set entries (at most V squared, since a set stores unique node numbers), and L is retained loops. Temporary finders become unreachable after each invocation.

## Upstream byte identities

| File | SHA-256 |
| --- | --- |
| `upstream/havlak.js` | `e58c62bed6a454ab70ebb76e232c122a6282be2a9f296ca51f0493087521ffcd` |
| `upstream/som.js` | `0bafab9b216476b3ea13735b96ca8302015c35c04ad2119cd48d8a4b4c47212c` |
| `upstream/benchmark.js` | `78f9885e38de580aac46dbdb65e78be4ac0974d7e2d2807dca8f77faae43eca7` |
| `upstream/package.json` | `df200e45023d4ed495ff84d9dbe7c781946be1c77d90a8116de00b2729d0cea9` |

The hd entry reads the dummy-loop count from argv at run time, as the Rust and Go entries do (default 1). The other four published parameters remain fixed in every port. The harness passes the selected catalog argument.

`main.mbt`: our port of `main.rs`: the same Vector, Set, IdentityDictionary and loop finder.
