# Module `std.meta`

Inspect runtime types, locate callers and work with compiler metadata.

## Checking a runtime type

Most programs never need this module. To test the type behind a trait
object, use [`Inspectable`] and [`TypeId`] for runtime identity.
[`dyn.downcast_ref`] recovers a reference to the concrete type from
a `&dyn Inspectable`.

## Writing libraries

- The compiler checks [`Send`], [`Sync`] and [`Wire`] to determine what
  may cross between threads or memories.
- In a `@track_caller` function, `Location::caller` reports the call
  site. This is how `assert_equal` and `dbg` report their caller's line.

## Writing derive templates

Use [`Facts`], [`Member`], [`Variant`], [`Walker`], [`Source`] and [`annotate`]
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

<a id="Annotate"></a>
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

<a id="Annotate.kinds"></a>
### `Annotate.kinds`

```hd
pub kinds: List[Target]
```

The target kinds the fact type allows.

<a id="TypeId"></a>
## `TypeId`

```hd
pub struct TypeId:
    # private fields omitted
```

The runtime identity of a type.

Two `TypeId`s are equal when they name the same type. Get one with
`TypeId::of::[T]()` or from a value with [`Inspectable.runtime_type`].

### Examples

```hd
use std.meta.TypeId

assert(TypeId::of::[i32]() == TypeId::of::[i32]())
assert(TypeId::of::[i32]() != TypeId::of::[string]())
```

`impl TypeId`

<h3 id="TypeId.of"><code>pub fn of[T &lt; Inspectable]() -&gt; TypeId</code></h3>

Returns the [`TypeId`] of `T`.


<a id="Facts"></a>
## `Facts`

```hd
pub struct Facts:
    pub items: *List[*dyn Inspectable]
```

The facts attached to one type, member, variant, or module-level function, in source order.

<a id="Facts.items"></a>
### `Facts.items`

```hd
pub items: *List[*dyn Inspectable]
```

The fact values, shared by every copy of this [`Facts`].

`impl Facts`

<h3 id="Facts.find"><code>pub fn find[F &lt; Copy &amp; Inspectable](&amp;self) -&gt; F?</code></h3>

Returns the fact whose concrete type is `F`, or `.None`.

<h3 id="Facts.find_ref"><code>pub fn find_ref[F &lt; Inspectable](&amp;self) -&gt; (&amp;F)?</code></h3>

Returns a reference to the fact whose concrete type is `F`, or `.None`.

<a id="Member"></a>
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

<a id="Member.name"></a>
### `Member.name`

```hd
pub name: string
```

The member's declared name.

<a id="Member.position"></a>
### `Member.position`

```hd
pub position: usize
```

The member's position in its type.

<a id="Member.facts"></a>
### `Member.facts`

```hd
pub facts: Facts
```

The member's facts.

<a id="Member.doc"></a>
### `Member.doc`

```hd
pub doc: string?
```

The member's doc comment, in `.Some`, or `.None`.

<a id="Member.embedded"></a>
### `Member.embedded`

```hd
pub embedded: bool
```

Whether the member is embedded.

<a id="Member.positional"></a>
### `Member.positional`

```hd
pub positional: bool
```

Whether the member is positional.

<a id="Member.self_ref"></a>
### `Member.self_ref`

```hd
pub self_ref: SelfRef
```

How the member's type refers to the type being derived, which the compiler computes.

<a id="VariantInfo"></a>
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

<a id="VariantInfo.name"></a>
### `VariantInfo.name`

```hd
pub name: string
```

The variant's name.

<a id="VariantInfo.index"></a>
### `VariantInfo.index`

```hd
pub index: usize
```

The variant's index in its enum.

<a id="VariantInfo.facts"></a>
### `VariantInfo.facts`

```hd
pub facts: Facts
```

The variant's facts.

<a id="VariantInfo.doc"></a>
### `VariantInfo.doc`

```hd
pub doc: string?
```

The variant's doc comment, in `.Some`, or `.None`.

<a id="VariantInfo.type_doc"></a>
### `VariantInfo.type_doc`

```hd
pub type_doc: string? = .None
```

The owning type's documentation, identical for all its variants.

<a id="VariantInfo.of_data"></a>
### `VariantInfo.of_data`

```hd
pub of_data: bool
```

Whether the variant belongs to a data type.

<a id="VariantInfo.positional"></a>
### `VariantInfo.positional`

```hd
pub positional: usize = 0
```

The variant's number of positional payload members.

<a id="VariantInfo.named"></a>
### `VariantInfo.named`

```hd
pub named: usize = 0
```

The variant's number of named payload members.

<a id="VariantInfo.included_positional"></a>
### `VariantInfo.included_positional`

```hd
pub included_positional: usize = 0
```

The positional payload members included in this derivation's view.

<a id="VariantInfo.shared"></a>
### `VariantInfo.shared`

```hd
pub shared: List[(string, *dyn Inspectable)]
```

The facts the variants share.

<a id="VariantInfo.self_ref"></a>
### `VariantInfo.self_ref`

```hd
pub self_ref: SelfRef
```

How the variant's fields refer to the type being derived, which the compiler computes.

<a id="FieldRecord"></a>
## `FieldRecord`

```hd
pub struct FieldRecord[HdS, HdF]:
    pub info: Member
    # private fields omitted
```

What a member's handle refers to: its [`Member`] information plus the calls a template needs.

<a id="FieldRecord.info"></a>
### `FieldRecord.info`

```hd
pub info: Member
```

The member's information.

`impl[HdS, HdF] FieldRecord[HdS, HdF]`

<h3 id="FieldRecord.get"><code>pub fn get['a](&amp;self, s: &amp;'a HdS) -&gt; &amp;'a HdF</code></h3>

Reads the member's value from `s`.

<h3 id="FieldRecord.has_default"><code>pub fn has_default(&amp;self) -&gt; bool</code></h3>

Whether the member has a default value.

<h3 id="FieldRecord.default"><code>pub fn default(&amp;self) -&gt; HdF?</code></h3>

The member's default value, in `.Some`, or `.None`.

<h3 id="FieldRecord.fact"><code>pub fn fact[HdM &lt; Copy &amp; Inspectable](&amp;self) -&gt; HdM?</code></h3>

The member's fact whose concrete type is `HdM`, or `.None`.

<a id="VariantRecord"></a>
## `VariantRecord`

```hd
pub struct VariantRecord[HdS]:
    pub info: VariantInfo
    # private fields omitted
```

What a variant's handle refers to: its [`VariantInfo`] plus the check that a value holds it.

<a id="VariantRecord.info"></a>
### `VariantRecord.info`

```hd
pub info: VariantInfo
```

The variant's information.

`impl[HdS] VariantRecord[HdS]`

<h3 id="VariantRecord.holds"><code>pub fn holds(&amp;self, s: &amp;HdS) -&gt; bool</code></h3>

Whether `s` holds this variant.

<a id="KeyRecord"></a>
## `KeyRecord`

```hd
pub struct KeyRecord[HdS]:
    pub info: Member
    # private fields omitted
```

What a member's key refers to: the member's information and target type.

<a id="MembersRecord"></a>
## `MembersRecord`

```hd
pub struct MembersRecord[HdS]:
    pub infos: List[Member]
    # private fields omitted
```

What a member directory refers to: the members, which a template looks up by position or by a match.

<a id="MembersRecord.infos"></a>
### `MembersRecord.infos`

```hd
pub infos: List[Member]
```

The members' information, in order.

`impl[HdS] MembersRecord[HdS]`

<h3 id="MembersRecord.id"><code>pub fn id(&amp;self) -&gt; usize</code></h3>

The directory's id: one `usize` per member directory in the program, the same at every use of it, which a reader keys its per-type tables by.

<h3 id="MembersRecord.at"><code>pub fn at(&amp;self, position: usize) -&gt; Key[HdS]?</code></h3>

The key of the member at `position`, or `.None`.

<h3 id="MembersRecord.find"><code>pub fn find(&amp;self, matches: fn(Member) -&gt; bool) -&gt; Key[HdS]?</code></h3>

The key of the first member that `matches` accepts, or `.None`.

<a id="FillsDefaults"></a>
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

<a id="Skips"></a>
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

<a id="Location"></a>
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


`impl Location`

<h3 id="Location.caller"><code>pub fn caller() -&gt; Location</code></h3>

Returns the location of the call of the enclosing `@track_caller` function.


<h3 id="Location.caller_args"><code>pub fn caller_args() -&gt; List[CallArg]</code></h3>

The source text and span of each argument of the call of the
enclosing `@track_caller` function; empty when they are unknown.

<h3 id="Location.in_root_package"><code>pub fn in_root_package(self) -&gt; bool</code></h3>

Tells whether the call site is in the user's own package, not a dependency.


<a id="CallArg"></a>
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

<a id="CallArg.name"></a>
### `CallArg.name`

```hd
pub name: string?
```

The argument's name when it is passed by name, as `limit` in
`fetch(limit: 10)`; `none` for a positional argument.

<a id="Target"></a>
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

<a id="SelfRef"></a>
## `SelfRef`

```hd
pub enum SelfRef:
    Absent
    Optional
    Required
```

How a member or variant refers to the type being derived: `Absent`, `Optional`, or `Required`.

<a id="Marker"></a>
## `Marker`

```hd
pub trait Marker
```

A trait with no members that says what may cross into one kind of domain.

A trait that names it as a supertrait is a marker; [`Send`], [`Sync`] and [`Wire`]
are the standard ones.


<a id="Send"></a>
## `Send`

```hd
pub trait Send < Marker
```

A value that may be moved or lent to another thread of the same memory.

The compiler checks it for `std.thread` closures and `Handle` results.


<a id="Sync"></a>
## `Sync`

```hd
pub trait Sync < Marker
```

A value that threads may read at once, because it holds no counted buffer.


<a id="Wire"></a>
## `Wire`

```hd
pub trait Wire < Marker
```

A value that may cross into separate memory as a self-contained tree.


<a id="Inspectable"></a>
## `Inspectable`

```hd
pub trait Inspectable:
    fn runtime_type(&self) -> TypeId
```

A type with a runtime identity; the compiler supplies it for every type.

It is sealed. [`Inspectable.runtime_type`] returns the [`TypeId`], and a `&dyn Inspectable`
can be turned back into the real type with [`dyn.downcast_ref`] and [`dyn.downcast_mut`].


<h3 id="Inspectable.runtime_type"><code>fn runtime_type(&amp;self) -&gt; TypeId</code></h3>

<a id="Walker"></a>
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

<h3 id="Walker.Error"><code>type Error</code></h3>

<h3 id="Walker.data_variant"><code>fn data_variant(&amp;mut self, v: Variant[S]) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Walker.variant"><code>fn variant(&amp;mut self, v: Variant[S]) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Walker.data_member"><code>fn data_member[F](&amp;mut self, h: Field[S, F], value: &amp;'s F) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Walker.member"><code>fn member[F](&amp;mut self, h: Field[S, F], value: &amp;'s F) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Walker.rest"><code>fn rest[T](&amp;mut self, h: Field[S, List[T]], items: &amp;'s List[T]) -&gt; Result[void, Self::Error]</code></h3>

<a id="Describer"></a>
## `Describer`

```hd
pub trait Describer[S]:
    type Error
    fn variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn member[F](&mut self, h: Field[S, F]) -> Result[void, Self::Error]
```

The protocol that describes a type variant and member by member, without a value.

<h3 id="Describer.Error"><code>type Error</code></h3>

<h3 id="Describer.variant"><code>fn variant(&amp;mut self, v: Variant[S]) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Describer.member"><code>fn member[F](&amp;mut self, h: Field[S, F]) -&gt; Result[void, Self::Error]</code></h3>

<a id="Source"></a>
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

<h3 id="Source.Error"><code>type Error</code></h3>

<h3 id="Source.data_variant"><code>fn data_variant(&amp;mut self, choice: Variant[S]) -&gt; Result[Variant[S], Self::Error]</code></h3>

<h3 id="Source.variant"><code>fn variant(&amp;mut self, choices: &amp;List[Variant[S]]) -&gt; Result[Variant[S], Self::Error]</code></h3>

<h3 id="Source.next"><code>fn next(&amp;mut self, members: Members[S]) -&gt; Result[Key[S]?, Self::Error]</code></h3>

<h3 id="Source.data_member"><code>fn data_member[F](&amp;mut self, h: Field[S, F], previous: F?) -&gt; Result[F, Self::Error]</code></h3>

<h3 id="Source.member"><code>fn member[F](&amp;mut self, h: Field[S, F], previous: F?) -&gt; Result[F, Self::Error]</code></h3>

<h3 id="Source.missing"><code>fn missing[F](&amp;mut self, h: Field[S, F]) -&gt; Result[F, Self::Error]</code></h3>

<a id="Field"></a>
## `Field`

```hd
pub type Field[HdS, HdF] = *FieldRecord[HdS, HdF]
```

A handle to one member of a type. Use `field.get(value)` to borrow
that member from `value`. The [`FieldRecord`] holds its [`Member`] information.

<a id="Variant"></a>
## `Variant`

```hd
pub type Variant[HdS] = *VariantRecord[HdS]
```

A variant's handle: a reference to its [`VariantRecord`], which holds its [`VariantInfo`] plus the check that a value holds it.

<a id="Key"></a>
## `Key`

```hd
pub type Key[HdS] = *KeyRecord[HdS]
```

A found member's key: a reference to its [`KeyRecord`].

<a id="Members"></a>
## `Members`

```hd
pub type Members[HdS] = *MembersRecord[HdS]
```

The members of the type being derived: a reference to their [`MembersRecord`].

<a id="facts_of"></a>
## `facts_of`

```hd
pub fn facts_of[F](f: F) -> Facts
```

The facts attached to the module-level function `f`; a compiler intrinsic.

<a id="annotate"></a>
## `annotate`

```hd
pub fn annotate[T = &dyn Any](kinds...: List[Target]) -> Annotate
```

The `@annotate` decorator: it limits a fact type to targets of the listed kinds.

Write `@annotate(.Field)` on a struct to make it a fact that can be attached
only to fields.


<a id="fills_defaults"></a>
## `fills_defaults`

```hd
pub fn fills_defaults() -> FillsDefaults
```

Marks a source implementation whose `build` fills each member that declares a default from it.

<a id="skips"></a>
## `skips`

```hd
pub fn skips[F]() -> Skips[F]
```

Marks a walker, describer, or source implementation that omits each member carrying a fact of type `F`.

## Structs

- [`Cold`](https://herringtondarkholme.github.io/hd-lang/std/meta/struct.Cold.html): Marks a function unlikely to be called: never copied, and called through the function table.

## Enums

- [`InlineHint`](https://herringtondarkholme.github.io/hd-lang/std/meta/enum.InlineHint.html): How the compiler copies calls of a function: `.Auto` prefers a copy, `.Always` asks for one at every call, `.Never` copies none.

## Functions

- [`inline`](https://herringtondarkholme.github.io/hd-lang/std/meta/fn.inline.html): The `@inline` decorator: a bare `@inline` is `@inline(.Auto)`.
- [`cold`](https://herringtondarkholme.github.io/hd-lang/std/meta/fn.cold.html): The `@cold` decorator.

Reference: [std.meta](https://herringtondarkholme.github.io/hd-lang/std/meta.html)
