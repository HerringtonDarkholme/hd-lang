# Module `std.meta`

What the compiler knows about code: domain markers, function facts, type identity and derivation.

## Structs

- [`Annotate`](#Annotate)
- [`TypeId`](#TypeId): The runtime identity of an inspectable type.
- [`Facts`](#Facts): The facts attached to one type, member, variant, or module-level function, in source order.
- [`Member`](#Member): What the compiler tells a template about one member: name, position, facts, doc comment, and shape.
- [`VariantInfo`](#VariantInfo): What the compiler tells a template about one variant.
- [`FieldRecord`](#FieldRecord): What a member's handle refers to: its `Member` information plus the calls a template needs.
- [`VariantRecord`](#VariantRecord): What a variant's handle refers to: its `VariantInfo` plus the check that a value holds it.
- [`KeyRecord`](#KeyRecord): What a member's key refers to: the member's information and target type.
- [`MembersRecord`](#MembersRecord): What a member directory refers to: the members, which a template looks up by position or by a match.
- [`FillsDefaults`](#FillsDefaults): A source implementation's fact: `build` fills each member that declares a default from that default.
- [`Skips`](#Skips): A walker's, describer's, or source's fact: a member that carries a fact of type `F` is omitted.
- [`Location`](#Location): Where a call begins in source: the file as diagnostics name it, and the 1-based line and column, counted in characters.
- [`CallArg`](#CallArg): One argument of a call: its source text, where it starts and ends, and its name when it is a named argument.
- `Cold`: Marks a function unlikely to be called: never copied, and called through the function table.

## Enums

- [`Target`](#Target): The kind of declaration a fact value may be attached to.
- [`SelfRef`](#SelfRef): How a member or variant refers to the type being derived: `Absent`, `Optional`, or `Required`.
- `InlineHint`: How the compiler copies calls of a function: `.Auto` prefers a copy, `.Always` asks for one at every call, `.Never` copies none.

## Traits

- [`Marker`](#Marker): A trait with no members that says what may cross into one kind of domain.
- [`Send`](#Send): A value that may be copied, moved or lent to another thread of the same memory.
- [`Sync`](#Sync): A value that threads may read at once: it holds no counted buffer, so reading it changes no count.
- [`Wire`](#Wire): A value that crosses into separate memory as a self-contained tree.
- [`Inspectable`](#Inspectable): The sealed trait of types with a runtime identity, which the compiler supplies.
- [`Walker`](#Walker): The protocol that walks a value variant and member by member.
- [`Describer`](#Describer): The protocol that describes a type variant and member by member, without a value.
- [`Source`](#Source): The protocol that builds a value: it chooses a variant and supplies each member.

## Type Aliases

- [`Field`](#Field): A member's handle: a reference to its `FieldRecord`, which holds its `Member` information plus the calls a template needs.
- [`Variant`](#Variant): A variant's handle: a reference to its `VariantRecord`, which holds its `VariantInfo` plus the check that a value holds it.
- [`Key`](#Key): A found member's key: a reference to its `KeyRecord`.
- [`Members`](#Members): The members of the type being derived: a reference to their `MembersRecord`.

## Functions

- [`facts_of`](#facts_of): The facts attached to the module-level function `f`; a compiler intrinsic.
- [`annotate`](#annotate): The `@annotate` decorator: it attaches an `Annotate` fact listing the target `kinds`.
- [`fills_defaults`](#fills_defaults): Marks a source implementation whose `build` fills each member that declares a default from it.
- [`skips`](#skips): Marks a walker, describer, or source implementation that omits each member carrying a fact of type `F`.
- `inline`: The `@inline` decorator: a bare `@inline` is `@inline(.Auto)`.
- `cold`: The `@cold` decorator.

<a id="Marker"></a>
## `Marker`

```hd
pub trait Marker
```

A trait with no members that says what may cross into one kind of domain.
A trait that names it as a supertrait is a marker.
See [module.marker.definition](spec/lang/10-modules.md#r-module.marker.definition).

<a id="Send"></a>
## `Send`

```hd
pub trait Send < Marker
```

A value that may be copied, moved or lent to another thread of the same memory.
See [module.marker.send](spec/lang/10-modules.md#r-module.marker.send).

<a id="Sync"></a>
## `Sync`

```hd
pub trait Sync < Marker
```

A value that threads may read at once: it holds no counted buffer, so
reading it changes no count.
See [module.marker.sync](spec/lang/10-modules.md#r-module.marker.sync).

<a id="Wire"></a>
## `Wire`

```hd
pub trait Wire < Marker
```

A value that crosses into separate memory as a self-contained tree.
See [module.marker.wire](spec/lang/10-modules.md#r-module.marker.wire).

<a id="facts_of"></a>
## `facts_of`

```hd
pub fn facts_of[F](f: F) -> Facts
```

The facts attached to the module-level function `f`; a compiler intrinsic.
See [annot.facts-of.declared](spec/lang/14-annotations.md#r-annot.facts-of.declared).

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
See [annot.target.declarations](spec/lang/14-annotations.md#r-annot.target.declarations).

<a id="Annotate"></a>
## `Annotate`

```hd
pub struct Annotate:
    pub kinds: List[Target]
```

<a id="Annotate.kinds"></a>
### `Annotate.kinds`

```hd
pub kinds: List[Target]
```

The target kinds the fact type allows.
See [annot.target.declarations](spec/lang/14-annotations.md#r-annot.target.declarations).

<a id="annotate"></a>
## `annotate`

```hd
pub fn annotate[T = &dyn Any](kinds...: List[Target]) -> Annotate
```

The `@annotate` decorator: it attaches an `Annotate` fact listing the target `kinds`.
See [annot.target.declarations](spec/lang/14-annotations.md#r-annot.target.declarations).

<a id="Inspectable"></a>
## `Inspectable`

```hd
pub trait Inspectable:
    fn runtime_type(&self) -> TypeId
```

The sealed trait of types with a runtime identity, which the compiler supplies.
See [module.prelude.inspect-reference-api](spec/lang/10-modules.md#r-module.prelude.inspect-reference-api).

<a id="TypeId"></a>
## `TypeId`

```hd
pub struct TypeId:
    # private fields omitted
```

The runtime identity of an inspectable type.
See [module.prelude.inspect-reference-api](spec/lang/10-modules.md#r-module.prelude.inspect-reference-api).

<a id="TypeId.of"></a>
### `TypeId.of`

```hd
pub fn of[T < Inspectable]() -> TypeId
```

The `TypeId` of `T`.

<a id="Facts"></a>
## `Facts`

```hd
pub struct Facts:
    pub items: *List[*dyn Inspectable]
```

The facts attached to one type, member, variant, or module-level function, in source order.
See [annot.structure.reference-facts](spec/lang/14-annotations.md#r-annot.structure.reference-facts).

<a id="Facts.items"></a>
### `Facts.items`

```hd
pub items: *List[*dyn Inspectable]
```

The fact values, shared by every copy of this `Facts`.
See [annot.structure.reference-facts](spec/lang/14-annotations.md#r-annot.structure.reference-facts).

<a id="Facts.find"></a>
### `Facts.find`

```hd
pub fn find[F < Copy & Inspectable](&self) -> F?
```

Returns the fact whose concrete type is `F`, or `.None`.
See [annot.structure.find-exact](spec/lang/14-annotations.md#r-annot.structure.find-exact).

<a id="Facts.find_ref"></a>
### `Facts.find_ref`

```hd
pub fn find_ref[F < Inspectable](&self) -> (&F)?
```

Returns a reference to the fact whose concrete type is `F`, or `.None`.
See [annot.structure.find-exact](spec/lang/14-annotations.md#r-annot.structure.find-exact).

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
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Member.name"></a>
### `Member.name`

```hd
pub name: string
```

The member's declared name.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Member.position"></a>
### `Member.position`

```hd
pub position: usize
```

The member's position in its type.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Member.facts"></a>
### `Member.facts`

```hd
pub facts: Facts
```

The member's facts.
See [annot.structure.reference-facts](spec/lang/14-annotations.md#r-annot.structure.reference-facts).

<a id="Member.doc"></a>
### `Member.doc`

```hd
pub doc: string?
```

The member's doc comment, in `.Some`, or `.None`.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Member.embedded"></a>
### `Member.embedded`

```hd
pub embedded: bool
```

Whether the member is embedded.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Member.positional"></a>
### `Member.positional`

```hd
pub positional: bool
```

Whether the member is positional.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Member.self_ref"></a>
### `Member.self_ref`

```hd
pub self_ref: SelfRef
```

How the member's type refers to the type being derived, which the compiler computes.
See [annot.structure.self-ref-field](spec/lang/14-annotations.md#r-annot.structure.self-ref-field).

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
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantInfo.name"></a>
### `VariantInfo.name`

```hd
pub name: string
```

The variant's name.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantInfo.index"></a>
### `VariantInfo.index`

```hd
pub index: usize
```

The variant's index in its enum.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantInfo.facts"></a>
### `VariantInfo.facts`

```hd
pub facts: Facts
```

The variant's facts.
See [annot.structure.reference-facts](spec/lang/14-annotations.md#r-annot.structure.reference-facts).

<a id="VariantInfo.doc"></a>
### `VariantInfo.doc`

```hd
pub doc: string?
```

The variant's doc comment, in `.Some`, or `.None`.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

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
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantInfo.positional"></a>
### `VariantInfo.positional`

```hd
pub positional: usize = 0
```

The variant's number of positional payload members.
See [annot.variant.member-counts](spec/lang/14-annotations.md#r-annot.variant.member-counts).

<a id="VariantInfo.named"></a>
### `VariantInfo.named`

```hd
pub named: usize = 0
```

The variant's number of named payload members.
See [annot.variant.member-counts](spec/lang/14-annotations.md#r-annot.variant.member-counts).

<a id="VariantInfo.included_positional"></a>
### `VariantInfo.included_positional`

```hd
pub included_positional: usize = 0
```

The positional payload members included in this derivation's view.
See [annot.variant.included-positional](spec/lang/14-annotations.md#r-annot.variant.included-positional).

<a id="VariantInfo.shared"></a>
### `VariantInfo.shared`

```hd
pub shared: List[(string, *dyn Inspectable)]
```

The facts the variants share.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantInfo.self_ref"></a>
### `VariantInfo.self_ref`

```hd
pub self_ref: SelfRef
```

How the variant's fields refer to the type being derived, which the compiler computes.
See [annot.structure.self-ref-field](spec/lang/14-annotations.md#r-annot.structure.self-ref-field).

<a id="SelfRef"></a>
## `SelfRef`

```hd
pub enum SelfRef:
    Absent
    Optional
    Required
```

How a member or variant refers to the type being derived: `Absent`, `Optional`, or `Required`.
See [annot.structure.self-ref-enum](spec/lang/14-annotations.md#r-annot.structure.self-ref-enum).

<a id="Field"></a>
## `Field`

```hd
pub type Field[HdS, HdF] = *FieldRecord[HdS, HdF]
```

A member's handle: a reference to its `FieldRecord`, which holds its `Member` information plus the calls a template needs.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FieldRecord"></a>
## `FieldRecord`

```hd
pub struct FieldRecord[HdS, HdF]:
    pub info: Member
    # private fields omitted
```

What a member's handle refers to: its `Member` information plus the calls a template needs.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FieldRecord.info"></a>
### `FieldRecord.info`

```hd
pub info: Member
```

The member's information.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FieldRecord.get"></a>
### `FieldRecord.get`

```hd
pub fn get['a](&self, s: &'a HdS) -> &'a HdF
```

Reads the member's value from `s`.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FieldRecord.has_default"></a>
### `FieldRecord.has_default`

```hd
pub fn has_default(&self) -> bool
```

Whether the member has a default value.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FieldRecord.default"></a>
### `FieldRecord.default`

```hd
pub fn default(&self) -> HdF?
```

The member's default value, in `.Some`, or `.None`.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FieldRecord.fact"></a>
### `FieldRecord.fact`

```hd
pub fn fact[HdM < Copy & Inspectable](&self) -> HdM?
```

The member's fact whose concrete type is `HdM`, or `.None`.
See [annot.structure.find-exact](spec/lang/14-annotations.md#r-annot.structure.find-exact).

<a id="Variant"></a>
## `Variant`

```hd
pub type Variant[HdS] = *VariantRecord[HdS]
```

A variant's handle: a reference to its `VariantRecord`, which holds its `VariantInfo` plus the check that a value holds it.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantRecord"></a>
## `VariantRecord`

```hd
pub struct VariantRecord[HdS]:
    pub info: VariantInfo
    # private fields omitted
```

What a variant's handle refers to: its `VariantInfo` plus the check that a value holds it.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantRecord.info"></a>
### `VariantRecord.info`

```hd
pub info: VariantInfo
```

The variant's information.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="VariantRecord.holds"></a>
### `VariantRecord.holds`

```hd
pub fn holds(&self, s: &HdS) -> bool
```

Whether `s` holds this variant.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Key"></a>
## `Key`

```hd
pub type Key[HdS] = *KeyRecord[HdS]
```

A found member's key: a reference to its `KeyRecord`.
See [annot.structure.members.key-entry](spec/lang/14-annotations.md#r-annot.structure.members.key-entry).

<a id="KeyRecord"></a>
## `KeyRecord`

```hd
pub struct KeyRecord[HdS]:
    pub info: Member
    # private fields omitted
```

What a member's key refers to: the member's information and target type.
See [annot.structure.members.key-entry](spec/lang/14-annotations.md#r-annot.structure.members.key-entry).

<a id="Members"></a>
## `Members`

```hd
pub type Members[HdS] = *MembersRecord[HdS]
```

The members of the type being derived: a reference to their `MembersRecord`.
See [annot.structure.members.at-option](spec/lang/14-annotations.md#r-annot.structure.members.at-option).

<a id="MembersRecord"></a>
## `MembersRecord`

```hd
pub struct MembersRecord[HdS]:
    pub infos: List[Member]
    # private fields omitted
```

What a member directory refers to: the members, which a template looks up by position or by a match.
See [annot.structure.members.at-option](spec/lang/14-annotations.md#r-annot.structure.members.at-option).

<a id="MembersRecord.infos"></a>
### `MembersRecord.infos`

```hd
pub infos: List[Member]
```

The members' information, in order.
See [annot.structure.members.at-option](spec/lang/14-annotations.md#r-annot.structure.members.at-option).

<a id="MembersRecord.id"></a>
### `MembersRecord.id`

```hd
pub fn id(&self) -> usize
```

The directory's id: one `usize` per member directory in the program, the same at every use of it, which a reader keys its per-type tables by.
See [annot.structure.members.id](spec/lang/14-annotations.md#r-annot.structure.members.id).

<a id="MembersRecord.at"></a>
### `MembersRecord.at`

```hd
pub fn at(&self, position: usize) -> Key[HdS]?
```

The key of the member at `position`, or `.None`.
See [annot.structure.members.at-option](spec/lang/14-annotations.md#r-annot.structure.members.at-option).

<a id="MembersRecord.find"></a>
### `MembersRecord.find`

```hd
pub fn find(&self, matches: fn(Member) -> bool) -> Key[HdS]?
```

The key of the first member that `matches` accepts, or `.None`.
See [annot.structure.members.find-option](spec/lang/14-annotations.md#r-annot.structure.members.find-option).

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
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="Describer"></a>
## `Describer`

```hd
pub trait Describer[S]:
    type Error
    fn variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn member[F](&mut self, h: Field[S, F]) -> Result[void, Self::Error]
```

The protocol that describes a type variant and member by member, without a value.
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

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
See [annot.structure.decl](spec/lang/14-annotations.md#r-annot.structure.decl).

<a id="FillsDefaults"></a>
## `FillsDefaults`

```hd
pub struct FillsDefaults
```

A source implementation's fact: `build` fills each member that declares a default from that default.
See [annot.impl-fact.fills-defaults](spec/lang/14-annotations.md#r-annot.impl-fact.fills-defaults).

<a id="fills_defaults"></a>
## `fills_defaults`

```hd
pub fn fills_defaults() -> FillsDefaults
```

Marks a source implementation whose `build` fills each member that declares a default from it.
See [annot.impl-fact.fills-defaults.decl](spec/lang/14-annotations.md#r-annot.impl-fact.fills-defaults.decl).

<a id="Skips"></a>
## `Skips`

```hd
pub struct Skips[F]
```

A walker's, describer's, or source's fact: a member that carries a fact of type `F` is omitted.
See [annot.impl-fact.skips](spec/lang/14-annotations.md#r-annot.impl-fact.skips).

<a id="skips"></a>
## `skips`

```hd
pub fn skips[F]() -> Skips[F]
```

Marks a walker, describer, or source implementation that omits each member carrying a fact of type `F`.
See [annot.impl-fact.skips.decl](spec/lang/14-annotations.md#r-annot.impl-fact.skips.decl).

<a id="Location"></a>
## `Location`

```hd
pub struct Location:
    pub file: string
    pub line: u32
    pub column: u32
    # private fields omitted
```

Where a call begins in source: the file as diagnostics name it, and the
1-based line and column, counted in characters.
See [fn.caller.location](spec/lang/07-functions.md#r-fn.caller.location).

<a id="Location.caller"></a>
### `Location.caller`

```hd
pub fn caller() -> Location
```

The location of the call of the enclosing `@track_caller` function.
See [fn.caller.accessor.location](spec/lang/07-functions.md#r-fn.caller.accessor.location).

<a id="Location.caller_args"></a>
### `Location.caller_args`

```hd
pub fn caller_args() -> List[CallArg]
```

The source text and span of each argument of the call of the
enclosing `@track_caller` function; empty when they are unknown.
See [fn.caller.accessor.args](spec/lang/07-functions.md#r-fn.caller.accessor.args).

<a id="Location.in_root_package"></a>
### `Location.in_root_package`

```hd
pub fn in_root_package(self) -> bool
```

Whether the call site is in the user's own code.
See [fn.caller.root-package](spec/lang/07-functions.md#r-fn.caller.root-package).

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
See [fn.caller.accessor.args](spec/lang/07-functions.md#r-fn.caller.accessor.args).

<a id="CallArg.name"></a>
### `CallArg.name`

```hd
pub name: string?
```

See [fn.caller.accessor.args.name](spec/lang/07-functions.md#r-fn.caller.accessor.args.name).

