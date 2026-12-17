# Module `std.arena`

Arenas: values of any types that live and die together.

## Structs

- [`Arena`](#Arena): Values of any types that live and die together: each `alloc` result lives while the arena is lent, and `reset` or the arena's drop drops them all at once.

<a id="Arena"></a>
## `Arena`

```hd
pub struct Arena:
    # private fields omitted
```

Values of any types that live and die together: each `alloc` result
lives while the arena is lent, and `reset` or the arena's drop drops
them all at once. The arena is neither `Send` nor `Sync`.
See [std-arena.type](spec/std/arena.md#r-std-arena.type).

<a id="Arena.new"></a>
### `Arena.new`

```hd
pub fn new() -> Arena
```

An empty arena; its first chunk is taken by the first `alloc`.
See [std-arena.new](spec/std/arena.md#r-std-arena.new).

<a id="Arena.alloc"></a>
### `Arena.alloc`

```hd
pub fn alloc[T](&self, val: T) -> &mut T
```

Moves `val` into the arena and lends it writable while the arena is
lent. Each call lends a value no other result shares.
See [std-arena.alloc](spec/std/arena.md#r-std-arena.alloc).

<a id="Arena.reset"></a>
### `Arena.reset`

```hd
pub fn reset(&mut self) -> void
```

Drops every value, newest first, and frees every chunk but the
newest, which the next values reuse.
See [std-arena.reset](spec/std/arena.md#r-std-arena.reset).

Reference: [std.arena](spec/std/arena.md)
