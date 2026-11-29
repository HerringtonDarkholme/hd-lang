# Sync

Status: standard library specification draft.

This chapter defines `std.sync`, shared ownership across threads. It is
ordinary std code over the [atomic intrinsics](../lang/10-modules.md#r-module.rt.memory.atomic)
of `std.rt.memory`. The compiler's own counts are never atomic
([`module.marker.send.counts`](../lang/10-modules.md#r-module.marker.send.counts)),
so a value that several threads own at once is held by an `Arc`.

## Arc

An `Arc[T]` owns a `T` that several threads may hold. Its counts change
by atomic operations:

```hd
use std.sync.Arc

fn shared() -> usize:
    first := Arc::new(41)
    second := first.clone()
    *second.get() + Arc::strong_count(&first)
```

1. r[std-sync.arc.new] `Arc::new(value)` returns a new `Arc[T]` that owns `value`, with a strong count of one.
2. r[std-sync.arc.clone] `arc.clone()` returns another `Arc[T]` that owns the same value, and adds one to its strong count.
3. r[std-sync.arc.drop] Dropping an `Arc[T]` subtracts one from the strong count. The drop that ends the last strong count drops the value. The room for the value is freed when the last `Arc` or `Weak` that refers to it is dropped.
4. r[std-sync.arc.get] `arc.get()` returns a `&T` to the owned value.
5. r[std-sync.arc.counts] `Arc::strong_count(&arc)` returns how many `Arc`s own the value, and `Arc::weak_count(&arc)` how many `Weak`s refer to it, as `usize`. Another thread may change either at any time.
6. r[std-sync.arc.ptr-eq] `Arc::ptr_eq(&a, &b)` is true when `a` and `b` own the same value.
7. r[std-sync.arc.get-mut] `Arc::get_mut(&mut arc)` returns `.Some` of a `&mut T` to the value when no other `Arc` or `Weak` refers to it, and `.None` otherwise.
8. r[std-sync.arc.try-unwrap] `Arc::try_unwrap(arc)` returns `.Ok` of the value when `arc` is its only `Arc`, which ends the value's strong count. Otherwise it returns `.Err(arc)`.
9. r[std-sync.arc.not-copy] `Arc[T]` is not `Copy`. A copy would share the count without adding to it.
10. r[std-sync.arc.send] `Arc[T]` is `Send` and `Sync` when `T` is both, by explicit implementations ([`module.marker.explicit.only`](../lang/10-modules.md#r-module.marker.explicit.only)). It is never `Wire`.

> **Why.** This is Rust's `alloc::sync::Arc`. A clone adds with `Relaxed`
> ordering, a drop subtracts with `Release`, and only the last drop fences
> with `Acquire` before it drops the value. Every Wasm atomic is
> sequentially consistent, so the orderings are one here. `get_mut`
> tests uniqueness by locking the weak count. `Arc[T]` needs `T` to be
> `Sync`, since every thread that holds it reads the same `T` at once, and
> `Send`, since any of them may drop it last.

## Weak

A `Weak[T]` refers to an `Arc`'s value without keeping it alive:

```hd
use std.sync.Arc

fn outlived() -> bool:
    first := Arc::new(7)
    weak := Arc::downgrade(&first)
    before := weak.upgrade().is_some()
    _ := first
    before && weak.upgrade().is_none()
```

1. r[std-sync.weak.downgrade] `Arc::downgrade(&arc)` returns a `Weak[T]` to the value, and adds one to its weak count.
2. r[std-sync.weak.upgrade] `weak.upgrade()` returns `.Some` of a new `Arc[T]` while an `Arc` owns the value, and `.None` after the value was dropped.
3. r[std-sync.weak.clone] `weak.clone()` returns another `Weak[T]` and adds one to the weak count. Dropping a `Weak[T]` subtracts one.
4. r[std-sync.weak.send] `Weak[T]` is not `Copy`. It is `Send` and `Sync` when `T` is both, as `Arc[T]` is, and never `Wire`.

## Atomic

An `Atomic[T]` holds a `bool` or an integer that threads read and change
in one step each, through a shared reference:

```hd
use std.sync.Atomic
use std.thread.{Scope, scope}

fn count(rounds: u32) -> u64:
    hits := Atomic::[u64]::new(0)
    counter := &hits
    scope(fn(s: &mut Scope) -> void:
        for _ in 0..2:
            _ := s.spawn(fn() -> void:
                for _ in 0..rounds:
                    _ := counter.fetch_add(1, .Relaxed)
            )
    )
    hits.into_inner()
```

1. r[std-sync.atomic.values] `Atomic[T]` takes a `T` that implements `AtomicValue`: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`. Its integer subtrait `AtomicInt` holds the five integer types. Both traits are sealed ([`trait.sealed.atomic-value`](../lang/09-traits.md#r-trait.sealed.atomic-value)).
2. r[std-sync.atomic.new] `Atomic::new(value)` returns an `Atomic[T]` that holds `value`.
3. r[std-sync.atomic.step] Each method below that reads or writes the value is one step: no thread sees another's step in part, and every thread sees all steps on all atomics in one order.
4. r[std-sync.atomic.load] `a.load(order)` returns the value.
5. r[std-sync.atomic.store] `a.store(value, order)` writes `value`.
6. r[std-sync.atomic.swap] `a.swap(value, order)` writes `value` and returns the value before.
7. r[std-sync.atomic.compare-exchange] `a.compare_exchange(current, new, success, failure)` writes `new` when the value equals `current` and returns `.Ok` of the value before. Otherwise it writes nothing and returns `.Err` of the value it found.
8. r[std-sync.atomic.bits] `fetch_and`, `fetch_or` and `fetch_xor` write the bitwise and, or, or exclusive or of the value and their argument, logical for `bool`, and return the value before.
9. r[std-sync.atomic.add] On an `Atomic[T]` with `T < AtomicInt`, `fetch_add` and `fetch_sub` write the sum or difference, wrapped as `wrapping_add` and `wrapping_sub` wrap it, and return the value before. They never panic.
10. r[std-sync.atomic.max] `fetch_max` and `fetch_min` write the larger or the smaller of the value and their argument, and return the value before.
11. r[std-sync.atomic.into-inner] `a.into_inner()` returns the value.
12. r[std-sync.atomic.not-copy] `Atomic[T]` is not `Copy`. A copy would be a second value that the first one's steps do not change.
13. r[std-sync.atomic.send] `Atomic[T]` is `Send` and `Sync`, by explicit implementations ([`module.marker.explicit.only`](../lang/10-modules.md#r-module.marker.explicit.only)), and never `Wire`. So a thread may borrow one, and a crossing closure may reach a top-level one.

> **Why.** This is Rust's `std::sync::atomic`, as one generic type, as
> Swift's `Atomic<Value>`, Zig's `std.atomic.Value(T)` and Rust nightly's
> `Atomic<T>` are. `fetch_max` and `fetch_min` are a compare-exchange
> loop, as Rust lowers them on Wasm. A program that never starts a
> thread ([`module.rt.thread.reachable`](../lang/10-modules.md#r-module.rt.thread.reachable))
> builds each step as a plain load and store.

## Orderings

Every atomic method names its memory ordering, from Rust's five:

```hd
use std.sync.Atomic

fn publish(ready: &Atomic[bool], seen: &Atomic[u32]) -> u32:
    ready.store(true, .Release)
    seen.load(.Acquire)
```

1. r[std-sync.ordering] A load takes a `LoadOrdering`: `.Relaxed`, `.Acquire` or `.SeqCst`. A store takes a `StoreOrdering`: `.Relaxed`, `.Release` or `.SeqCst`. A read-modify-write takes an `UpdateOrdering`: `.Relaxed`, `.Release`, `.Acquire`, `.AcqRel` or `.SeqCst`. `compare_exchange` takes an `UpdateOrdering` for its write and a `LoadOrdering` for a failed compare.
2. r[std-sync.ordering.invalid] An ordering that its operation's enum lacks, such as a `.Release` load or an `.Acquire` store, is an error. Error: `unknown-variant`.
3. r[std-sync.ordering.strongest] Each ordering is at least as strong as it says: every step is sequentially consistent ([`module.rt.memory.atomic`](../lang/10-modules.md#r-module.rt.memory.atomic)).

> **Why.** Rust's names, and its rule that a load cannot release and a
> store cannot acquire, which Rust checks at run time and hd at compile
> time, by a separate enum per operation, as Swift's
> `AtomicLoadOrdering`, `AtomicStoreOrdering` and `AtomicUpdateOrdering`
> do. Wasm runs every atomic as sequentially consistent, as Rust's
> `wasm32` atomics do for every ordering. The argument stays for a
> backend with weaker orderings.
