# The Back Half Holds Its Program In hd

Proposal, 2026-12-27; domain: compiler internals (#3384); being built.

## The Proposal

Every pass of the back half is hd. Rust still holds the program between
them: a type pool, a path table, the bodies, and one table for each pair of
an instance and the driver of the types they told each other. Each message
is read into the driver's IDs and written out of them again.

A message names a declaration by the hash of its path and a type by the
hash of its content, both of which hd computes already
(`Paths.hash`, `table_hashing`). The driver keeps bytes by hash and reads
none of them:

```text
stage A -> driver   new names: [(hash, row)], then the message, which names hashes
driver              names[hash] = row, if it has none; passes the message on
stage B -> driver   the hashes it does not have (one question, before it reads)
driver -> stage B   their rows
```

A row names its parts by their hashes, so it means the same in every
instance, and B interns it in its own numbers.

## Open Questions

None for the owner: no language, command line or output changes.

## What It Removes

| Rust | Lines | Why it can go |
| --- | --- | --- |
| `hd_types` | 2,362 | no run IDs to keep |
| `tir/body.rs`, `tir/pack.rs` | 876 | a body is its stored bytes |
| `own/`, `own.rs`, `own_answers.rs` | about 3,000 | the walk keys its entries by hash, in hd |
| `collect_stage.rs`, `opt_answers.rs`, `collected.rs`, `copies.rs`, `unit_decls.rs` | about 1,500 | an answer is a lookup of bytes |

What stays is the store, the threads, and the instances of the stages.

## Cost

- **Bytes.** A dev build of the front stage sends 89,033 tables of 15.7 MB
  and bodies of 23.9 MB. With no type told before, the tables are 21.9 MB:
  16% more in all. Naming by hash sends each row once to the driver and once
  to each instance that reads it.
- **Time.** One probe of a map for each distinct name of a message, in place
  of one read and one write of a table in the driver.
- **Threads.** The names are one append-only map under a lock for each part of
  the hash. No instance waits for another.

## Order Of Work

Each step lands alone, with the main pipeline using it.

1. The names table, and bodies that cross as their stored bytes.
2. The questions of the optimizer and of Collect, by hash.
3. The ownership walk's entries and records, in the walk's own job.
4. Link's requests and keys.
5. What tools ask of a build, then `hd_types` is deleted.

A step that makes the compiler build itself slower is fixed before it lands.

## Prior Art

- rustc names a definition across crates and sessions by its `DefPathHash`,
  and a type in its on-disk cache by a back reference. Its queries share one
  interner between threads; hd's instances share no memory, so they share
  hashes.
- Bazel's remote execution names each input by its digest, and a worker
  fetches those that it does not have.

## Alternatives

- **One instance that holds the program and answers all.** Every worker would
  wait for it, so parallel work becomes serial.
- **Tables with every message.** No names table, but 40% more table bytes, and
  a deep type is written whole each time: quadratic in a nest.
