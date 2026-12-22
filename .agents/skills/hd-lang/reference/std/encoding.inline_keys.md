# Module `std.encoding.inline_keys`

## `InlineFields`

```hd
pub struct InlineFields:
    pub names: List[string]
    pub children: List[InlineFactory]
```

The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors.

## `InlineShape`

```hd
pub struct InlineShape:
    pub id: usize
    pub variant: usize?
    pub build: fn(usize?) -> InlineFields
```

A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors.

## `InlineCache`

```hd
pub struct InlineCache:
    # private fields omitted
```

### `InlineCache.new`

```hd
pub fn new() -> InlineCache
```

### `InlineCache.keys`

```hd
pub fn keys(&mut self, factory: InlineFactory, variant: usize?) -> (*Map[string, bool])?
```

## `InlineFactory`

```hd
pub type InlineFactory = fn(usize?) -> (InlineShape?)
```

Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors.
