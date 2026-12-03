# Module `std.collections.sort`

The stable sort behind `List.sort`: Rust's driftsort.

- [`DriftOrder`](#DriftOrder)
- [`drift_sort`](#drift_sort)

<a id="DriftOrder"></a>
## `DriftOrder`

```hd
pub trait DriftOrder[T < ?Copy]:
    fn order(&mut self, left: &T, right: &T) -> Ordering
```

<a id="drift_sort"></a>
## `drift_sort`

```hd
pub fn drift_sort[T < ?Copy, O < ?Copy & DriftOrder[T]](
    items: &Buffer[T],
    size: usize,
    by: &mut O,
) -> void
```

