# Module `std.meta`

Inspect runtime types, locate callers and work with compiler metadata.

std.meta.Marker  pub trait Marker  A trait with no members that says what may cross into one kind of domain.
std.meta.Send  pub trait Send < Marker  A value that may be moved or lent to another thread of the same memory.
std.meta.Sync  pub trait Sync < Marker  A value that threads may read at once, because it holds no counted buffer.
std.meta.Wire  pub trait Wire < Marker  A value that may cross into separate memory as a self-contained tree.
std.meta.facts_of  pub fn facts_of[F](f: F) -> Facts  The facts attached to the module-level function `f`; a compiler intrinsic.
std.meta.Target  pub enum Target  The kind of declaration a fact value may be attached to.
std.meta.Annotate  pub struct Annotate  The fact that limits a fact type's values to targets of the listed kinds.
std.meta.annotate  pub fn annotate[T = &dyn Any](kinds...: List[Target]) -> Annotate  The `@annotate` decorator: it limits a fact type to targets of the listed kinds.
std.meta.Inspectable  pub trait Inspectable  A type with a runtime identity; the compiler supplies it for every type.
std.meta.TypeId  pub struct TypeId  The runtime identity of a type.
std.meta.Facts  pub struct Facts  The facts attached to one type, member, variant, or module-level function, in source order.
std.meta.Member  pub struct Member  What the compiler tells a template about one member: name, position, facts, doc comment, and shape.
std.meta.VariantInfo  pub struct VariantInfo  What the compiler tells a template about one variant.
std.meta.SelfRef  pub enum SelfRef  How a member or variant refers to the type being derived: `Absent`, `Optional`, or `Required`.
std.meta.Field  pub type Field[HdS, HdF] = *FieldRecord[HdS, HdF]  A handle to one member of a type.
std.meta.FieldRecord  pub struct FieldRecord[HdS, HdF]  What a member's handle refers to: its `std.meta.Member` information plus the calls a template needs.
std.meta.Variant  pub type Variant[HdS] = *VariantRecord[HdS]  A variant's handle: a reference to its `std.meta.VariantRecord`, which holds its `std.meta.VariantInfo` plus the check that a value holds it.
std.meta.VariantRecord  pub struct VariantRecord[HdS]  What a variant's handle refers to: its `std.meta.VariantInfo` plus the check that a value holds it.
std.meta.Key  pub type Key[HdS] = *KeyRecord[HdS]  A found member's key: a reference to its `std.meta.KeyRecord`.
std.meta.KeyRecord  pub struct KeyRecord[HdS]  What a member's key refers to: the member's information and target type.
std.meta.Members  pub type Members[HdS] = *MembersRecord[HdS]  The members of the type being derived: a reference to their `std.meta.MembersRecord`.
std.meta.MembersRecord  pub struct MembersRecord[HdS]  What a member directory refers to: the members, which a template looks up by position or by a match.
std.meta.Walker  pub trait Walker[S, 's]  The protocol that walks a value variant and member by member.
std.meta.Describer  pub trait Describer[S]  The protocol that describes a type variant and member by member, without a value.
std.meta.Source  pub trait Source[S]  The protocol that builds a value: it chooses a variant and supplies each member.
std.meta.FillsDefaults  pub struct FillsDefaults  A source implementation's fact: `build` fills each member that declares a default from that default.
std.meta.fills_defaults  pub fn fills_defaults() -> FillsDefaults  Marks a source implementation whose `build` fills each member that declares a default from it.
std.meta.Skips  pub struct Skips[F]  A walker's, describer's, or source's fact: a member that carries a fact of type `F` is omitted.
std.meta.skips  pub fn skips[F]() -> Skips[F]  Marks a walker, describer, or source implementation that omits each member carrying a fact of type `F`.
std.meta.Location  pub struct Location  Where a call begins in source: the file as diagnostics name it, and the 1-based line and column.
std.meta.CallArg  pub struct CallArg  One argument of a call: its source text, where it starts and ends, and its name when it is a named argument.
std.meta.InlineHint  pub enum InlineHint  How the compiler copies calls of a function: `.Auto` prefers a copy, `.Always` asks for one at every call, `.Never` copies none.
std.meta.inline  pub fn inline(hint: InlineHint = .Auto) -> InlineHint  The `@inline` decorator: a bare `@inline` is `@inline(.Auto)`.
std.meta.Cold  pub struct Cold  Marks a function unlikely to be called: never copied, and called through the function table.
std.meta.cold  pub fn cold() -> Cold  The `@cold` decorator.
