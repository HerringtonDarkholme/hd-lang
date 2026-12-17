# Module `std.contract`

Contracts: `require`, `ensure` and their guards.

## Structs

- [`EnsureGuard`](#EnsureGuard): A postcondition guard registered by `ensure`.

## Functions

- [`ensure`](#ensure): Registers a postcondition checked at every normal exit of the calling scope.
- [`require`](#require): Panics unless `condition` returns true.
- [`require`](#require)

<a id="EnsureGuard"></a>
## `EnsureGuard`

```hd
pub struct EnsureGuard[F < Fn() -> bool & 'a, 'a]:
    # private fields omitted
```

A postcondition guard registered by `ensure`.
See [std-contract.ensure.guard](spec/std/contract.md#r-std-contract.ensure.guard).

<a id="ensure"></a>
## `ensure`

```hd
pub fn ensure[F < Fn() -> bool & 'a, 'a](message: string, condition: F) -> EnsureGuard[F, 'a]
```

Registers a postcondition checked at every normal exit of the calling scope.
See [std-contract.ensure.decl](spec/std/contract.md#r-std-contract.ensure.decl).

<a id="require"></a>
## `require`

```hd
pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void
```

Panics unless `condition` returns true.
See [std-contract.require.decl](spec/std/contract.md#r-std-contract.require.decl).

<a id="require"></a>
## `require`

```hd
pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void
```

Reference: [std.contract](spec/std/contract.md)
