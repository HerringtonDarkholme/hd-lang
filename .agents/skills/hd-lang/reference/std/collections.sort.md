# Module `std.collections.sort`

The stable sort behind `List.sort`: Rust's driftsort.

## Traits

- [`DriftOrder`](#DriftOrder)

## Functions

- [`sort_storage`](#sort_storage)
- [`sort_storage_by`](#sort_storage_by)
- [`drift_sort`](#drift_sort)

<a id="DriftOrder"></a>
## `DriftOrder`

```hd
pub trait DriftOrder[T]:
    fn less(&mut self, left: &T, right: &T) -> bool
```

<a id="sort_storage"></a>
## `sort_storage`

```hd
pub fn sort_storage[T < Ord](items: Ptr[T], size: usize) -> void
```

<a id="sort_storage_by"></a>
## `sort_storage_by`

```hd
pub fn sort_storage_by[T, F < FnMut(&T, &T) -> Ordering](
    items: Ptr[T],
    size: usize,
    compare: F,
) -> void
```

<a id="drift_sort"></a>
## `drift_sort`

```hd
pub fn drift_sort[T, O < DriftOrder[T]](items: Ptr[T], size: usize, by: &mut O) -> void
```

