# Module `std.meta`

Inspect runtime types, locate callers and work with compiler metadata.

## Checking a runtime type

Most programs never need this module. To test the type behind a trait
object, use `std.meta.Inspectable` and `std.meta.TypeId` for runtime identity.
`dyn.downcast_ref` recovers a reference to the concrete type from
a `&dyn Inspectable`.

## Writing libraries

- The compiler checks `std.meta.Send`, `std.meta.Sync` and `std.meta.Wire` to determine what
  may cross between threads or memories.
- In a `@track_caller` function, `Location::caller` reports the call
  site. This is how `assert_equal` and `dbg` report their caller's line.

## Writing derive templates

Use `std.meta.Facts`, `std.meta.Member`, `std.meta.Variant`, `std.meta.Walker`, `std.meta.Source` and `std.meta.annotate`
to write derive templates and fact types.

## Examples

```hd
use std.meta.{Inspectable, TypeId}

n := 5i32
let view: &dyn Inspectable = &n
assert(view.downcast_ref::[i32]().is_some())
assert(view.downcast_ref::[string]().is_none())
assert(TypeId::of::[i32]() == TypeId::of::[i32]())
```

## `Annotate`

```hd
pub struct Annotate:
    pub kinds: List[Target]
```

The fact that limits a fact type's values to targets of the listed kinds.

**Fact type.**

```hd
@annotate(.Data, .Enum)
```

A value of this type is a fact: it annotates structs and enums, written as a decorator on the target. Its values are not checked against the target's type.

### `Annotate.kinds`

```hd
pub kinds: List[Target]
```

The target kinds the fact type allows.

- `impl Debug for Annotate` (derived)

## `TypeId`

```hd
pub struct TypeId:
    # private fields omitted
```

The runtime identity of a type.

Two `TypeId`s are equal when they name the same type. Get one with
`TypeId::of::[T]()` or from a value with `std.meta.Inspectable.runtime_type`.

### Examples

```hd
use std.meta.TypeId

assert(TypeId::of::[i32]() == TypeId::of::[i32]())
assert(TypeId::of::[i32]() != TypeId::of::[string]())
```

### `TypeId.of`

```hd
pub fn of[T < Inspectable]() -> TypeId
```

Returns the `std.meta.TypeId` of `T`.


- `impl Send for TypeId`
- `impl Sync for TypeId`
- `impl Eq for TypeId`
- `impl Hash for TypeId`
- `impl Display for TypeId`
- `impl Debug for TypeId`

## `Facts`

```hd
pub struct Facts:
    pub items: *List[*dyn Inspectable]
```

The facts attached to one type, member, variant, or module-level function, in source order.

### `Facts.items`

```hd
pub items: *List[*dyn Inspectable]
```

The fact values, shared by every copy of this `std.meta.Facts`.

### `Facts.find`

```hd
pub fn find[F < Copy & Inspectable](&self) -> F?
```

Returns the fact whose concrete type is `F`, or `.None`.

### `Facts.find_ref`

```hd
pub fn find_ref[F < Inspectable](&self) -> (&F)?
```

Returns a reference to the fact whose concrete type is `F`, or `.None`.

## `Member`

```hd
pub struct Member:
    pub name: string
    pub position: usize
    pub facts: Facts
    pub doc: string?
    pub embedded: bool
    pub positional: bool
    pub self_ref: SelfRef
```

What the compiler tells a template about one member: name, position, facts, doc comment, and shape.

### `Member.name`

```hd
pub name: string
```

The member's declared name.

### `Member.position`

```hd
pub position: usize
```

The member's position in its type.

### `Member.facts`

```hd
pub facts: Facts
```

The member's facts.

### `Member.doc`

```hd
pub doc: string?
```

The member's doc comment, in `.Some`, or `.None`.

### `Member.embedded`

```hd
pub embedded: bool
```

Whether the member is embedded.

### `Member.positional`

```hd
pub positional: bool
```

Whether the member is positional.

### `Member.self_ref`

```hd
pub self_ref: SelfRef
```

How the member's type refers to the type being derived, which the compiler computes.

## `VariantInfo`

```hd
pub struct VariantInfo:
    pub name: string
    pub index: usize
    pub facts: Facts
    pub doc: string?
    pub type_doc: string? = .None
    pub of_data: bool
    pub positional: usize = 0
    pub named: usize = 0
    pub included_positional: usize = 0
    pub shared: List[(string, *dyn Inspectable)]
    pub self_ref: SelfRef
```

What the compiler tells a template about one variant.

### `VariantInfo.name`

```hd
pub name: string
```

The variant's name.

### `VariantInfo.index`

```hd
pub index: usize
```

The variant's index in its enum.

### `VariantInfo.facts`

```hd
pub facts: Facts
```

The variant's facts.

### `VariantInfo.doc`

```hd
pub doc: string?
```

The variant's doc comment, in `.Some`, or `.None`.

### `VariantInfo.type_doc`

```hd
pub type_doc: string? = .None
```

The owning type's documentation, identical for all its variants.

### `VariantInfo.of_data`

```hd
pub of_data: bool
```

Whether the variant belongs to a data type.

### `VariantInfo.positional`

```hd
pub positional: usize = 0
```

The variant's number of positional payload members.

### `VariantInfo.named`

```hd
pub named: usize = 0
```

The variant's number of named payload members.

### `VariantInfo.included_positional`

```hd
pub included_positional: usize = 0
```

The positional payload members included in this derivation's view.

### `VariantInfo.shared`

```hd
pub shared: List[(string, *dyn Inspectable)]
```

The facts the variants share.

### `VariantInfo.self_ref`

```hd
pub self_ref: SelfRef
```

How the variant's fields refer to the type being derived, which the compiler computes.

## `FieldRecord`

```hd
pub struct FieldRecord[HdS, HdF]:
    pub info: Member
    # private fields omitted
```

What a member's handle refers to: its `std.meta.Member` information plus the calls a template needs.

### `FieldRecord.info`

```hd
pub info: Member
```

The member's information.

### `FieldRecord.get`

```hd
pub fn get['a](&self, s: &'a HdS) -> &'a HdF
```

Reads the member's value from `s`.

### `FieldRecord.has_default`

```hd
pub fn has_default(&self) -> bool
```

Whether the member has a default value.

### `FieldRecord.default`

```hd
pub fn default(&self) -> HdF?
```

The member's default value, in `.Some`, or `.None`.

### `FieldRecord.fact`

```hd
pub fn fact[HdM < Copy & Inspectable](&self) -> HdM?
```

The member's fact whose concrete type is `HdM`, or `.None`.

- `impl PathField for FieldRecord[S, F]`

## `VariantRecord`

```hd
pub struct VariantRecord[HdS]:
    pub info: VariantInfo
    # private fields omitted
```

What a variant's handle refers to: its `std.meta.VariantInfo` plus the check that a value holds it.

### `VariantRecord.info`

```hd
pub info: VariantInfo
```

The variant's information.

### `VariantRecord.holds`

```hd
pub fn holds(&self, s: &HdS) -> bool
```

Whether `s` holds this variant.

## `KeyRecord`

```hd
pub struct KeyRecord[HdS]:
    pub info: Member
    # private fields omitted
```

What a member's key refers to: the member's information and target type.

## `MembersRecord`

```hd
pub struct MembersRecord[HdS]:
    pub infos: List[Member]
    # private fields omitted
```

What a member directory refers to: the members, which a template looks up by position or by a match.

### `MembersRecord.infos`

```hd
pub infos: List[Member]
```

The members' information, in order.

### `MembersRecord.id`

```hd
pub fn id(&self) -> usize
```

The directory's id: one `usize` per member directory in the program, the same at every use of it, which a reader keys its per-type tables by.

### `MembersRecord.at`

```hd
pub fn at(&self, position: usize) -> Key[HdS]?
```

The key of the member at `position`, or `.None`.

### `MembersRecord.find`

```hd
pub fn find(&self, matches: fn(Member) -> bool) -> Key[HdS]?
```

The key of the first member that `matches` accepts, or `.None`.

## `FillsDefaults`

```hd
pub struct FillsDefaults
```

A source implementation's fact: `build` fills each member that declares a default from that default.

**Fact type.**

```hd
@annotate(.Impl)
```

A value of this type is a fact: it annotates `impl` blocks, written as a decorator on the target. Its values are not checked against the target's type.

## `Skips`

```hd
pub struct Skips[F]
```

A walker's, describer's, or source's fact: a member that carries a fact of type `F` is omitted.

**Fact type.**

```hd
@annotate(.Impl)
```

A value of this type is a fact: it annotates `impl` blocks, written as a decorator on the target. Its values are not checked against the target's type.

## `Location`

```hd
pub struct Location:
    pub file: string
    pub line: u32
    pub column: u32
    # private fields omitted
```

Where a call begins in source: the file as diagnostics name it, and the 1-based line and column.

`Location::caller()` inside a `@track_caller` function gives the location of
its call.


### `Location.caller`

```hd
pub fn caller() -> Location
```

Returns the location of the call of the enclosing `@track_caller` function.


### `Location.caller_args`

```hd
pub fn caller_args() -> List[CallArg]
```

The source text and span of each argument of the call of the
enclosing `@track_caller` function; empty when they are unknown.

### `Location.in_root_package`

```hd
pub fn in_root_package(self) -> bool
```

Tells whether the call site is in the user's own package, not a dependency.


## `CallArg`

```hd
pub struct CallArg:
    pub text: string
    pub start: Location
    pub end: Location
    pub name: string?
```

One argument of a call: its source text, where it starts and ends, and
its name when it is a named argument.

### `CallArg.name`

```hd
pub name: string?
```

The argument's name when it is passed by name, as `limit` in
`fetch(limit: 10)`; `none` for a positional argument.

## `Cold`

```hd
pub struct Cold
```

Marks a function unlikely to be called: never copied, and called through
the function table.

## `Target`

```hd
pub enum Target:
    Fn
    Data
    Enum
    Newtype
    Field
    Variant
    Param
    Trait
    Impl
    Method
```

The kind of declaration a fact value may be attached to.

- `impl Debug for Target` (derived)

## `SelfRef`

```hd
pub enum SelfRef:
    Absent
    Optional
    Required
```

How a member or variant refers to the type being derived: `Absent`, `Optional`, or `Required`.

- `impl Debug for SelfRef` (derived)

## `InlineHint`

```hd
pub enum InlineHint:
    Auto
    Always
    Never
```

How the compiler copies calls of a function: `.Auto` prefers a copy,
`.Always` asks for one at every call, `.Never` copies none.

## `Marker`

```hd
pub trait Marker
```

A trait with no members that says what may cross into one kind of domain.

A trait that names it as a supertrait is a marker; `std.meta.Send`, `std.meta.Sync` and `std.meta.Wire`
are the standard ones.


## `Send`

```hd
pub trait Send < Marker
```

A value that may be moved or lent to another thread of the same memory.

The compiler checks it for `std.thread` closures and `Handle` results.


## `Sync`

```hd
pub trait Sync < Marker
```

A value that threads may read at once, because it holds no counted buffer.


## `Wire`

```hd
pub trait Wire < Marker
```

A value that may cross into separate memory as a self-contained tree.


## `Inspectable`

```hd
pub trait Inspectable:
    fn runtime_type(&self) -> TypeId
```

A type with a runtime identity; the compiler supplies it for every type.

It is sealed. `std.meta.Inspectable.runtime_type` returns the `std.meta.TypeId`, and a `&dyn Inspectable`
can be turned back into the real type with `dyn.downcast_ref` and `dyn.downcast_mut`.


## `Walker`

```hd
pub trait Walker[S, 's]:
    type Error
    fn data_variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn data_member[F](&mut self, h: Field[S, F], value: &'s F) -> Result[void, Self::Error]
    fn member[F](&mut self, h: Field[S, F], value: &'s F) -> Result[void, Self::Error]
    fn rest[T](&mut self, h: Field[S, List[T]], items: &'s List[T]) -> Result[void, Self::Error]
```

The protocol that walks a value variant and member by member.

## `Describer`

```hd
pub trait Describer[S]:
    type Error
    fn variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn member[F](&mut self, h: Field[S, F]) -> Result[void, Self::Error]
```

The protocol that describes a type variant and member by member, without a value.

## `Source`

```hd
pub trait Source[S]:
    type Error
    fn data_variant(&mut self, choice: Variant[S]) -> Result[Variant[S], Self::Error]
    fn variant(&mut self, choices: &List[Variant[S]]) -> Result[Variant[S], Self::Error]
    fn next(&mut self, members: Members[S]) -> Result[Key[S]?, Self::Error]
    fn data_member[F](&mut self, h: Field[S, F], previous: F?) -> Result[F, Self::Error]
    fn member[F](&mut self, h: Field[S, F], previous: F?) -> Result[F, Self::Error]
    fn missing[F](&mut self, h: Field[S, F]) -> Result[F, Self::Error]
```

The protocol that builds a value: it chooses a variant and supplies each member.

## `Field`

```hd
pub type Field[HdS, HdF] = *FieldRecord[HdS, HdF]
```

A handle to one member of a type. Use `field.get(value)` to borrow
that member from `value`. The `std.meta.FieldRecord` holds its `std.meta.Member` information.

## `Variant`

```hd
pub type Variant[HdS] = *VariantRecord[HdS]
```

A variant's handle: a reference to its `std.meta.VariantRecord`, which holds its `std.meta.VariantInfo` plus the check that a value holds it.

## `Key`

```hd
pub type Key[HdS] = *KeyRecord[HdS]
```

A found member's key: a reference to its `std.meta.KeyRecord`.

## `Members`

```hd
pub type Members[HdS] = *MembersRecord[HdS]
```

The members of the type being derived: a reference to their `std.meta.MembersRecord`.

## `facts_of`

```hd
pub fn facts_of[F](f: F) -> Facts
```

The facts attached to the module-level function `f`; a compiler intrinsic.

## `annotate`

```hd
pub fn annotate[T = &dyn Any](kinds...: List[Target]) -> Annotate
```

The `@annotate` decorator: it limits a fact type to targets of the listed kinds.

Write `@annotate(.Field)` on a struct to make it a fact that can be attached
only to fields.


## `fills_defaults`

```hd
pub fn fills_defaults() -> FillsDefaults
```

Marks a source implementation whose `build` fills each member that declares a default from it.

## `skips`

```hd
pub fn skips[F]() -> Skips[F]
```

Marks a walker, describer, or source implementation that omits each member carrying a fact of type `F`.

## `inline`

```hd
pub fn inline(hint: InlineHint = .Auto) -> InlineHint
```

The `@inline` decorator: a bare `@inline` is `@inline(.Auto)`.

## `cold`

```hd
pub fn cold() -> Cold
```

The `@cold` decorator.
