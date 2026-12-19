# Module `std.collections.sort`

The stable sort that `List.sort`, `sort_by` and `sort_by_key` use.

You do not call anything here directly: sort a list with its own methods.
The sort is stable, so items that compare equal keep their original order,
which lets you sort by one field and then by another.

Most code calls `List.sort`, or `List.sort_by_key` to sort by a field, and
never names this module.

## Examples

```hd
struct Person:
    name: string
    age: i32

let mut people = [Person { name: "bob", age: 30 }, Person { name: "ada", age: 30 }, Person { name: "cy", age: 25 }]
people.sort_by_key(fn(person): person.age)
names := people.map(fn(person): person.name)
assert_equal(&names, &["cy", "bob", "ada"])

let mut xs = [3, 1, 2]
xs.sort()
assert_equal(&xs, &[1, 2, 3])
```

<a id="DriftOrder"></a>
## `DriftOrder`

```hd
pub trait DriftOrder[T]:
    fn less(&mut self, left: &T, right: &T) -> bool
```

How the sort decides that one item goes before another; it is the plumbing behind `sort` and `sort_by`, not something to implement.

<h3 id="DriftOrder.less"><code>fn less(&amp;mut self, left: &amp;T, right: &amp;T) -&gt; bool</code></h3>

<a id="sort_storage"></a>
## `sort_storage`

```hd
pub fn sort_storage[T < Ord](items: Ptr[T], size: usize) -> void
```

Sorts raw storage in place by `Ord`; `List.sort` calls it, so call that instead.

<a id="sort_storage_by"></a>
## `sort_storage_by`

```hd
pub fn sort_storage_by[T, F < FnMut(&T, &T) -> Ordering](
    items: Ptr[T],
    size: usize,
    compare: F,
) -> void
```

Sorts raw storage in place with a comparison function; `List.sort_by` calls it, so call that instead.

<a id="drift_sort"></a>
## `drift_sort`

```hd
pub fn drift_sort[T, O < DriftOrder[T]](items: Ptr[T], size: usize, by: &mut O) -> void
```

Sorts raw storage in place with any [`DriftOrder`]; the shared core of the sort functions, not for direct use.

Reference: [std.collections.sort](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
