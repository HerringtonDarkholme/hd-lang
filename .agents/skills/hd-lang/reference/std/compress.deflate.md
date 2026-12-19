# Module `std.compress.deflate`

The DEFLATE encoder (RFC 1951) behind `std.compress`.

<a id="Deflater"></a>
## `Deflater`

```hd
pub struct Deflater:
    # private fields omitted
```

The DEFLATE encoder: the window, the match finder's tables, the pending block's tokens and the output bits.

`impl Deflater`

<h3 id="Deflater.new"><code>pub fn new(level: u8) -&gt; Deflater</code></h3>

An encoder at `level`, 0 to 9, that has seen no input.

<h3 id="Deflater.write"><code>pub fn write(&amp;mut self, input: &amp;List[u8]) -&gt; void</code></h3>

Adds `input` and encodes every block it completes.

<h3 id="Deflater.flush"><code>pub fn flush(&amp;mut self) -&gt; void</code></h3>

Encodes every byte so far and ends on a byte boundary: the pending block, then an empty stored block (zlib's Z_SYNC_FLUSH).

<h3 id="Deflater.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Encodes every byte so far as the last block and pads the last byte.

<h3 id="Deflater.take"><code>pub fn take(&amp;mut self) -&gt; List[u8]</code></h3>

Moves the finished output bytes out.

Reference: [std.compress.deflate](https://herringtondarkholme.github.io/hd-lang/std/compress.html)
