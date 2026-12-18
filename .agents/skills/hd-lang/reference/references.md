# Values And References

## Copy values and owned values

Numbers, `string` and aggregates with only `Copy` fields copy when assigned,
passed or returned. `Copy` is structural: `List` and `Map` are not `Copy`,
and a struct, enum or tuple holding one moves too. `.clone()` explicitly
copies a value when its type implements `Clone`.

```hd
struct Order:
    id: string
    cents: i32

let mut order = Order { id: "A-1", cents: 5000 }
saved := order                  # a copy
order.cents += 500              # changes `order` only
let mut a = [1, 2]
b := a.clone()                  # an explicit copy of the list
a.push(3)
println("${saved.cents} ${order.cents} ${a.len()} ${b.len()}")
```

```output
5000 5500 3 2
```

A function receiving a plain `List[T]` owns it. Lend with `&` to read the
caller's list, or `&mut` to change it. Use a counted reference to share an
object.

## Which reference

| Type | Made with | Use it for |
| --- | --- | --- |
| `&T` | `&x` | reading a value in place without copying it |
| `&mut T` | `&mut x` | changing a value in place |
| `*T`, `*mut T` | `box(value)` | an object that is shared or kept: a field, a list element, a return value |

## Local references: `&T` and `&mut T`

```hd
struct Stock:
    units: i32

fn units(stock: &Stock) -> i32:
    stock.units                     # field access goes through a reference

fn restock(stock: &mut Stock, added: i32) -> void:
    stock.units += added

fn add_all(target: &mut List[i32], more: List[i32]) -> void:
    for value in more:
        target.push(value)

let mut local = Stock { units: 2 }
restock(&mut local, 3)              # the call site writes `&mut` too
let mut numbers: List[i32] = [1]
add_all(&mut numbers, [2, 3])
println("${units(&local)} ${numbers.len()}")
```

```output
5 3
```

- `&mut x` needs a writable place: a `let mut` variable, a field of one, or
  something reached through a `&mut`. A `:=` binding, a plain `let` and a
  plain parameter are not writable (`not-writable`).
- A method call needs no mark: `local.restock(3)` lends the receiver by
  itself when the method takes `&mut self`.
- `*r` copies a `Copy` value; borrow non-Copy values in place.
  `*r = value` replaces a value through a mutable reference.
- Operators read through a reference: with `x: &i32`, `x + 1` and `x > 0`
  use the value.
- A function can return a local reference borrowed from an argument.
  The result cannot outlive its source. You cannot store it in a field
  or collection or capture it in a closure that is kept
  (`local-reference-escapes`).
- While a reference into a variable is still used, the variable cannot be
  changed another way (`conflicting-access`): finish with the reference
  first.

## Shared objects: `box`

`box(value)` puts a value in a new object and gives a `*mut T`. Copying
the reference shares the object, and the object lives while a reference
points to it.

```hd
struct Account:
    owner: string
    cents: i64

struct Bank:
    accounts: List[*mut Account]    # a field or element holds `*T` or `*mut T`

fn deposit(account: *mut Account, cents: i64) -> void:
    account.cents += cents

ada := box(Account { owner: "Ada", cents: 0 })
let mut bank = Bank { accounts: [ada] }
deposit(ada, 500)
bank.accounts[0].cents += 250       # the same object
alias := ada
println("${ada.cents} ${alias.owner} ${ada is alias}")
```

```output
750 Ada true
```

- `box` takes ownership of its argument (copying it only when it is `Copy`).
  Box at the declaration,
  `x := box(Point { ... })`, never `box(y)` on a variable you keep using:
  the box and `y` would then differ.
- A `*mut T` is accepted where `*T`, `&mut T` or `&T` is expected.
- `a == b` on two boxes is the error `reference-equality`. Write `a is b`
  for "the same object", or `*a == *b` for "equal values".
- To give out read-only access to an object, type the field or the return
  value `*T`.

Standard builders and fakes return boxes for you: `StringBuilder::new()`,
`MemoryConsole::new()`, `Command::new("git")`.

A getter can return a reference through a `*T` or `*mut T` field.
Finish reading through the result before writing through another alias
of the box. Uncomment the first write to see why.

```hd
struct Stock:
    units: i32

struct Shelf:
    inner: *mut Stock

impl Shelf:
    fn units(&self) -> &i32:
        &self.inner.units

pub fn main() -> void $ Console:
    stock := box(Stock { units: 5 })
    shelf := Shelf { inner: stock }
    count := shelf.units()
    # stock.units = 4             # panics: borrow-conflict
    println(*count)               # last use of count
    stock.units = 4
    println(stock.units)
```

```output
5
4
```

- For Rust programmers, `*mut T` behaves like `Rc<RefCell<T>>`. A returned
  `&T` or `&mut T` acts like a `Ref` or `RefMut` guard. The run-time
  borrow lasts until the result's last use.

## Keeping a closure

A `fn(...)` value never holds a local reference: it captures values, shared
variables and counted references (`*T`), never a `&` or `&mut`. So a plain
`fn(...)` field, list element or map value can keep any function value,
including one that arrived as a parameter:

```hd
struct Button:
    label: string
    on_click: fn() -> void

fn button(label: string, on_click: fn() -> void) -> Button:
    Button { label, on_click }      # storing a fn parameter is fine

let clicks = 0
buttons := [button("ok", fn() -> void: clicks += 1), button("noop", fn() -> void: pass)]
for b in &buttons:
    (b.on_click)()                  # calling a field needs parentheses
(buttons[0].on_click)()
println("$clicks ${buttons[0].label}")
```

```output
2 ok
```

A closure that borrows a local (`&p`, or a `&`/`&mut` parameter) is not a
`fn(...)` value. It can only be passed straight to a parameter typed
`impl Fn(...)` (or a generic `F < Fn(...)`), which calls it and does not keep
it. To keep it instead, capture a copy (`p := *p`) or a counted reference.

## Changing elements

```hd
struct Task:
    name: string
    done: bool

let mut tasks = [Task { name: "write", done: false }, Task { name: "test", done: false }]
tasks[0].done = true                # through an index
for task in &mut tasks:             # or each element in place
    task.name = task.name.upper()
finished := [for task in &tasks if task.done => task.name]
println("${finished.join(",")} ${tasks[1].name}")
```

```output
WRITE TEST
```

A plain `for task in tasks` consumes the list and moves each task. Its
plain element binding is not writable: `task.done = true` is `not-writable`. Use `for task in &mut tasks`, or store `*mut Task`
elements.
