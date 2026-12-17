# Module `std.arena`

Arenas: values of any types that live and die together.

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

`impl Arena`

<h3 id="Arena.new"><code>pub fn new() -&gt; Arena</code></h3>

An empty arena; its first chunk is taken by the first `alloc`.
See [std-arena.new](spec/std/arena.md#r-std-arena.new).

<h3 id="Arena.alloc"><code>pub fn alloc[T](&amp;self, val: T) -&gt; &amp;mut T</code></h3>

Moves `val` into the arena and lends it writable while the arena is
lent. Each call lends a value no other result shares.
See [std-arena.alloc](spec/std/arena.md#r-std-arena.alloc).

<h3 id="Arena.reset"><code>pub fn reset(&amp;mut self) -&gt; void</code></h3>

Drops every value, newest first, and frees every chunk but the
newest, which the next values reuse.
See [std-arena.reset](spec/std/arena.md#r-std-arena.reset).

Reference: [std.arena](spec/std/arena.md)
