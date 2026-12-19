# Module `std.encoding.inline_keys`

<a id="InlineFields"></a>
## `InlineFields`

```hd
pub struct InlineFields:
    pub names: List[string]
    pub children: List[InlineFactory]
```

<a id="InlineShape"></a>
## `InlineShape`

```hd
pub struct InlineShape:
    pub id: usize
    pub variant: usize?
    pub build: fn(usize?) -> InlineFields
```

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

Reference: [std.encoding.inline_keys](https://herringtondarkholme.github.io/hd-lang/std/encoding.html)
