# Module `std.encoding.inline_keys`

## Structs

- [`InlineFields`](#InlineFields)
- [`InlineShape`](#InlineShape)
- [`InlineCache`](#InlineCache)

## Type Aliases

- [`InlineFactory`](#InlineFactory)

<a id="InlineFactory"></a>
## `InlineFactory`

```hd
pub type InlineFactory = fn(usize?) -> (InlineShape?)
```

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

<a id="InlineCache.new"></a>
### `InlineCache.new`

```hd
pub fn new() -> InlineCache
```

<a id="InlineCache.keys"></a>
### `InlineCache.keys`

```hd
pub fn keys(&mut self, factory: InlineFactory, variant: usize?) -> (*Map[string, bool])?
```

