# Module `std.encoding.inline_keys`

<a id="InlineFields"></a>
## `InlineFields`

```hd
pub struct InlineFields:
    pub names: List[string]
    pub children: List[InlineFactory]
```

The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors.

<a id="InlineShape"></a>
## `InlineShape`

```hd
pub struct InlineShape:
    pub id: usize
    pub variant: usize?
    pub build: fn(usize?) -> InlineFields
```

A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors.

<a id="InlineCache"></a>
## `InlineCache`

```hd
pub struct InlineCache:
    # private fields omitted
```

`impl InlineCache`

<h3 id="InlineCache.new"><code>pub fn new() -&gt; InlineCache</code></h3>

<h3 id="InlineCache.keys"><code>pub fn keys(&amp;mut self, factory: InlineFactory, variant: usize?) -&gt; (*Map[string, bool])?</code></h3>

<a id="InlineFactory"></a>
## `InlineFactory`

```hd
pub type InlineFactory = fn(usize?) -> (InlineShape?)
```

Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors.

Reference: [std.encoding.inline_keys](https://herringtondarkholme.github.io/hd-lang/std/encoding.html)
