# Module `std.contract`

Contracts: `require`, `ensure` and their guards.

<a id="EnsureGuard"></a>
## `EnsureGuard`

```hd
pub struct EnsureGuard[F < Fn() -> bool & 'a, 'a]:
    # private fields omitted
```

A postcondition guard registered by `ensure`.

<a id="ensure"></a>
## `ensure`

```hd
pub fn ensure[F < Fn() -> bool & 'a, 'a](message: string, condition: F) -> EnsureGuard[F, 'a]
```

Registers a postcondition checked at every normal exit of the calling scope.

<a id="require"></a>
## `require`

```hd
pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void
```

Panics unless `condition` returns true.

<a id="require"></a>
## `require`

```hd
pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void
```

Reference: [std.contract](https://herringtondarkholme.github.io/hd-lang/std/contract.html)
