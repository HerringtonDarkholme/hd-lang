# The Back Half Holds Its Program In hd

Proposal, 2026-12-27; domain: compiler internals (#3384); being built.

## The Proposal

Every pass of the back half is hd. Rust still holds the program between
them: a type pool, a path table, the bodies, and one table for each pair of
an instance and the driver of the types they told each other. Each message
is read into the driver's IDs and written out of them again.

A body crosses as the bytes its maker wrote, with its own tables, and the
driver reads none of its columns. Few types of a program nest deeply, so the
tables hold a type whole down to the eighth level of its nesting. A type at
each eighth level is named by the hash of its row (`Deep` in
`selfhost/src/types/wire.hd`), and the driver keeps those rows by hash:

```text
stage A -> driver   the rows it made since its last message, then the body
driver  -> stage B  the rows that B was not told of, then the body
stage B -> driver   deep_take hash, for a row that no message held
```

A row names its own deep parts by hash, so it means the same in every
instance and every build. Each has a store entry of its own; a stored body
that names a row the store has dropped is a miss. A body's tables still list
every declaration that a deep type names, since the driver reads what a
stored body depends on there.

An instance crosses the same way. Its row is its item and its type arguments,
with their tables, and its name is the hash that a store key already calls it
by (`Naming.name` in `selfhost/src/program/stored.hd`):

```text
stage A -> driver   the rows of the instances it names first, then their names
driver  -> stage B  the rows that B was not told of, then their names
```

The driver keys what it holds of an instance by the name: its owned form or
why it has none, its facts, its scans. It needs three things of an item that
no name says, so a row holds them beside: the hash of the item's path, to find
its checked body; whether it has type arguments; and whether the compiler
writes its body. What a body reaches is then names alone, which the store
keeps as they are, and no job is needed only to name instances.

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
  16% more in all. A nest of n types costs n / 8 rows, each told once, and at
  most eight levels in each body that names it.
- **Time.** One read of a type's depth for each type of a body. No question,
  since the rows come with the bodies; a body that names no deep type is marked
  so, and the driver looks for no rows.
- **Threads.** The rows are one map under a lock. No instance waits for
  another.

## Order Of Work

Each step lands alone, with the main pipeline using it.

1. Bodies that cross as their stored bytes, with deep types by hash.
2. The questions of the optimizer and of Collect.
3. The ownership walk:
   1. instances by name, in what a body reaches and in the walk's rounds;
   2. what an entry holds, written and read in hd;
   3. which entries are unchanged, asked for a round of keys at once.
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
- **Tables with every body, whole.** A deep type is written again in each body
  that names it: quadratic in a nest.
- **Every name by hash.** A question for each new name of ordinary code, to save
  bytes that only a nest repeats.
