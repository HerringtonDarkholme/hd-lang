# Module `std.compress.inflate`

The DEFLATE decoder (RFC 1951) behind `std.compress`.

<a id="Inflater"></a>
## `Inflater`

```hd
pub struct Inflater:
    # private fields omitted
```

The DEFLATE decoder: unread input, the bit buffer, the window, and the current block's tables.

`impl Inflater`

<h3 id="Inflater.new"><code>pub fn new() -&gt; Inflater</code></h3>

A decoder that has seen no input.

<h3 id="Inflater.done"><code>pub fn done(&amp;self) -&gt; bool</code></h3>

Whether the final block has ended.

<h3 id="Inflater.pending"><code>pub fn pending(&amp;self) -&gt; usize</code></h3>

The number of decoded bytes not yet taken.

<h3 id="Inflater.drained"><code>pub fn drained(&amp;self) -&gt; bool</code></h3>

Whether every input byte is read and every decoded byte taken.

<h3 id="Inflater.unread"><code>pub fn unread(&amp;self) -&gt; usize</code></h3>

The number of input bytes the decoder has not read.

<h3 id="Inflater.unused"><code>pub fn unused(&amp;self) -&gt; List[u8]</code></h3>

The input bytes the decoder has not read, after the end of the stream.

<h3 id="Inflater.offset"><code>pub fn offset(&amp;self) -&gt; u64</code></h3>

The offset in the whole input of the next unread byte.

<h3 id="Inflater.feed"><code>pub fn feed(&amp;mut self, bytes: &amp;List[u8]) -&gt; void</code></h3>

Adds `bytes` after the unread input.

<h3 id="Inflater.take"><code>pub fn take(&amp;mut self, out: &amp;mut List[u8], max: usize) -&gt; void</code></h3>

Moves up to `max` decoded bytes to the end of `out`.

<h3 id="Inflater.run"><code>pub fn run(&amp;mut self, want: usize) -&gt; Result[Stop, u64]</code></h3>

Decodes until `want` bytes are pending, the window is full, the input runs out, or the stream ends.
An error is the input offset of the corrupt data.

<a id="Stop"></a>
## `Stop`

```hd
pub enum Stop:
    Input
    Limit
    End
```

Why `Inflater.run` returned: the input ran out, the limit was reached, or the stream ended.

Reference: [std.compress.inflate](https://herringtondarkholme.github.io/hd-lang/std/compress.html)
