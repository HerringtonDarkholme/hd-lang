# Module `std.arena`

Arenas: values of any type that live and die together.

An [`Arena`] hands out `&mut` references with [`Arena.alloc`]; every value lives until
the arena is reset or dropped, and then they are all dropped at once, newest
first. Use it for a tree or graph built in one phase and discarded together,
such as a parse tree, where allocating each node separately costs more.
Allocation is a pointer bump, and no value is reference counted. An arena is
not `Send` or `Sync`, so it stays on its thread.

## Examples

```hd
use std.arena.Arena

struct Node:
    value: i32
    name: string

fn build(arena: &Arena) -> i32:
    a := arena.alloc(Node { value: 1, name: "a" })
    b := arena.alloc(Node { value: 2, name: "b" })
    b.value += a.value
    b.value

let mut arena = Arena::new()
assert_equal(build(&arena), 3)
arena.reset()
assert_equal(build(&arena), 3)
```

<a id="Arena"></a>
## `Arena`

```hd
pub struct Arena:
    # private fields omitted
```

A group of values that live and die together.

Each [`Arena.alloc`] result lives while the arena is lent, and [`Arena.reset`] or the arena's
drop drops them all at once. Memory is taken in chunks that grow, and a reset
keeps the newest chunk for reuse.


`impl Arena`

<h3 id="Arena.new"><code>pub fn new() -&gt; Arena</code></h3>

Returns an empty arena.

The first chunk is taken by the first [`Arena.alloc`].


<h3 id="Arena.alloc"><code>pub fn alloc[T](&amp;self, val: T) -&gt; &amp;mut T</code></h3>

Moves `val` into the arena and returns a writable reference to it.

Each call returns a reference no other result shares, so several can be
held at once. It takes O(1) time, plus a new chunk when the current one
is full.

#### Examples

```hd
use std.arena.Arena

arena := Arena::new()
a := arena.alloc(10)
b := arena.alloc(20)
*a += 1
assert_equal(*a + *b, 31)
```

<h3 id="Arena.reset"><code>pub fn reset(&amp;mut self) -&gt; void</code></h3>

Drops every value, newest first, and frees every chunk but the newest, which the next values reuse.

It needs the arena to be unlent, so no reference from before the reset
survives.


Reference: [std.arena](https://herringtondarkholme.github.io/hd-lang/std/arena.html)
