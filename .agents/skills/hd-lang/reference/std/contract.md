# Module `std.contract`

State what a function needs and what it promises with runtime checks.

## Choosing a contract

| Contract | What it checks | When it runs |
|---|---|---|
| [`require`] | A precondition on arguments that the caller must meet | At the top of the function in debug builds only |
| [`ensure`] | A postcondition the function body must meet | On normal return in every build |

Most functions need only `require`, which costs nothing in release builds.
Add `ensure` when a result has a property worth checking. Write the
condition as a trailing block so it can read local variables.

## Handling failures

Contracts document the function in its code. A failed contract panics
with your message, identifying a programming mistake in the caller
or the function body. Use `Result` for failures callers should handle.

## Examples

```hd
use std.contract.{ensure, require}

fn debit(balance: i64, amount: i64) -> i64:
    require("amount must be positive"):
        amount > 0
    require("balance must cover the amount"):
        balance >= amount
    result := balance - amount
    ensure("balance must not go negative"):
        result >= 0
    result

assert_equal(debit(10, 3), 7)
```

<a id="EnsureGuard"></a>
## `EnsureGuard`

```hd
pub struct EnsureGuard[F < Fn() -> bool & 'a, 'a]:
    # private fields omitted
```

The guard that [`ensure`] returns; it runs its check when it goes out of scope.

You do not create one directly. Call `ensure`.


<a id="ensure"></a>
## `ensure`

```hd
@auto_closing
pub fn ensure[F < Fn() -> bool & 'a, 'a](message: string, condition: F) -> EnsureGuard[F, 'a]
```

Registers a check that runs when the calling function exits normally.

Call it where the values it reads are ready; the condition runs at the end
of the scope, so it sees the final state. Use it to state a property of the
result.

### Panics

Panics with `message` when the condition is false at exit.

### Examples

```hd
use std.contract.ensure

fn square(value: i32) -> i32:
    result := value * value
    ensure("square is not negative"):
        result >= 0
    result

assert_equal(square(-4), 16)
```

<a id="require"></a>
## `require`

```hd
pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void
```

Panics with `message` unless `condition` returns true.

Put it at the top of a function to state what the caller must provide. The
condition is a trailing block, so it can read the arguments. It is checked
in debug builds, and compiled out of release builds, so keep side effects
out of it.

### Panics

Panics with `message` when the condition is false.

### Examples

```hd
use std.contract.require

fn average(total: i64, count: i64) -> i64:
    require("count must be positive"):
        count > 0
    total / count

assert_equal(average(10, 2), 5)
```

Reference: [std.contract](https://herringtondarkholme.github.io/hd-lang/std/contract.html)
