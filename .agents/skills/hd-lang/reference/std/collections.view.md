# Module `std.collections.view`

`ListView`, a read-only window on a run of a list's elements.

- [`ListView`](#ListView): A read-only window on a run of a list's elements.
- [`ListViewIter`](#ListViewIter): The cursor of a view's `into_iter`: the view's elements in order, each read from the snapshot.
- [`list_view`](#list_view)

<a id="ListView"></a>
## `ListView`

```hd
pub struct ListView[T]:
    # private fields omitted
```

A read-only window on a run of a list's elements. It holds a snapshot of the list, so later writes to the list do not show through; a kept view keeps the whole storage alive, so copy it with `to_list()`.
See [std-collections.view.type](../../../spec/std/collections.md#r-std-collections.view.type).

<a id="ListView.len"></a>
### `ListView.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of elements in the view.
See [std-collections.view.len](../../../spec/std/collections.md#r-std-collections.view.len).

<a id="ListView.to_list"></a>
### `ListView.to_list`

```hd
pub fn to_list(&self) -> List[T]
```

Returns a new list that holds the view's elements in order.
See [std-collections.view.to-list-value](../../../spec/std/collections.md#r-std-collections.view.to-list-value).

<a id="ListViewIter"></a>
## `ListViewIter`

```hd
pub struct ListViewIter[T]:
    # private fields omitted
```

The cursor of a view's `into_iter`: the view's elements in order, each read from the snapshot.
See [std-collections.view.iter](../../../spec/std/collections.md#r-std-collections.view.iter).

<a id="ListViewIter.rev"></a>
### `ListViewIter.rev`

```hd
pub fn rev(self) -> Rev[Self, T]
```

Reverses the remaining sequence without advancing or buffering it.
See [std-iter.double-ended.rev](../../../spec/std/iter.md#r-std-iter.double-ended.rev).

<a id="list_view"></a>
## `list_view`

```hd
pub fn list_view[T](items: &List[T], start: usize, end: usize) -> ListView[T]
```

Reference: [std.collections.view](spec/std/collections.md)
