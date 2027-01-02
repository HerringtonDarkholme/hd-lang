# Traits

Status: language specification draft.

This chapter defines traits, their implementations, and how trait methods are
selected.

1. r[trait.kind.shared] Traits describe behavior shared by otherwise unrelated types.
2. r[trait.kind.explicit] Conformance is explicit.
3. r[trait.kind.no-structural] hd-lang does not use structural method matching or class inheritance.

```hd complete
trait Greet:
    fn greet(&self) -> string

struct User:
    name: string

impl Greet for User:
    fn greet(&self) -> string:
        "hi, ${self.name}"
```

## Trait Declarations

A trait declares required methods:

```text complete lang/traits/traits.hd
trait Describe:
    fn describe(&self) -> string
```

A method with a body is a default implementation:

```text complete lang/traits/trait-features.hd
trait Named:
    fn name(&self) -> string

    fn label(&self) -> string:
        "name: " + self.name()
```

### Trait Members

1. r[trait.decl.required] A trait declares required methods.
2. r[trait.decl.default] A method with a body is a default implementation.
3. r[trait.decl.unique] Member names must be unique within a trait. A repeated associated type, method, or associated function name is an error, in a trait or in an implementation of one. Error: `duplicate-trait-member`.
4. r[trait.decl.typed] Every parameter and result type is explicit; omitting one is an error. Error: `syntax-error`.
5. r[trait.decl.method-receiver] A function whose first parameter is a [receiver](07-functions.md#methods-and-receivers), `self`, `mut self`, `&self`, or `&mut self`, is a method.
6. r[trait.decl.mut-receiver] A mutable receiver is a requirement callers must satisfy. Error: `not-writable`.
7. r[trait.decl.associated-fn] A function without a receiver is an associated function. It is called with qualified `Trait::function(...)` or `Type::function(...)` syntax.

```text mixed lang/traits/trait-declarations/duplicate-trait-member.hd
trait Named:
    fn name(&self) -> string
    fn name(&self) -> string  # error: duplicate-trait-member
```

### Default Method Bodies

1. r[trait.default.checked-once] A default method body is checked once, in the trait declaration, with `Self` bounded by the trait.
2. r[trait.default.visible] Through `self` and `Self`, the body sees only the members of the trait and of its transitive supertraits.
3. r[trait.default.no-self-members] The fields and inherent methods of an implementing type are not accessible there, even when every implementing type declares them. Naming one there is an error. Error: `unknown-method`.
4. r[trait.default.no-self-members.error] A call there of a method that neither the trait nor a supertrait declares is an error. Error: `unknown-method`.
5. r[trait.default.not-per-impl] A default body is not checked again for an implementation. Thus a bound that an implementation's method adds does not make a call in the default fail, as in [`annot.walk.rest.default`](14-annotations.md#r-annot.walk.rest.default).

```text mixed lang/traits/trait-declarations/default-body-inherent-method.hd|lang/traits/trait-declarations/default-body-supertrait-member.hd|lang/traits/trait-declarations/default-body-self-field.hd
trait Greeter:
    fn name(&self) -> string

    fn greet(&self) -> string:
        "hi " + self.name()

    fn shout(&self) -> string:
        self.loud_name()  # error: unknown-method

    fn tag(&self) -> string:
        self.email  # error: unknown-method
```

See also: [Supertraits](#supertraits).

### Generic Traits

Traits may be generic:

```text complete lang/traits/trait-features.hd
trait Add[T]:
    fn add(self, other: T) -> T
```

1. r[trait.decl.generic] Traits may be generic.
2. r[trait.decl.generic.invariant] A trait's generic parameters are invariant, so `Source[*mut User]` and `Source[*User]` are unrelated trait instantiations. Using one where the other is required is an error. Error: `type-mismatch`.
3. r[trait.decl.generic.no-variance] A variance marker on a trait's generic parameter is an error. Error: `invalid-variance`.
4. r[trait.decl.generic.default] A trait's generic parameter may declare a [default](04-type-system.md#type-argument-defaults), which may name `Self`, as in `trait Same[Other = Self]`. `Self` there is the implementing type or the bounded type.
5. r[trait.decl.lifetime] A trait may declare lifetime parameters, which by convention follow its type parameters, and its methods may use them.

```text mixed lang/traits/trait-declarations/trait-variance-marker.hd
trait Source[+T]:  # error: invalid-variance
    fn source(&self) -> T
```

See also: [Variance](04-type-system.md#variance),
[Lifetime Traits](13-values-and-references.md#lifetime-traits).

### Marker Traits

A trait with no methods is a marker, written without a body:

```text fragment lang/traits/trait-features.hd
trait Serializable

impl Serializable for User
```

1. r[trait.marker.decl] A trait with no methods may be declared as a marker without a body.
2. r[trait.marker.impl] The marker's implementation likewise has no body.
3. r[trait.marker.all-defaults] A bodyless implementation is also permitted when every method of the trait has a default.

See also: [Embedding And Trait Satisfaction](#embedding-and-trait-satisfaction).

### Supertraits

A trait may require another trait using a supertrait bound:

```text complete lang/traits/trait-features.hd
trait Formattable < Display:
    fn format(&self) -> string
```

1. r[trait.super.bound] A trait may require another trait using a supertrait bound.
2. r[trait.super.satisfy] An implementation of `Formattable` must also satisfy `Display`.
3. r[trait.super.missing] An `impl Child for X` for which `X` has no implementation of a supertrait of `Child` is an error. Error: `missing-supertrait-implementation`.
4. r[trait.super.impl-bounds] The check is made at the implementation, under its own bounds: they must prove every supertrait for its target. With `impl[T < Eq] Parent for Box[T]`, an `impl[T] Child for Box[T]` is an error. Error: `missing-supertrait-implementation`.
5. r[trait.super.acyclic] The supertrait graph must be acyclic: a direct or indirect cycle is a compile-time error. Error: `supertrait-cycle`.
6. r[trait.super.cycle-report] An indirect cycle is reported once, on the member of the cycle that appears first. Members are ordered first by module identity, then by source position within the module.
7. r[trait.super.unique] A supertrait bound must not list one trait twice with the same arguments; `Convert[i32] & Convert[string]` lists two bounds. Error: `duplicate-supertrait`.

```text mixed lang/traits/trait-declarations/missing-supertrait-implementation.hd|lang/traits/trait-declarations/supertrait-cycle.hd|lang/traits/trait-declarations/supertrait-impl-bounds.hd|lang/traits/trait-declarations/duplicate-supertrait.hd
trait Parent

trait Child < Parent:
    fn value(&self) -> i32

struct Item: pass

impl Child for Item:  # error: missing-supertrait-implementation
    fn value(&self) -> i32: 42

struct Box[T]:
    value: T

impl[T < Eq] Parent for Box[T]

impl[T] Child for Box[T]:  # error: missing-supertrait-implementation
    fn value(&self) -> i32: 0

trait Loop < Loop:  # error: supertrait-cycle
    fn step(self) -> void

trait Twice < Parent & Parent  # error: duplicate-supertrait
```

#### Supertrait Member Names

1. r[trait.super.no-redeclare] A child trait must not declare a member whose name is also the name of a member of any of its transitive supertraits. Error: `duplicate-trait-member`.
2. r[trait.super.no-redeclare.when] The check is made at the child trait's declaration, whether or not any type implements it.
3. r[trait.super.no-redeclare.kinds] The check applies to associated types, methods, and associated functions alike.
4. r[trait.super.no-redeclare.report] The `duplicate-trait-member` error is reported on the child's member.
5. r[trait.super.no-redeclare.example] For example, when `Greeter` declares `fn greet(self) -> string`, `trait Loud < Greeter` must not declare `greet`, with or without a body.
6. r[trait.super.no-default-override] A child trait therefore cannot provide a default body for a supertrait's method.
7. r[trait.super.defaults] A supertrait's defaults come only from the supertrait.

```text mixed lang/traits/trait-declarations/child-trait-redeclares-supertrait-member.hd
trait Greeter:
    fn greet(&self) -> string

trait Loud < Greeter:
    fn greet(&self) -> string  # error: duplicate-trait-member
```

### Associated Types

Traits may declare associated types, and implementations bind them:

```text fragment lang/traits/trait-features.hd
trait Supplier:
    type Item
    fn get(&mut self) -> Self::Item?

impl Supplier for NameSupplier:
    type Item = string

    fn get(&mut self) -> string?:
        ...
```

1. r[trait.assoc.declare] Traits may declare associated types, and implementations bind them.
2. r[trait.assoc.self] `Self::Item` projects from the current implementation.
3. r[trait.assoc.projection] `T::Item` projects from a generic type whose bounds select exactly one associated type declaration.
4. r[trait.assoc.ambiguous-type] A projection whose bounds select two different associated type declarations is ambiguous. An ambiguous projection is an error. Error: `ambiguous-associated-type`.
5. r[trait.assoc.no-type] A projection whose bounds select no associated type declaration is an error. Error: `unknown-associated-type`.
6. r[trait.assoc.bound] A bound may also fix a projection to a type.
7. r[trait.assoc.bound-decl] A trait's associated type may name bounds after `<`, joined by `&`, as in `type IntoIter < Iterator[T]`. A bound may use the trait's parameters and `Self`.
8. r[trait.assoc.bound-impl] The type an implementation binds must implement each bound, with the trait's arguments and the implementing type substituted. Where the bound binds an associated type, the bound type's projection must normalize to the binding, under the implementation's own bounds. A type that does not meet a bound is an error. Error: `unsatisfied-trait-bound`.
9. r[trait.assoc.bound-use] Under a bound `I < Tr[...]`, the projection `I::X` implements each bound that `Tr` declares on `X`. So its methods are callable, and it satisfies a bound that names one of them. A binding in that bound fixes the projection: under `type Next < Walk[Out = i32]`, `I::Next::Out` is `i32`.
10. r[trait.assoc.projection.cycle] A projection whose bindings, followed one after another, need that same projection again has no normal form. Using it is an error. Error: `trait-resolution-depth`.
11. r[trait.assoc.projection.depth] A projection whose normal form needs more than 64 nested bindings is an error, whether or not a deeper chain would end. Error: `trait-resolution-depth`.

```text mixed lang/traits/trait-declarations/ambiguous-projection.hd
trait Named:
    type Item

trait Keyed:
    type Item

fn pick[I < Named & Keyed](value: I) -> I::Item:  # error: ambiguous-associated-type
    panic("unreachable")
```

```text mixed lang/traits/trait-declarations/projection-binding-cycle.hd
trait Walk:
    type Out

trait Loop < Walk[Out = List[Self::Out]]

fn open[T < Loop](value: T, out: T::Out) -> void:  # error: trait-resolution-depth
    pass
```

> **Why.** The depth limit matches the limit on bound proofs, so the cost
> of normalizing one projection stays bounded in every program.

```text mixed lang/traits/trait-declarations/associated-type-bound-unsatisfied.hd|lang/traits/trait-declarations/associated-type-bound.hd
trait Bag[T]:
    type Cursor < Iterator[T]
    fn cursor(&self) -> Self::Cursor

fn total[B < Bag[i32]](bag: B) -> i32:
    bag.cursor().sum::[i32]()

struct Words:
    text: string

impl Bag[i32] for Words:  # error: unsatisfied-trait-bound
    type Cursor = string
    fn cursor(&self) -> string:
        self.text
```

See also: [Associated Type Bindings](#associated-type-bindings).

## Trait Implementations

This section defines the standard comparison, conversion, error, and debug
traits, and the rules that every trait implementation follows.

### Comparison Traits

The standard library defines `PartialOrd`, `Ord`, and `Ordering` in
`std.cmp`. `Eq` is declared in [`std.core`](10-modules.md#core-layer), and
`std.cmp` re-exports it.

| Rule | Trait | Requires |
| --- | --- | --- |
| r[trait.cmp.equality] Equality | `Eq` | `fn eq(&self, other: &Self) -> bool` |
| r[trait.cmp.partial-ordering] Partial ordering | `PartialOrd < Eq` | `fn partial_cmp(&self, other: &Self) -> Ordering?`, where `.None` means unordered |
| r[trait.cmp.total-ordering] Ordering | `Ord < PartialOrd` | `fn cmp(&self, other: &Self) -> Ordering` |

1. r[trait.cmp.std-module] The standard library defines `Eq`, `PartialOrd`, `Ord`, and `Ordering` in `std.cmp`.
2. r[trait.cmp.ordering] `Ordering` has `Less`, `Equal`, and `Greater` cases.
3. r[trait.cmp.one-eq] `Eq` is the only equality trait. There is no separate partial-equality trait.
4. r[trait.cmp.reflexive] An `Eq` implementation must be reflexive: `x.eq(&x)` is `true` for every value `x`.
5. r[trait.cmp.ord-agree] An `Ord` implementation must agree with the type's `PartialOrd` implementation.
6. r[trait.cmp.laws] These semantic laws are obligations of the implementer; ordinary trait checking cannot prove them.
7. r[trait.cmp.eq.noncopy] `Eq` has no `Copy` supertrait, so a non-copyable type may implement equality.
7. r[trait.cmp.float-eq] Floating-point types implement `Eq` with IEEE 754 semantics, so NaN is unequal even to itself. This is the one documented exception to the reflexive law.
8. r[trait.cmp.float-ord] Floating-point types implement `PartialOrd` but not `Ord`, because NaN is unordered.
9. r[trait.cmp.operators-comparison] `==`, `!=`, and the relational operators invoke the comparison traits. The other operators invoke the `std.ops` traits of [Operator Traits](05-expressions.md#operator-traits).

```hd complete
@derive(Eq, PartialOrd, Ord)
struct Level:
    rank: i32

fn demo(a: Level, b: Level) -> bool:
    a < b
```

> **Why.** This follows Swift's `Equatable`: one equality trait serves `==`,
> map keys, and derivation, and floats keep IEEE 754 equality.

#### Hashing

The standard library also defines `Hash` and `Hasher` in `std.hash`:

```text fragment lang/modules/prelude/prelude-surface.hd|std/hash/default-hasher/hasher-write-methods.hd
trait Hasher:
    fn write(&mut self, bytes: &List[u8]) -> void
    fn write_u8(&mut self, value: u8) -> void
    fn write_u16(&mut self, value: u16) -> void
    fn write_u32(&mut self, value: u32) -> void
    fn write_u64(&mut self, value: u64) -> void
    fn write_usize(&mut self, value: usize) -> void
    fn write_i8(&mut self, value: i8) -> void
    fn write_i16(&mut self, value: i16) -> void
    fn write_i32(&mut self, value: i32) -> void
    fn write_i64(&mut self, value: i64) -> void
    fn write_str(&mut self, text: string) -> void

trait Hash:
    fn hash[H < Hasher](&self, state: &mut H) -> void
```

1. r[trait.hash.module] The standard library declares `Hash` and `Hasher` in [`std.core`](10-modules.md#core-layer), and `std.hash` re-exports them.
2. r[trait.hash.map-key] A map key must implement both `Eq` and `Hash`.
3. r[trait.hash.not-inferred] Neither trait is inferred for user-defined structs or enums, including payload-free enums.
4. r[trait.hash.unverified] The compiler does not verify any relationship between their implementations.
5. r[trait.hash.write-required] `write` is the only required method of `Hasher`.
6. r[trait.hash.write-borrows] `write` takes its bytes as `&List[u8]`, so the hasher reads them and the caller keeps its list, as Rust's `Hasher::write` takes `&[u8]`. A typed method writes through `write` with a temporary list it lends.
7. r[trait.hash.typed-methods] `Hasher` supplies default methods `write_u8`, `write_u16`, `write_u32`, `write_u64`, `write_usize`, `write_i8`, `write_i16`, `write_i32`, `write_i64` and `write_str` over `write`.
8. r[trait.hash.typed-bytes] Each integer method writes the value's bytes least significant first, using two's-complement representation for signed values. Widths are one byte for `i8` and `u8`, two for `i16` and `u16`, four for `i32` and `u32`, and eight for `i64` and `u64`. A `usize` has the width of its [target](04-type-system.md#r-types.usize.width): four bytes on `wasm32`, and eight on `wasm64` and `native`.
9. r[trait.hash.string-bytes] `write_str(text)` writes the UTF-8 bytes of `text`, with no length.
10. r[trait.hash.override-equivalent] An implementation may override a typed method, but it must give the same result as writing the specified bytes through `write`.
11. r[trait.hash.mut-receiver] `Hasher` methods take `&mut self`, so they change the hasher in place and the caller observes the changed state.
12. r[trait.hash.generic-hasher] `Hash.hash` declares `H < Hasher` and takes `&mut H`, so calls to `H`'s `Hasher` methods dispatch statically.
13. r[trait.hash.self-ref] `Hash.hash` takes its value as `&self`, so `value.hash(state)` lends `value` to the call, as any `&self` receiver is lent, and copies nothing.
14. r[trait.hash.noncopy] `Hash` has no `Copy` supertrait, so a non-copyable type may implement hashing.

> **Note.** A key that holds a reference can still change through another
> reference to the same place, potentially leaving its map entry unreachable.

#### Derived Implementations

1. r[trait.derive.no-automatic] There is no automatic conformance for user-defined struct or enum types.
2. r[trait.derive.explicit-impl] An explicit implementation may choose domain-specific equality or ordering.
3. r[trait.derive.intrinsic-decl] `@derive(...)`, as in `@derive(Eq, Hash)`, is an explicit compiler intrinsic on a struct, enum, or newtype declaration.
4. r[trait.derive.arguments] Its arguments name traits, not metadata values.
5. r[trait.derive.generate] The compiler generates ordinary implementations of the named traits from the declaration's shape.
6. r[trait.derive.check] The compiler checks trait requirements and coherence, and rejects traits for which it has no derivation rule.
7. r[trait.derive.bounds] For each derived trait, the generated implementation adds a `T < Trait` bound for some declaration type parameters. That is every `T` that occurs in a field compared, ordered, or hashed by that derivation.
8. r[trait.derive.bounds.example] Thus `@derive(Eq) struct Box[T]` produces conformance only when `T < Eq`.
9. r[trait.derive.supertraits] The target must also satisfy each derived trait's supertraits, whether through an existing implementation or another derivation.
10. r[trait.derive.cmp-templates] `Eq`, `PartialOrd`, `Ord`, and `Hash` derive through their templates, as every derivable trait does. The compiler writes none of their bodies.
11. r[trait.derive.cmp-every-member] A derivation of `Eq`, `PartialOrd`, `Ord`, or `Hash` covers every member, and no member line or derivation block configures it.
12. r[trait.derive.templated] `@derive` accepts a trait that has a derivation template, as [Typed Derivation](14-annotations.md#typed-derivation) defines. Any other trait is an error. Error: `underivable-trait`.
13. r[trait.derive.field-missing-trait] A field that a derived `Eq`, `PartialOrd`, `Ord`, or `Hash` compares, orders, or hashes must implement the derived trait. A field that does not is an error at the field, whose message names the trait and the field. A field that lacks several of the derived traits gets one error, naming the first of them in the `@derive` list. Error: `derive-field-missing-trait`.
14. r[trait.derive.field-missing-trait.template] For these four traits, this error replaces the template's `member-not-derivable` of [`annot.walker.obligation.error`](14-annotations.md#r-annot.walker.obligation.error).
15. r[trait.derive.bound-unmet] A use of a derived implementation whose type argument does not meet a bound that `trait.derive.bounds` added is an error at the use. One case is `==` on two `Box[fn() -> void]` values. Error: `missing-derived-bound`.
16. r[trait.derive.owner] A derived implementation is owned by the module that declares its target, whichever module declares the trait.
17. r[trait.derive.beside-written] Deriving a trait for a type that also has a hand-written implementation of that trait is an error, reported on the `@derive` line. Error: `overlapping-impl`.
18. r[trait.derive.reference-fields] A reference field, `*T` or `*mut T`, implements `Eq` and `Hash` when `T` does, by [Reference Equality](../std/cmp.md#reference-equality). So a derivation of either accepts it then, and a type that refers to itself through references may derive both.
19. r[trait.derive.no-cycle-check] A derivation is allowed whether or not the values of its type can form a cycle through references. The compiler checks no cycle.
20. r[trait.derive.reference-debug] A reference field implements `Debug` when the type it refers to does, by [References](../std/format.md#references). So `@derive(Debug)` accepts it then, as `@derive(Eq)` does. `PartialOrd` and `Ord` have no implementation for references, so a derivation of either rejects a reference field. Error: `derive-field-missing-trait`.

```text mixed lang/traits/trait-implementations/comparison-traits/derived-hash-field-not-hash.hd|lang/traits/trait-implementations/comparison-traits/a-derived-eq-over-a-function-argument-is-missing-its-bound.hd
struct Opaque: pass

@derive(Eq, Hash)
struct Key:
    value: Opaque  # error: derive-field-missing-trait

@derive(Eq)
struct Box[T]:
    value: T

fn same(left: Box[fn() -> void], right: Box[fn() -> void]) -> bool:
    left == right  # error: missing-derived-bound
```

```text mixed lang/traits/trait-implementations/comparison-traits/derive-beside-written-impl.hd
@derive(Eq)  # error: overlapping-impl
struct Badge:
    text: string

impl Eq for Badge:
    fn eq(&self, other: &Badge) -> bool:
        self.text == other.text
```

> **Note.** What each derived implementation compares, orders, or hashes
> is stdlib tier: [Cmp](../std/cmp.md) and [Hash](../std/hash.md). The checks
> above stay in the language tier.

> **Note.** `std.ops` also declares a template for `Default`, so
> `@derive(Default)` builds each member's default, and an enum marks its
> default variant with `@default`
> ([Derived Default](../std/ops.md#derived-default)).

#### Related Traits

The comparison and hash traits whose laws relate them are related traits:

| Rule | Trait | Related traits |
| --- | --- | --- |
| r[trait.derive.related.hash] Hash | `Hash` | `Eq` |
| r[trait.derive.related.partial-ord] Partial ordering | `PartialOrd` | `Eq` |
| r[trait.derive.related.ord] Ordering | `Ord` | `Eq` and `PartialOrd` |

1. r[trait.derive.related.same-list] Deriving `Hash`, `PartialOrd`, or `Ord` requires each of its related traits to be derived in the same `@derive` list.
2. r[trait.derive.related.no-mix] One type's related traits must be all derived or all hand-written: a derived implementation and a hand-written implementation of two related traits never coexist.
3. r[trait.derive.related.error] A derivation that breaks either rule is an error, reported on its `@derive` line. Error: `mixed-derived-law`.
4. r[trait.derive.related.replaces] When a derived trait's missing related trait is also its supertrait, as `PartialOrd` is for `Ord`, this error replaces `missing-supertrait-implementation` on that `@derive` line.

```text mixed lang/traits/trait-implementations/comparison-traits/mixed-derived-law.hd
@derive(Hash)  # error: mixed-derived-law
struct Session:
    token: string

impl Eq for Session:
    fn eq(&self, other: &Session) -> bool: self.token == other.token
```

> **Why.** A hand-written `Eq` that ignores a field, beside a derived `Hash`
> that hashes it, would put equal keys in different buckets.

#### Derived Newtypes

1. r[trait.derive.newtype] `@derive` on a newtype declaration generates each named trait's implementation from the base type's implementation.
2. r[trait.derive.newtype.base] The generated method applies the base type's method to the wrapped values, as in `Mile(1) == Mile(1)` comparing the two `i32` values.
3. r[trait.derive.newtype.requires] The base type must implement each derived trait, as a derived field must.
4. r[trait.derive.newtype.requires.error] A base type that does not implement a derived trait is an error at the base type. The message names the trait and the base type. Error: `derive-field-missing-trait`.
5. r[trait.derive.newtype.not-inherited] A newtype still inherits no implementation it does not derive or implement.
6. r[trait.derive.newtype.templated] A trait with a template also derives through the base type: the newtype gets no `Structure`, and the base type's implementation is rewrapped.
7. r[trait.derive.newtype.self-positions] Forwarding restricts every use of `Self` in trait methods. Allowed positions are the receiver, plain `Self`, a `&Self` parameter and occurrences inside `Self?` or `Result[Self, E]`.
8. r[trait.derive.newtype.self-error] Any other position, such as `List[Self]`, `Map[Self, V]`, `Map[string, Self]`, or a tuple holding `Self`, is an error at the `@derive` line that names the trait method. Error: `newtype-derivation-self`.

```text complete lang/traits/trait-implementations/comparison-traits/derived-newtype.hd
@derive(Eq, Hash)
type Mile(i32)

fn same(left: Mile, right: Mile) -> bool:
    left == right
```

```text mixed lang/traits/trait-implementations/comparison-traits/newtype-derivation-self.hd|lang/traits/trait-implementations/comparison-traits/derive-newtype-base-missing-trait.hd
trait Pairing:
    fn pair(self) -> (Self, i32)

impl Pairing for string:
    fn pair(self) -> (string, i32): (self, 0)

@derive(Pairing)  # error: newtype-derivation-self
type Tag(string)

struct Opaque: pass

@derive(Eq)
type Wrapped(Opaque)  # error: derive-field-missing-trait
```

> **Why.** A `Map[Self, V]` result depends on the key's own `Hash` and `Eq`,
> which a rewrapped base value would not use. The allowed positions rewrap
> each value one at a time.

See also: [Newtypes](04-type-system.md#newtypes).

#### Derived Equality

> **Note.** This heading keeps its name so that links to it stay valid.
> What a derived `Eq` compares is stdlib tier:
> [Derived Equality](../std/cmp.md#derived-equality) in `std.cmp`.

#### Derived Ordering

> **Note.** This heading keeps its name so that links to it stay valid.
> What a derived `PartialOrd` or `Ord` compares is stdlib tier:
> [Derived Ordering](../std/cmp.md#derived-ordering) in `std.cmp`.

#### Derived Hashing

> **Note.** This heading keeps its name so that links to it stay valid.
> What a derived `Hash` hashes is stdlib tier:
> [Derived Hashing](../std/hash.md#derived-hashing) in `std.hash`.

### Conversion Trait

The standard library declares the general conversion trait `From` in
`std.convert`:

```text complete lang/traits/trait-implementations/conversion-trait/from-direct-call.hd
trait From[T]:
    fn from(value: T) -> Self
```

1. r[trait.from.module] The standard library declares the general conversion trait `From` in `std.convert`.
2. r[trait.from.meaning] An implementation `impl From[T] for X` converts a `T` into an `X`.
3. r[trait.from.import] `From` is not a prelude name; code that names it imports it, as in `use std.convert.From`.
4. r[trait.from.propagation] Postfix `?` uses the trait without an import. When an error is not assignable to the enclosing function's error type, `?` calls that error type's `From` implementation once.
5. r[trait.from.direct] Any code may also call a conversion directly as `X::from(value)`.

See also: [Propagation](05-expressions.md#propagation).

#### Pure Conversions

1. r[trait.from.pure] A conversion is pure.
2. r[trait.from.row] The trait method `from` has the empty requirement row and is not suspending. An implementation method must agree with it on both.
3. r[trait.from.signature] An implementation whose `from` declares a requirement clause, as in `fn from(value: FsError) -> SyncError $ Console`, is an error. So is one whose `from` is suspending, as in `fn from!(value: FsError) -> SyncError`. Error: `trait-method-signature`.
4. r[trait.from.panic] The body of `from` may still panic.

```text error-fragment lang/traits/trait-implementations/conversion-trait/from-implementation-with-requirement.hd
impl From[FsError] for SyncError:
    fn from(value: FsError) -> SyncError $ Console:  # error: trait-method-signature
        println("converting")
        SyncError.Fs(value)
```

See also: [Requirement Rows](11-requirements-and-suspension.md#requirement-rows).

#### Conversion Implementations

1. r[trait.from.coherence] `From` implementations follow the ordinary rules for implementation targets, ownership, overlap, and uniqueness.
2. r[trait.from.owners] `impl From[FsError] for SyncError` may be declared by the package that owns `SyncError`, the package that owns `FsError`, or the standard library.
3. r[trait.from.no-overlap] Implementations for different source types never overlap, because their trait arguments differ. One error type may therefore implement both `From[FsError]` and `From[HttpError]`.
4. r[trait.from.reflexive] A reflexive `impl[T] From[T] for T` is an error. Error: `bare-parameter-impl-target`.
5. r[trait.from.trait-value] A trait value type is never a target, so `impl From[FsError] for Error` is an error. Error: `trait-value-impl-target`.
6. r[trait.from.instantiations] When `X` implements `From` at several instantiations, `X::from(value)` chooses among them by the rule for instantiations of one generic trait in [Method Resolution](#method-resolution).
7. r[trait.from.candidates] Each instantiation is a candidate, and the one that applies to the call is selected.
8. r[trait.from.no-apply] When no instantiation applies, the call is an error. Error: `type-mismatch`.

```hd complete
use std.convert.From

struct AppError:
    message: string

impl From[i32] for AppError:
    fn from(code: i32) -> AppError:
        AppError { message: "code $code" }

impl From[string] for AppError:
    fn from(text: string) -> AppError:
        AppError { message: text }

fn demo(code: i32) -> AppError:
    AppError::from(code)   # the i32 instantiation is selected
```

### Error Trait

The standard library declares the standard error trait `Error` in
`std.error`.

1. r[trait.error.module] The standard library declares the standard error trait `Error` in `std.error`.
2. r[trait.error.supertraits] `Error` has `Display` and the sealed `Inspectable` as supertraits, as in `trait Error < Display & Inspectable`.
3. r[trait.error.defaults] Every member `Error` declares has a default, so an implementation needs no body.
4. r[trait.error.complete] `impl Error for FsError` is complete when the enum `FsError` implements `Display`, because the compiler supplies `Inspectable` for it.
5. r[trait.error.not-inspectable] An `impl Error` whose target is not inspectable, such as a type declared in a block suite, is an error. Error: `missing-supertrait-implementation`.
6. r[trait.error.value-types] A value type may implement `Error`, as an enum or a newtype over `string` does.
7. r[trait.error.reference-source] `Error` declares `fn source(&self) -> (&dyn Error)?`, which returns the error that caused this one, borrowed from `self`. Its default returns `.None`.
8. r[trait.error.reference-source.pointer] An error that keeps a cause in a field `inner: *dyn Error` may return `.Some(&*self.inner)` from `source`. The result borrows from `self` ([`ref.local.pointer-root`](13-values-and-references.md#r-ref.local.pointer-root)).
9. r[trait.error.dyn-methods.reference-values] `std.error` gives `&dyn Error` the inherent methods `chain`, `root_cause`, and `find[T < Error]`, in an `impl dyn Error:` block beside the trait.
10. r[trait.error.dyn-methods.not-members] They are not members of `Error`, so an implementation of `Error` cannot declare or override them.
11. r[trait.error.dyn-methods.reference-receiver] They take shared reference receivers, as in `let erased: &dyn Error = &failure; erased.find::[FsError]()`.
12. r[trait.error.inherent-recovery.reference-values] The inherent `impl dyn Error` declares the recovery methods of `impl dyn Inspectable`, with identical reference signatures.
13. r[trait.error.std-api] What `chain`, `root_cause`, and `find` return is standard-library API.
14. r[trait.error.derive] A struct or enum may implement `Display` and `Error` through the `@error` intrinsic, as [Error Derivation](14-annotations.md#error-derivation) defines.
15. r[trait.error.import] `Error` is not a prelude name; code imports it with `use std.error.Error`.
16. r[trait.error.no-inspect-import] Implementing `Error` needs no import of `std.meta`.

```text mixed lang/traits/trait-implementations/error-trait/error-implementation-local-type.hd
use std.error.Error

fn local() -> void:
    enum LocalError:
        Failed

    impl Display for LocalError:
        fn to_string(&self) -> string: "failed"

    impl Error for LocalError  # error: missing-supertrait-implementation
    pass
```

> **Why.** Most errors are enums, which are values without identity, so
> `Error` has no `AnyRef` supertrait. `find` still works on an erased
> error, because a method type parameter may take any type argument. As
> inherent methods of `&dyn Error`, the chain helpers mean the same thing
> for every error.

See also: [Sealed Traits](#sealed-traits),
[Error Derivation](14-annotations.md#error-derivation),
[Cause Chain](../std/error.md#cause-chain) and
[Root Cause And Find](../std/error.md#root-cause-and-find) in `std.error`.

#### Erased Errors

1. r[trait.error.erased.reference-values] The dynamic trait value `*dyn Error` is the erased application error.
2. r[trait.error.result.reference-values] A `Result[T, *dyn Error]` holds any error that implements `Error`. `?` reaches it by reference erasure, sharing a reference or copying a value into a new object.
3. r[trait.error.convert.reference-values] A concrete counted error reference converts implicitly to `*dyn Error`; an ordinary value requires a written `&`, as [Trait Value References](#trait-value-references) specifies.
4. r[trait.error.entry-point.error-bound] An erased `*dyn Error` satisfies `Error` and its supertraits, so `Result[T, *dyn Error]` implements `Termination` when `T < Termination`.
5. r[trait.error.boundary.reference-values] Like every dynamic trait value, an erased `*dyn Error` is not boundary-safe and never crosses a registered boundary.
6. r[trait.error.convert-first.reference-values] Code converts an erased `*dyn Error` explicitly to a boundary-safe error type first.
7. r[trait.error.reference-recovery] Because `Error` extends `Inspectable`, a reference to an erased error recovers its concrete struct or enum through its inherent recovery methods.

```text complete lang/expressions/postfix-expressions/propagation/propagation-into-erased-error.hd
use std.error.Error

enum FsError:
    NotFound(path: string)

impl Display for FsError:
    fn to_string(&self) -> string:
        match *self:
            FsError.NotFound(path) => "not found: " + path

impl Error for FsError

fn read_config(path: string) -> Result[string, FsError]:
    .Err(FsError.NotFound(path))

fn load(path: string) -> Result[string, *dyn Error]:
    text := read_config(path)?
    .Ok(text)
```

See also: [Propagation](05-expressions.md#propagation),
[Dynamic Trait Values](#dynamic-trait-values),
[Wasm Boundary](10-modules.md#wasm-boundary),
[Runtime Type Identity](#runtime-type-identity).

### Display Trait

```hd complete
struct Label:
    text: string

impl Display for Label:
    fn to_string(&self) -> string:
        self.text
```

`Display` is the trait of a value's user-facing text, which string
interpolation writes. [String Interpolation](05-expressions.md#string-interpolation)
shows its declaration.

1. r[trait.display.to-string] `Display` declares the required method `fn to_string(&self) -> string`, which returns the value's text.
2. r[trait.display.write] `Display` declares `fn write(&self, out: &mut StringBuilder) -> void`, which pushes the value's text to `out`.
3. r[trait.display.write.default] The default body of `write` pushes `self.to_string()` to `out`. So an implementation that writes only `to_string` is complete.
4. r[trait.display.write.parts] An override may push its text to `out` in parts, avoiding intermediate strings when the caller streams into one builder.
5. r[trait.display.builder] `StringBuilder` is `std.text.StringBuilder` ([Joining And Building](../std/text.md#joining-and-building)). It is not a prelude name, so an implementation that overrides `write` imports it, as in `use std.text.StringBuilder`.
6. r[trait.read.noncopy] `Debug`, `Display`, `Eq`, `PartialOrd`, `Ord`, `Hash`, and `Serialize` do not require `Copy`.
7. r[trait.display.write.append-only] `write` must only append to `out`. Output that depends on the identity of `out`, or on text it already holds, is allowed and unspecified.

> **Note.** Interpolation calls `write`, and `value.to_string()` calls
> `to_string`. An override that pushes other text than `to_string`
> returns makes the two differ.

> **Why.** When every level of a nested `Display` returns a new string,
> each part's text is copied once per level. Writing into the one builder
> of the whole string removes that copy, as Rust's `Formatter` does.

See also: [String Interpolation](05-expressions.md#string-interpolation),
[Display For Standard Types](../std/format.md#display-for-standard-types).

### Debug Trait

The standard library declares `Debug` in `std.format`, beside `Display`, to
show a value's structure:

```text type-fragment
trait Debug:
    fn debug(&self, out: *mut DebugWriter) -> void
```

A type usually derives it:

```text complete lang/traits/trait-implementations/debug-trait/derive-debug.hd
@derive(Eq, Debug)
struct Point:
    x: i32
    y: i32

fn describe(point: Point) -> string:
    debug(point)
```

1. r[trait.debug.module] `std.format` declares `Debug` and `DebugWriter`. `Debug` is a prelude name.
2. r[trait.debug.noncopy] `Debug` has no `Copy` supertrait, so a non-copyable type may implement debug rendering.
3. r[trait.debug.method-ref] `Debug` declares `fn debug(&self, out: *mut DebugWriter) -> void`, which writes the value's structure through `out`, a reference to the one writer of the whole value.
4. r[trait.debug.writer] `DebugWriter` is the standard structured writer. An implementation describes the value through its builder calls, such as one call per field, rather than raw text.
5. r[trait.debug.std-impls] `std` implements `Debug` for the primitives, collections, `T?`, and `Result`, each when its type arguments implement `Debug`.
6. r[trait.debug.tuples] `std.format` declares a tuple template for `Debug`, so every tuple whose elements implement `Debug` implements it, at every size.
7. r[trait.debug.tuples.rest] For a tuple with a rest element, `T` must implement `Debug`. Its rest element's items are written inline after the fixed elements. So a value `(1, 2, 3, 4)` of type `(i32, i32, List[i32]...)` writes as the tuple `(1, 2, 3, 4)` of four `i32` does.
8. r[trait.debug.derive] `@derive(Debug)` derives `Debug` through its [template](14-annotations.md#templates). The derived implementation walks the declaration's members and writes each one.
9. r[trait.debug.not-display] `Debug` is separate from `Display`, which stays user-facing text.
9. r[trait.debug.writer-import] `DebugWriter` is not a prelude name, so a hand-written implementation imports it, as in `use std.format.DebugWriter`.

> **Note.** The text that `debug` returns, the `DebugWriter` builders,
> and the builder calls that `@derive(Debug)` generates are stdlib tier:
> [Format](../std/format.md).

See also: [Debug Builders](../std/format.md#debug-builders) in the stdlib
tier, [Standard Testing](10-modules.md#standard-testing),
[Typed Derivation](14-annotations.md#typed-derivation).

### Literal Suffix Trait

> **Note.** This heading keeps its name so that links to it stay valid.
> There is no `LiteralSuffix` trait: a suffix is a function marked
> `@num_suffix`, as
> [Literal Suffixes](05-expressions.md#literal-suffixes) defines.

### Implementation Declarations

An explicit implementation names the trait and target type:

```text fragment lang/traits/traits.hd
impl Display for User:
    fn to_string(&self) -> string:
        self.email
```

1. r[trait.impl.explicit] An explicit implementation names the trait and target type.
2. r[trait.impl.required] The implementation must write every required method not supplied by a default, and bind every associated type of the trait. Omitting one is an error. Error: `missing-trait-method`.
3. r[trait.impl.fill] Only a method written in the implementation or a trait default fills a trait method.
4. r[trait.impl.fill.never] An inherent method of the target and a method promoted from an embedded field never fill a trait method, required or defaulted, whatever its receiver. So neither makes a body optional.
5. r[trait.impl.override-opaque] The implementation may override a default with the instantiated signature, allowing the opaque-result refinement below.
6. r[trait.impl.signature] A mismatched method is an error. Error: `trait-method-signature`.
7. r[trait.impl.extra-methods] Additional methods do not become part of that trait implementation; place them in an inherent `impl` instead. A method or associated type that the trait does not declare is an error. Error: `extra-trait-member`.
8. r[trait.impl.unique] At most one implementation of the same instantiated trait for the same target type may exist in a resolved program.

```text mixed lang/traits/trait-implementations/missing-trait-method.hd|lang/traits/trait-implementations/implementation-declarations/extra-trait-member.hd
trait Named:
    fn name(&self) -> string

struct User: pass
impl Named for User  # error: missing-trait-method

struct Admin: pass
impl Named for Admin:
    fn name(&self) -> string: "admin"
    fn shout(&self) -> string: "ADMIN"  # error: extra-trait-member
```

#### Opaque Method Results

```hd complete
trait Caption:
    fn caption(&self) -> impl Display

struct Page:
    title: string

impl Caption for Page:
    fn caption(&self) -> string:
        self.title
```

A trait method may hide its result behind an `impl Trait` bound.

1. r[trait.opaque.impl-result] An implementation may return a concrete type or its own opaque result in place of the trait method's opaque occurrence.
2. r[trait.opaque.impl-bound] The chosen result must satisfy that occurrence's instantiated bound and associated-type bindings. Error: `unsatisfied-trait-bound`.
3. r[trait.opaque.impl-shape] The remaining result structure must match the trait declaration. Error: `trait-method-signature`.
4. r[trait.opaque.impl-identity] Each trait-method opaque occurrence has a static identity determined by the method, implementation target, trait arguments, method arguments and occurrence position.
5. r[trait.opaque.generic-bound] A caller through a generic bound sees only the opaque occurrence's declared bounds.
6. r[trait.opaque.codegen-selected] Code generation resolves the occurrence to the selected implementation's result, using the trait's default body when no override exists.

> **Why.** Different implementations can return different concrete types
> while generic callers depend only on the written interface.

#### Method Generic Parameters

1. r[trait.impl.generics] The exact signature includes the method-level generic parameters.
2. r[trait.impl.generics.count] An implementation method declares as many generic parameters as the trait method, and they correspond by position; names may differ.
3. r[trait.impl.generics.markers] Each parameter keeps the trait method's bounds.
4. r[trait.impl.generics.bounds] The same bounds are the same traits, with the same instantiated arguments and associated type bindings, written in the same order.
5. r[trait.impl.generics.default] Each parameter also repeats the trait method's [default](04-type-system.md#type-argument-defaults), instantiated as the bounds are, or has none when the trait method's has none. A missing, extra, or different default is a mismatch.
6. r[trait.impl.generics.fixed-member-hook-bounds] An implementation method therefore cannot add, drop, reorder, weaken, or strengthen a bound. The one exception is the strengthened member bound of a walker, describer, or source, which [`annot.walker.strengthen-member-hook`](14-annotations.md#r-annot.walker.strengthen-member-hook) allows.
7. r[trait.impl.generics.error] Any mismatch is an error reported at the implementation method. Error: `trait-method-signature`.
8. r[trait.impl.lifetime.subtype] An implementation method's result may depend on a subset of the parameter positions that the trait method permits.
9. r[trait.impl.lifetime.count] Lifetime parameters are not counted among the generic parameters that correspond by position, so they may be the method's or its implementation's.
10. r[trait.impl.lifetime.subtype.error] An implementation result that depends on a parameter position the trait method does not permit is an error. Error: `trait-method-signature`.

```text mixed lang/traits/trait-implementations/implementation-declarations/impl-method-generic-bound-added.hd|lang/traits/trait-implementations/implementation-declarations/lifetime-trait-impl-sharing.hd
trait Show:
    fn show(&self) -> string

trait Describe:
    fn describe[T](&self, value: T) -> string

struct Describer: pass

impl Describe for Describer:
    fn describe[T < Show](&self, value: T) -> string: value.show()  # error: trait-method-signature

struct User:
    name: string

trait Picker:
    fn pick['a, 'b](&self, a: &'a User, b: &'b User) -> &'a User

impl Picker for Describer:
    fn pick['a](&self, a: &'a User, b: &'a User) -> &'a User:  # error: trait-method-signature
        if a.name.len() >= b.name.len(): a else: b
```

```hd complete
struct User:
    name: string

trait Picker:
    fn pick['a](&self, a: &'a User, b: &'a User) -> &'a User

struct Longer: pass

impl Picker for Longer:
    fn pick['b](&self, a: &'b User, b: &'b User) -> &'b User:  # renamed: valid
        if a.name.len() >= b.name.len(): a else: b

struct First: pass

impl Picker for First:
    fn pick['x, 'y](&self, a: &'x User, b: &'y User) -> &'x User: a  # more general: valid
```

> **Why.** A more general implementation keeps a returned reference alive
> no longer than the trait contract permits.

See also: [Lifetime Variables](13-values-and-references.md#lifetime-variables),
[Dependent Results](13-values-and-references.md#dependent-results).

#### Method Parameter Defaults

1. r[trait.impl.param-default] A trait method's parameter defaults come from the trait declaration.
2. r[trait.impl.param-default.calls] A call that omits such an argument evaluates the trait's default, whichever body the call selects: the trait's default body or an implementation's override. This holds for a concrete receiver, a generic bound, and a trait value.
3. r[trait.impl.param-default.no-restate] An implementation method declares no parameter defaults. A default written there is an error. Error: `trait-method-signature`.

```text mixed lang/traits/trait-implementations/implementation-declarations/trait-method-default-parameters.hd|lang/traits/trait-implementations/implementation-declarations/trait-impl-restates-parameter-default.hd
trait Check:
    fn limit(&self, max: usize = 64) -> usize: max

struct Item: pass
impl Check for Item

struct Strict: pass
impl Check for Strict:
    fn limit(&self, max: usize) -> usize: max / 2    # Strict {}.limit() is 32

struct Loose: pass
impl Check for Loose:
    fn limit(&self, max: usize = 128) -> usize: max  # error: trait-method-signature
```

> **Why.** As in Rust, the signature belongs to the trait. A caller through
> a bound or a trait value sees only the trait's declaration, so a default
> restated in an implementation could never apply consistently.

#### Local Implementations

1. r[trait.impl.local] An `impl` inside an executable block suite is a compile-time declaration.
2. r[trait.impl.local.trait] A local trait implementation must involve a local trait or a local nominal target type visible at its declaration point.
3. r[trait.impl.local.inherent] A local inherent implementation must target a local nominal type. Error: `local-impl-nonlocal-pair`.
4. r[trait.impl.local.nonlocal] Implementations for a pair of nonlocal types belong at module scope. A local one is an error. Error: `local-impl-nonlocal-pair`.
5. r[trait.impl.local.checks] Local implementations obey the same target, ownership, overlap, and uniqueness checks as module-level implementations.
6. r[trait.impl.local.no-second] Lexical scope does not permit a second implementation for an existing pair.
7. r[trait.impl.local.no-capture] Local methods and local-trait default methods cannot capture enclosing runtime values. Such a capture is an error. Error: `unknown-name`.
8. r[trait.impl.local.lookup] Their methods are available for lookup from the local `impl` declaration point through its enclosing suite and child scopes, not before or outside that scope.

```hd complete
fn demo() -> string:
    trait Shout:
        fn shout(&self) -> string
    struct Whisper:
        text: string
    impl Shout for Whisper:
        fn shout(&self) -> string: self.text
    Whisper { text: "hi" }.shout()
```

#### Intrinsic Methods

An **intrinsic method** is an implementation method whose body the compiler
supplies. The standard library writes each primitive operation as one, such
as the addition of every number type:

```text type-fragment
impl[N < Num] Add for N:
    type Out = N
    @intrinsic
    fn add(self, rhs: N) -> N
```

1. r[trait.impl.intrinsic] An implementation method written after the decorator line `@intrinsic` has no body. It is an intrinsic method, and the compiler supplies its body.
2. r[trait.impl.intrinsic.std-only] Only the standard library sees the name `intrinsic`. In any other package, `@intrinsic` names no binding. Error: `unknown-name`.
3. r[trait.impl.intrinsic.operation] Each intrinsic method computes one primitive operation, such as integer addition, for every type that its implementation covers.
4. r[trait.impl.intrinsic.rules] Every other rule for implementation methods applies to an intrinsic method, including its exact signature.
5. r[trait.impl.intrinsic.inline] An implementation may compile a call of an intrinsic method to inline code, such as the machine addition for `a + b` on two `i32` operands. This is an optimization and never changes a result.
6. r[trait.impl.intrinsic.shape] A standard library declaration may take a body that the implementation supplies by name, as the reference implementation's `@intrinsic("name")` line does. The name must be one the implementation supplies. The signature must have a shape the implementation gives that body. The shape covers its parameter count, each parameter's kind, its number of type parameters, and its result's kind. Error: `invalid-intrinsic`.

```text mixed lang/traits/trait-implementations/implementation-declarations/intrinsic-method-user.hd
use std.ops.Add

struct Money:
    cents: i64

impl Add for Money:
    type Out = Money
    @intrinsic  # error: unknown-name
    fn add(self, rhs: Money) -> Money
```

> **Why.** An operator always calls its trait method, so `a + b` inside
> `Add.add` would call itself. An intrinsic method is the base case that
> the operator traits rest on, written once per operation.

See also: [Primitive Implementations](05-expressions.md#primitive-implementations),
[Standard Library Primitives](../std/README.md#standard-library-primitives).

### Implementation Targets

The target of every implementation, trait or inherent, starts with a type
constructor.

| Rule | Type constructor | Examples |
| --- | --- | --- |
| r[trait.target.declaration] Declared | a struct, enum, or newtype declaration | `User`, `Box` |
| r[trait.target.builtin] Built-in | a built-in type constructor | `i32`, `string`, `List`, `Map` |
| r[trait.target.tuple] Tuple | a tuple constructor, one per arity | `(A, B)`, the two-element tuple constructor applied to `A` and `B` |
| r[trait.target.union] Union | a union constructor, one per arity | `A \| B`, the two-member union constructor applied to `A` and `B` |
| r[trait.target.function-type] Function | a function type constructor, `Fn` or `SuspendFn` | `fn(i32) -> i32`, which is `Fn[(i32,), i32, $()]`, and `SuspendFn[Args, O, $ R]` |

1. r[trait.target.constructor] The target of every implementation, trait or inherent, starts with a type constructor from the table above.
2. r[trait.target.tuple.valid] `impl Display for (i32, string)` is a valid target.
3. r[trait.target.tuple.arity] Tuples of different arity never share a constructor.
4. r[trait.target.union.valid] `impl Display for (i32 | string)` is a valid target.
5. r[trait.target.union.arity] Unions of different arity never share a constructor.
6. r[trait.target.union.nesting] A nested union keeps its own identity, so `(A | B) | C` and `A | B | C` are different targets.
7. r[trait.target.option] An optional target is the prelude enum `Option` applied to its contained type. `impl Validate for string?` targets `Option[string]`, and by [Overlap](#overlap) it does not overlap an implementation for `i32?`.
8. r[trait.target.arguments] The constructor's arguments may be any types, including implementation parameters, as in `impl[T < Display] Printable for Box[T]`.
9. r[trait.target.bare-parameter] A target that is a bare type parameter, as in `impl[T] Describe for T`, is an error. Error: `bare-parameter-impl-target`.
10. r[trait.target.numeric-family] One exception is a standard-library implementation in which every type parameter is bounded by exactly one [sealed number trait](#r-trait.num.sealed), as in `impl[N < Num] Add for N`.
11. r[trait.target.numeric-family.each] Such an implementation stands for one implementation per way of replacing each parameter with a type that [Sealed Traits](#sealed-traits) lists for its bound.
12. r[trait.target.numeric-family.per-type] So `impl[N < Integer] Shl[u32] for N` stands for 9 implementations, one per integer type. An inherent `impl[N < Signed] N` stands for 4 implementations, and `impl[N < Unsigned] N` for 5.
13. r[trait.target.no-blanket] hd-lang has no blanket implementations over every type.
14. r[trait.target.sealed-blanket] A trait implementation may target a bare type parameter bounded by `Fn`, `FnMut`, or a sealed trait whose types [Sealed Traits](#sealed-traits) names one by one. Those are `Num`, `Integer`, `Float`, `Lane`, `IntLane`, `FloatLane`, `SignedLane`, `AtomicValue` and `AtomicInt`. Such an implementation is a **sealed blanket**, as in `impl[F < FnMut(&Caps) -> string] Replace for F`.
15. r[trait.target.sealed-blanket.types] A sealed blanket implements its trait for each type that meets every bound of its parameter.
16. r[trait.target.sealed-blanket.set] The first such bound in the written order is the blanket's **sealed bound**. Its **set** is the types the bound's trait lists, or for `Fn[I, O, $R]` and `FnMut[I, O, $R]` the function types with those inputs, output and row. [Overlap](#overlap) reads the set.
17. r[trait.target.sealed-blanket.other] A bare parameter target with no such bound is still `bare-parameter-impl-target`, whatever its bounds, `Copy`, `Any` and the other sealed traits included.
18. r[trait.target.sealed-blanket.parameter-methods] A value of a type parameter that meets a sealed blanket's bounds has the blanket trait's methods, as a value of a concrete type does. A bound of the parameter that declares the method name is found first.
19. r[trait.target.sealed-blanket.closure] Suppose only one implementation of a trait can match a function type, a callable sealed blanket. A closure literal passed for a type parameter bounded by that trait takes its parameter types from the blanket's bound. This works as if the bound appeared directly on the parameter.
14. r[trait.target.function-type.valid] A function type is an ordinary target under the ownership and overlap rules below, so `impl Marker for fn(i32) -> i32` is valid in the package that declares `Marker`.
15. r[trait.target.row-argument] A row argument in an implementation head, such as a function type's row, is a row parameter or a concrete row.
16. r[trait.target.row-argument.extension] A row argument that lists a row parameter beside other keys, as in `Fn[(), i32, $ R + Log]`, is an error in an implementation head. Error: `invalid-impl-target`.
17. r[trait.target.trait-value] A trait value type is never an implementation target either: `Display` used as a type names a dynamic trait value, not a type constructor.
18. r[trait.target.trait-value.error] `impl Marker for Display` and `impl Marker for Any` are errors. Error: `trait-value-impl-target`.
19. r[trait.target.trait-value.argument.reference-values] A trait value type may still be a constructor's argument, as in `impl Marker for List[*dyn Display]`.
20. r[trait.target.template] A derivation template, written `impl[T] Trait for T by Structure`, is not an implementation, so these target rules do not apply to it. Each derivation it produces is an ordinary implementation for a declared target, as [Templates](14-annotations.md#templates) defines.

```text mixed lang/traits/trait-implementations/implementation-targets/bare-parameter-impl-target.hd|lang/traits/trait-implementations/implementation-targets/trait-value-impl-target.hd
trait Describe:
    fn describe(&self) -> string

trait Marker

struct Counter:
    value: i32

impl[T] Describe for T:  # error: bare-parameter-impl-target
    fn describe(&self) -> string:
        "value"

impl Marker for &dyn Display      # error: trait-value-impl-target
```

A function type is a target like any other:

```text complete lang/traits/trait-implementations/implementation-targets/function-type-tuple-impl.hd
use std.ops.{Fn, Tuple}

trait Describe:
    fn describe(&self) -> string

impl[Args < Tuple, O, $R] Describe for Fn[Args, O, $ R]:
    fn describe(&self) -> string:
        "function"
```

A sealed blanket beside an implementation for one type, as the regular
expression `Replacer` shape has:

```text mixed lang/traits/trait-implementations/implementation-targets/sealed-blankets-a-callable-blanket-beside-a-string-impl.hd|lang/traits/trait-implementations/implementation-targets/sealed-blankets-two-intersecting-sets-overlap.hd
use std.ops.FnMut
use std.num.{Integer, Num}

struct Caps:
    whole: string

trait Replace:
    fn replace(&mut self, caps: &Caps) -> string

impl Replace for string:
    fn replace(&mut self, caps: &Caps) -> string:
        *self

impl[F < FnMut(&Caps) -> string] Replace for F:
    fn replace(&mut self, caps: &Caps) -> string:
        (*self)(caps)

fn apply[R < Replace](mut r: R) -> string:
    r.replace(&Caps { whole: "ab" })

fn uses() -> string:
    apply("x") + apply(fn(c): c.whole)  # valid: `c` is a `&Caps`

trait Size:
    fn size(&self) -> i64

impl[N < Num] Size for N:
    fn size(&self) -> i64:
        1

impl[N < Integer] Size for N:  # error: overlapping-impl
    fn size(&self) -> i64:
        2
```

> **Why.** Only the compiler and the standard library implement a sealed
> trait ([`trait.sealed.no-user-impl`](#r-trait.sealed.no-user-impl)).
> So a sealed blanket's set is closed. No implementation written elsewhere
> can add a type to it, and the overlap answer never changes later. Rust
> gets the same guarantee for its `Fn` traits by marking them
> `#[fundamental]`. This lets the `regex` crate implement `Replacer` for
> strings beside a blanket over `FnMut(&Captures) -> String`.

> **Why.** A blanket over an open trait such as `Display` would overlap
> according to implementations anywhere in the program, so it stays an
> error. The structural sealed traits (`Copy`, `Send`, `Inspectable` and
> the rest) are left out too. Their sets follow the fields of user types,
> and `Any`'s is every type.

#### Derived Tuple Implementations

Tuples derive traits through [tuple templates](14-annotations.md#tuple-templates),
at every size:

```text complete lang/traits/trait-implementations/implementation-targets/tuple-derived-traits.hd
fn compare(a: (i32, string), b: (i32, string)) -> bool:
    a == b || a < b

fn index(counts: Map[(i32, string), i32]) -> i32:
    counts[&(1, "a")]
```

1. r[trait.target.tuple.templates] Every tuple type, with or without a rest element, derives each trait that has a tuple template. It does so when its elements meet that template's obligation. Error: `unsatisfied-trait-bound`.
2. r[trait.target.tuple.no-limit] No tuple trait stops at a fixed number of elements.

> **Note.** `std` declares tuple templates for `Eq`,
> `PartialOrd`, `Ord`, and `Hash` ([Tuple Comparison](../std/cmp.md#tuple-comparison),
> [Tuple Hashing](../std/hash.md#tuple-hashing)), for `Debug` and `Display`,
> and for `Default` ([Standard Implementations](../std/ops.md#standard-implementations)).
> These are the tuple equality of [`expr.eq.std`](05-expressions.md#r-expr.eq.std),
> the tuple order of [`expr.ord.std.sequences`](05-expressions.md#r-expr.ord.std.sequences),
> and the hashable tuple keys of
> [`types.map-key.builtin-hash`](04-type-system.md#r-types.map-key.builtin-hash).

> **Note.** `List[T]` implements `Hash` when `T` does
> ([`types.map-key.builtin-hash`](04-type-system.md#r-types.map-key.builtin-hash)).
> So a tuple with a rest element is a hashable map key when its elements
> and its rest's items are hashable.

#### Union Trait Templates

```hd complete
fn show(value: i32 | string) -> string:
    value.to_string()  # the payload's text, without a case name
```

1. r[trait.target.union.conditional] A union implements `Eq`, `Debug`, `Hash`, `Serialize`, or `Deserialize` exactly when every member implements that trait.
2. r[trait.target.union.enum-shape] Those implementations act as for an enum with positional single-payload cases `_0`, `_1`, and so on, in member order.
3. r[trait.target.union.debug] Union `Debug` writes the active case as `Union._k(payload)`.
4. r[trait.target.union.display] A union implements `Display` exactly when every member does, and its text is the active payload's text with no union wrapper.
5. r[trait.target.union.error] A union implements `Error` exactly when every member does.
6. r[trait.target.union.error-source] Union `Error.source` returns the active payload's source directly, without adding the union or its payload to the source chain.
7. r[trait.target.union.no-other] A union gets no conditional `PartialOrd`, `Ord`, `Default`, or other trait implementation unless another rule names it.

### Implementation Ownership

An `impl Trait[Args] for Target` may be declared only in a package that owns
one of these declarations:

| Rule | Owned declaration |
| --- | --- |
| r[trait.own.trait] Trait | the trait |
| r[trait.own.target] Target | the target's outer type constructor |
| r[trait.own.argument] Trait argument | the outer type constructor of one of the trait arguments `Args` |

1. r[trait.own.rule] An `impl Trait[Args] for Target` may be declared only in a package that owns one of the declarations in the table above.
2. r[trait.own.orphan] Any other trait implementation is an error. Error: `orphan-impl`.
3. r[trait.own.no-orphan-exception] No package, including the root application package, has an orphan exception.
4. r[trait.own.argument.example] For example, the package that declares `Money` may write `impl Add[Money] for i32`, because it owns the trait argument `Money`.
5. r[trait.own.bare-parameter] The trait-argument case never applies to a target that is a bare type parameter.
6. r[trait.own.aliases] Transparent aliases do not create ownership; nominal newtypes do.
7. r[trait.own.fundamental] A reference type `&T` or `&mut T` is also owned by what owns `T`'s outer type constructor, through any depth of references. So the package that declares `Bag` may write `impl Iterable[&i32] for &Bag`, and `impl Display for &List[i32]` stays an orphan.
8. r[trait.own.std] The standard library owns primitives, built-in collection type constructors, tuple constructors, and the prelude enums `Option` and `Result`.
9. r[trait.own.optional] An implementation for `string?` therefore needs the package of the trait or of a trait argument. An example is `impl Validate for string?` in the package that owns `Validate`.
10. r[trait.own.std.ops] The standard library also owns the function type constructors `Fn` and `SuspendFn`. An implementation for a function type therefore needs the package of the trait or of a trait argument.
11. r[trait.own.inherent] An inherent implementation may be declared only in the package that owns its target nominal type. Error: `orphan-impl`.
12. r[trait.own.inherent.target-forms] An inherent implementation cannot target a tuple, a transparent alias, or a type owned by another package. A `dyn` type is a target only as [Inherent Methods On `dyn` Types](#inherent-methods-on-dyn-types) allows.
13. r[trait.own.inherent.tuple-alias] An inherent implementation whose target is a tuple or a transparent alias is an error, whichever package owns the type it names. Error: `invalid-impl-target`.
14. r[trait.own.inherent.std] The standard library, which owns them, may declare inherent implementations for primitives, built-in collection type constructors, and the prelude enums `Option` and `Result`.
15. r[trait.own.inherent.std.no-use] Their `pub` members are found by ordinary member lookup on the receiver's type, so calling one needs no `use`.
16. r[trait.own.inherent.std.no-tuple] Tuples have no inherent members, including from the standard library; they get only trait implementations. A member that no trait supplies is an error. Error: `unknown-method`.
17. r[trait.own.graph] The compiler must also reject a resolved dependency graph containing duplicate exact implementations. This includes the possible conflict where two owning packages each provide the same pair.

```text mixed lang/traits/trait-implementations/orphan-impl.hd|lang/traits/trait-implementations/implementation-ownership/function-type-orphan-impl.hd|lang/traits/trait-implementations/implementation-ownership/foreign-inherent-impl.hd|lang/traits/trait-implementations/implementation-ownership/tuple-inherent-impl.hd|lang/traits/trait-implementations/implementation-ownership/alias-inherent-impl.hd
impl Display for i32:  # error: orphan-impl
    fn to_string(&self) -> string:
        "$self"

impl Display for fn() -> i32:  # error: orphan-impl
    fn to_string(&self) -> string:
        "function"

impl i32:  # error: orphan-impl
    fn twice(self) -> i32:
        self * 2

impl (i32, i32):  # error: invalid-impl-target
    fn sum(&self) -> i32:
        self._0 + self._1

struct User:
    name: string

type Person = User

impl Person:  # error: invalid-impl-target
    fn label(&self) -> string:
        self.name
```

> **Why.** These ownership rules prevent downstream packages from creating
> globally surprising conformance. References are transparent to them, as
> Rust's fundamental `&` and `&mut` are, so a collection's own package can
> make `for x in &items` borrow instead of move.

#### Implementation Modules

1. r[trait.own.module.inherent-target] An inherent implementation must be declared in the module that declares its target type, except as `trait.own.module.inherent.home` allows.
2. r[trait.own.module.inherent.home] An inherent implementation that `trait.own.inherent.std` allows must be declared in its target's home module, listed below.
3. r[trait.own.module.trait] A trait implementation must be declared in a module that declares one of three things. They are the trait, the target's outer type constructor, or the outer type constructor of a trait argument that gives its package ownership. A reference's outer type constructor here is also its referent's, by [`trait.own.fundamental`](#r-trait.own.fundamental).
4. r[trait.own.module.error] An implementation declared in any other module of the owning package is an error. Error: `nonlocal-impl`.
5. r[trait.own.module.generated] A derived implementation is generated in the module of its declaration, so it always satisfies these rules.

| Built-in target | Home module |
| --- | --- |
| `bool` | `std.core` |
| Integer and floating-point primitives | `std.num` |
| `string`, `char` | `std.text` |
| `List[T]` | `std.collections.list` |
| `Map[K, V]` | `std.collections.map` |
| `Option[T]` | `std.option` |
| `Result[T, E]` | `std.result` |

```hd complete
trait Greet:
    fn greet(&self) -> string

struct User:
    name: string

impl Greet for User:   # same module as User: fine
    fn greet(&self) -> string: "hi"
```

> **Why.** A reader of the type's or the trait's module sees every
> implementation that can answer a call. No distant module of the package
> can add one.

#### Inherent Methods On `dyn` Types

The module that declares a trait may give its `dyn` type inherent methods:

```text mixed lang/traits/trait-implementations/implementation-ownership/dyn-inherent-method-on-concrete.hd|lang/traits/trait-implementations/implementation-ownership/dyn-inherent-methods.hd
trait Shape:
    fn area(&self) -> f64

impl dyn Shape:
    fn double(self) -> f64:
        self.area() * 2.0

struct Square:
    side: f64

impl Shape for Square:
    fn area(&self) -> f64: self.side * self.side

fn report(shape: &dyn Shape, square: Square) -> f64:
    shape.double() + square.double()  # error: unknown-method
```

1. r[trait.own.dyn-inherent.form] An inherent implementation may target a `dyn` type, as in `impl dyn Shape:`. Its methods are inherent methods of that `dyn` type.
2. r[trait.own.dyn-inherent.module] It must be declared in the module that declares the trait. Elsewhere in the trait's package it is an error. Error: `nonlocal-impl`.
3. r[trait.own.dyn-inherent.package] In another package it is an error. Error: `orphan-impl`.
4. r[trait.own.dyn-inherent.receiver] Its methods may be called only on a value whose type is that `dyn` type. A concrete type that implements the trait does not have them, and neither does a type parameter bounded by the trait. Error: `unknown-method`.
5. r[trait.own.dyn-inherent.no-override] They are not members of the trait, so an implementation of the trait cannot declare or override them.
6. r[trait.own.dyn-inherent.no-trait-impl] A trait implementation for a `dyn` type stays an error, as [`trait.target.trait-value.error`](#r-trait.target.trait-value.error) states.

> **Why.** Helpers that only make sense on an erased value, such as
> searching an error chain, belong to the `dyn` type, as in Rust's
> `impl dyn Error`. Keeping them out of the trait means no implementation
> can change what they do.

### Overlap

Implementations may be generic and state their bounds inline in the generic
parameter list:

```text illustrative-pseudocode
impl[T < Display] Printable for Box[T]:
    fn print(self) -> string:
        self.value.to_string()
```

1. r[trait.overlap.generic] Implementations may be generic and state their bounds inline in the generic parameter list.
2. r[trait.overlap.constrained-head] Every type parameter of a generic implementation must be constrained. That means it appears in the implemented trait's arguments or in the target type, or a binding or a callable bound fixes it. A parameter that appears only in another bound is an error. One case is `T` in `impl[T < Display, I < Holder[T]] Summary for Feed[I]`. Error: `unconstrained-impl-parameter`.
3. r[trait.overlap.constrained-binding] An associated-type binding in the bound of a constrained parameter constrains the parameter it names, as `T` in `impl[T < Display, I < Store[Item = T]] Summary for Feed[I]`. So does each input, output and row of a constrained parameter's `Fn` or `FnMut` bound, as `T` and `$ S` in `impl[T, $ S, F < Fn() -> T $ S] Run for Later[F]`.
4. r[trait.overlap.head-projection] An implementation's trait arguments and target type must not contain a projection of one of its type parameters, such as `I::Item`. Such a head is an error. Error: `unconstrained-impl-parameter`.
5. r[trait.overlap.definition] Two implementations overlap when they implement the same trait and their full heads unify.
6. r[trait.overlap.unify] Heads unify when, after each implementation's parameters are renamed apart, one substitution makes both their trait arguments and their complete target types equal.
7. r[trait.overlap.heads-only] Overlap is decided from the implementation heads alone.
8. r[trait.overlap.no-bounds] Bounds, including associated type bindings, are never used to claim that two implementations are disjoint.
9. r[trait.overlap.numeric-family] An implementation with a [numeric-family target](#r-trait.target.numeric-family) overlaps another implementation when one of the implementations it stands for does.
10. r[trait.overlap.sealed-blanket] A [sealed blanket](#r-trait.target.sealed-blanket) stands for one implementation per type of its sealed bound's set, and overlaps another implementation when one of those does.
11. r[trait.overlap.sealed-blanket.concrete] So a sealed blanket overlaps another implementation of its trait only when that implementation's target can be a type of the set.
12. r[trait.overlap.sealed-blanket.two] Two sealed blankets of one trait overlap when their sets share a type. A set of function types never shares a type with a listed set.
13. r[trait.overlap.sealed-blanket.other-bounds] A sealed blanket's other bounds are never used to claim that two implementations are disjoint.
14. r[trait.overlap.error] Overlapping implementations are an error. Error: `overlapping-impl`.

| First implementation | Second implementation | Overlap |
| --- | --- | --- |
| `impl[T] Marker for List[T]` | `impl Marker for List[i32]` | yes |
| `impl[T] Marker for Box[T]` | `impl Marker for Box[i32]` | yes |
| `impl Marker for Box[i32]` | `impl Marker for Box[string]` | no |
| `impl Add[i32] for Money` | `impl Add[Money] for Money` | no |
| `impl[Args < Tuple, O, R] Marker for Fn[Args, O, $ R]` | `impl Marker for fn(i32) -> i32` | yes |
| `impl Marker for fn(i32) -> i32` | `impl Marker for fn(string) -> i32` | no |
| `impl[N < Num] Marker for N` | `impl Marker for u8` | yes |
| `impl[N < Num] Marker for N` | `impl Marker for Point` | no |
| `impl[N < Num] Marker for N` | `impl[N < Integer] Marker for N` | yes |
| `impl[N < Float] Marker for N` | `impl[N < Integer] Marker for N` | no |
| `impl[F < FnMut(i32) -> i32] Marker for F` | `impl Marker for fn(i32) -> i32` | yes |
| `impl[F < FnMut(i32) -> i32] Marker for F` | `impl[F < Fn(i32) -> i32] Marker for F` | yes |
| `impl[F < FnMut(i32) -> i32] Marker for F` | `impl[F < FnMut(string) -> i32] Marker for F` | no |
| `impl[F < FnMut(i32) -> i32] Marker for F` | `impl Marker for string` | no |

```text mixed lang/traits/trait-implementations/overlap/overlapping-impl-despite-bounds.hd
struct Box[T]:
    value: T

struct Plain:
    value: i32

trait Marker

impl[T < Display] Marker for Box[T]
impl Marker for Box[Plain]  # error: overlapping-impl
```

```text mixed lang/traits/trait-implementations/overlap/unconstrained-impl-parameter.hd
trait Holder[T]:
    fn get(&self) -> T

trait Summary:
    fn summary(&self) -> string

struct Feed[I]:
    items: I

impl[T < Display, I < Holder[T]] Summary for Feed[I]:  # error: unconstrained-impl-parameter
    fn summary(&self) -> string:
        "items"
```

```text complete lang/traits/trait-implementations/overlap/impl-parameter-fixed-by-binding.hd
trait Store:
    type Item
    fn first(&self) -> Self::Item

trait Summary:
    fn summary(&self) -> string

struct Feed[I]:
    items: I

impl[T < Display, I < Store[Item = T]] Summary for Feed[I]:  # valid: the binding fixes T
    fn summary(&self) -> string:
        "first: ${self.items.first()}"
```

```text mixed lang/traits/trait-implementations/overlap/impl-head-projection.hd
trait Store:
    type Item
    fn first(&self) -> Self::Item

trait Summary:
    fn summary(&self) -> string

struct Feed[I]:
    items: I

impl[I < Store] Summary for Feed[I::Item]:  # error: unconstrained-impl-parameter
    fn summary(&self) -> string:
        "items"
```

```text mixed lang/traits/trait-implementations/overlap/impl-parameters-fixed-by-a-callable-bound.hd|lang/traits/trait-implementations/overlap/unconstrained-impl-parameter-beside-a-callable-bound.hd
trait Run:
    fn run(self) -> i32

struct Later[F]:
    f: F

struct Soon[F]:
    f: F

impl[T, $ S, F < Fn() -> T $ S] Run for Later[F]:  # valid: the callable bound fixes T and S
    fn run(self) -> i32:
        7

impl[T, U, F < Fn() -> T] Run for Soon[F]:  # error: unconstrained-impl-parameter (U)
    fn run(self) -> i32:
        7
```

> **Why.** Once `I` is known, its `Item` is known, so `T` has one value,
> as Rust's E0207 rule allows. A callable type has one `Fn`
> instantiation ([`fn.trait.bound.infer-instantiation`](07-functions.md#r-fn.trait.bound.infer-instantiation)),
> so `F` fixes its bound's inputs, output and row the same way. Rust's
> `F: Fn() -> T` is such a binding of `Output`. A projection in a head runs the other way.
> Two types `I` may share one `Item`, so such a head can be neither
> matched nor checked for overlap.

> **Note.** Because bounds are ignored, an implementation added later in a
> dependency cannot make two existing implementations overlap. A type
> parameter such as `Args` unifies with every tuple type, and a row
> parameter unifies with every row.

## Inherent Implementations

An inherent implementation, written `impl T:` without a trait, declares
members attached directly to the nominal type `T`:

```text fragment lang/traits/traits.hd
impl User:
    fn domain(self) -> string:
        self.email.slice(1, self.email.len())
```

### Inherent Members

1. r[trait.inherent.decl] An inherent implementation, written `impl T:` without a trait, declares members attached directly to the nominal type `T` rather than through a trait.
2. r[trait.inherent.members] Its members are the type's inherent members, which the table below defines.
3. r[trait.inherent.owner] Only the package that owns `T` may declare them.
4. r[trait.inherent.vs-trait] An inherent method differs from a trait method, which a trait declares and a trait implementation supplies for `T`.

| Member | Receiver | Called |
| --- | --- | --- |
| **inherent method** | a [receiver](07-functions.md#methods-and-receivers) as its first parameter | with dot syntax, as in `user.domain()` |
| **inherent associated function** | none | through the type, as in `User::guest()` |

```hd complete
struct Counter:
    value: i32

impl Counter:
    fn read(self) -> i32: self.value
    fn zero() -> Counter: Counter { value: 0 }
```

See also: [Implementation Ownership](#implementation-ownership),
[Member Resolution](03-names-and-scopes.md#member-resolution).

### Method Visibility

1. r[trait.inherent.private] Inherent methods and inherent associated functions are module-private unless individually marked `pub`, including when their nominal type is public.
2. r[trait.vis.trait-methods] Methods in trait declarations and trait implementations follow the trait's visibility.
3. r[trait.vis.no-pub] `pub` is not written on an individual trait method or its implementation.
4. r[trait.vis.uniform] A trait has one visibility level for all its methods; it cannot mix public and private methods.

```hd complete
struct Counter:
    value: i32

impl Counter:
    pub fn read(self) -> i32: self.value
```

### Inherent Member Names

1. r[trait.inherent.unique-unifying] Two inherent members with one name are an error when their implementations' targets unify, including two members of one implementation. Error: `duplicate-inherent-member`.
2. r[trait.inherent.unique-unifying.disjoint] Inherent implementations of one type constructor whose targets cannot unify may repeat a member name. `impl Box[i32]` and `impl Box[string]` may each declare `show`, but `impl[T] Box[T]` and `impl Box[i32]` must not.
3. r[trait.inherent.unique-unifying.unify] Targets unify as implementation heads do in [Overlap](#overlap), after renaming each implementation's parameters apart.
4. r[trait.inherent.target-match] An inherent member is a member of a receiver's type only when its implementation's target matches that type. So `box.show()` on a `Box[string]` calls the member of `impl Box[string]`.
5. r[trait.inherent.field-names] An inherent member may share its name with a field of the type, named or embedded, because fields and methods are separate namespaces.
6. r[trait.inherent.no-overloading] hd-lang has no method or associated-function overloading.

```text mixed lang/traits/inherent-implementations/duplicate-inherent-member.hd|lang/traits/inherent-implementations/inherent-member-unifying-targets.hd
struct User: pass

impl User:
    fn name(&self) -> string: "first"
    fn name(&self) -> string: "second"  # error: duplicate-inherent-member

struct Box[T]:
    value: T

impl[T] Box[T]:
    fn show(&self) -> string: "box"

impl Box[i32]:
    fn show(&self) -> string: "int box"  # error: duplicate-inherent-member
```

See also: [Member Resolution](03-names-and-scopes.md#member-resolution).

### Inherent Associated Functions

Inherent associated functions are called through the nominal type:

```text fragment lang/traits/trait-features.hd
impl User:
    fn guest() -> User:
        User { name: "guest" }

guest := User::guest()
```

1. r[trait.inherent.assoc-call] Inherent associated functions are called through the nominal type.

## Method Resolution

This section defines which trait methods are usable at a use and how trait
candidates are reported.

1. r[trait.resolve.lookup] For a receiver of nominal type `S`, `value.method(args)` selects a method with the method lookup in [Member Resolution](03-names-and-scopes.md#member-resolution).
2. r[trait.resolve.lookup.unknown-receiver] A method lookup whose receiver type is unknown there is an error, even if later context fixes it. Error: `cannot-infer-type`.
3. r[trait.resolve.lookup.unknown-argument] Receiver type arguments that distinguish available candidate traits must be known at the call. Error: `cannot-infer-type`.
4. r[trait.resolve.lookup.kinds] That lookup covers inherent methods, trait methods, and promoted methods together.
5. r[trait.resolve.no-field] It never selects a field.

```hd complete
struct Counter:
    value: i32

impl Counter:
    fn read(self) -> i32: self.value

fn demo(c: Counter) -> i32:
    c.read()
```

```text mixed lang/traits/method-resolution/a-method-call-does-not-wait-for-a-later-receiver-argument.hd
trait Left:
    fn choose(&self) -> i32
trait Right:
    fn choose(&self) -> i32
struct Holder[T]:
    item: T
impl Left for Holder[i32]:
    fn choose(&self) -> i32: +1
impl Right for Holder[string]:
    fn choose(&self) -> i32: +2
fn unknown[T]() -> Holder[T]: panic("unused")
fn demo() -> void:
    value := unknown()
    _ := value.choose() # error: cannot-infer-type
    let fixed: Holder[i32] = value
```

> **Why.** Lookup needs the receiver's type arguments when they choose
> between traits; later context does not select the trait retroactively.

```text mixed lang/traits/method-resolution/a-method-call-needs-its-whole-receiver-type-before-lookup.hd
trait Code:
    fn receiver_code(&self) -> i32
struct Value: pass
impl Code for Value:
    fn receiver_code(&self) -> i32: +1
fn unknown[T]() -> T: panic("unused")
fn demo() -> void:
    value := unknown()
    _ := value.receiver_code() # error: cannot-infer-type
    let fixed: Value = value
```

### Trait Availability

For a concrete receiver, a trait is available to dot-call lookup when its
name is one of these:

| Rule | The trait's name is |
| --- | --- |
| r[trait.avail.module] Module | declared in the current module, or introduced by a use declaration in it |
| r[trait.avail.scope] Scope | visible in the current lexical scope |
| r[trait.avail.prelude] Prelude | supplied by the prelude |

1. r[trait.avail.concrete] For a concrete receiver, a trait is available to dot-call lookup when its name is one of the cases in the table above.
2. r[trait.avail.generic] For a generic receiver, its declared bounds are also available.
3. r[trait.avail.dynamic] A dynamic trait value always exposes the methods of its own erased trait.
4. r[trait.avail.no-injection] An implementation in the dependency graph does not inject its trait's method names into every module that can name the target type.
5. r[trait.avail.not-candidate] A method of a trait that is not available is not a candidate at all, wherever its implementation is declared.
6. r[trait.avail.as-absent] Lookup proceeds as if the implementation were absent, so a promoted method of the same name may be selected.
7. r[trait.avail.suggest] A call that finds no method should suggest a use declaration for the trait.

```hd complete
use std.cmp.Eq

@derive(Eq)
struct Point:
    x: i32

fn same(a: Point, b: Point) -> bool:
    a == b   # Eq is available through the use
```

### Inherent Methods Win

1. r[trait.resolve.inherent-first] A visible inherent method of the receiver's nominal type is always selected over trait methods. That includes a method of a trait that the same type implements.

```hd complete
trait Show:
    fn show(&self) -> string

struct Wrapper:
    value: i32

impl Wrapper:
    fn show(&self) -> string: "inherent"

impl Show for Wrapper:
    fn show(&self) -> string: "trait"

fn demo(w: Wrapper) -> string:
    w.show()   # the inherent method wins
```

> **Why.** Only the package that owns the type can declare an inherent
> method, so no other package can change which method such a call reaches.

### Ambiguous Methods

1. r[trait.resolve.ambiguous] Suppose more than one available trait that the receiver implements supplies a method with that name, and no inherent method of that name is usable. The call is then an error. Error: `ambiguous-method`.
2. r[trait.resolve.ambiguous.defaults] This holds whether each method is written in its implementation or comes from a default.
3. r[trait.resolve.no-ranking] The compiler does not select by conversion ranking or declaration order.
4. r[trait.resolve.qualified-fix] A trait-qualified call resolves the ambiguity.

```text mixed lang/traits/trait-implementations/ambiguous-method-two-traits.hd
trait Left:
    fn label(&self) -> i32
trait Right:
    fn label(&self) -> i32
struct User:
    value: i32
impl Left for User:
    fn label(&self) -> i32: self.value
impl Right for User:
    fn label(&self) -> i32: self.value
fn main() -> i32: User { value: 42 }.label()  # error: ambiguous-method
```

See also: [Member Resolution](03-names-and-scopes.md#member-resolution).

### Instantiations Of One Generic Trait

A receiver may implement one generic trait at several instantiations that
each supply the method, as with `impl Add[i32] for Money` and
`impl Add[Money] for Money`.

1. r[trait.resolve.instantiation] When the receiver implements one generic trait at several instantiations that each supply the method, the call chooses the instantiation.
2. r[trait.resolve.instantiation.candidate] Each instantiation is a candidate.
3. r[trait.resolve.applies] A candidate applies when the call's arguments check against its method's parameter types, with that instantiation's trait arguments substituted. Whether an argument may read an uninitialized binding does not affect whether a candidate applies ([`names.definite.reject`](03-names-and-scopes.md#r-names.definite.reject)).
4. r[trait.resolve.applies.expected] When the call has an expected type, a candidate applies only if, in addition, the method's result type is assignable to it.
5. r[trait.resolve.applies.closure] A closure argument is checked once, against its parameter type with the trait's arguments unknown, so its body does not choose a candidate. A candidate applies when its trait arguments agree with the closure's checked type.
6. r[trait.resolve.one-applies] Exactly one applicable candidate is selected, so `price.add(5)` calls the `Add[i32]` method.
7. r[trait.resolve.literal-arg] Suppose two or more candidates apply only because an unsuffixed literal argument could take several widths. The literal then has its [default type](04-type-system.md#r-types.literal.local.default), by [`types.literal.local.instantiation`](04-type-system.md#r-types.literal.local.instantiation), and the candidate for that type is selected.
8. r[trait.resolve.literal-arg.example] With `impl Add[i32] for Money` and `impl Add[i64] for Money`, `price.add(-5)` calls the `Add[i32]` method.
9. r[trait.resolve.literal-arg.no-apply] With the same two implementations, `price.add(5)` is an error, because no candidate takes `usize`; write `+5`. Error: `type-mismatch`.
10. r[trait.resolve.many-apply] Otherwise two or more applicable candidates are an error, and a trait-qualified call such as `Add::[i64]::add(price, 5)` resolves it. Error: `ambiguous-method`.
11. r[trait.resolve.no-apply] When no candidate applies, the call is an error whose message lists the available instantiations. Error: `type-mismatch`.
12. r[trait.resolve.one-trait-only] This choice applies only among instantiations of one trait. Methods of two different traits stay ambiguous whatever the argument types. Error: `ambiguous-method`.

> **Note.** When the receiver is a literal, the call's arguments and
> implementations decide its width, by
> [`types.literal.local.form.receiver`](04-type-system.md#r-types.literal.local.form.receiver).
> A candidate here is then an instantiation of that one type.

```text mixed lang/traits/method-resolution/generic-trait-instantiations-ambiguous.hd
trait Pick[T]:
    fn pick(&self) -> T

struct Money:
    cents: i32

impl Pick[i32] for Money:
    fn pick(&self) -> i32:
        self.cents

impl Pick[string] for Money:
    fn pick(&self) -> string:
        "money"

fn invalid(price: Money) -> void:
    value := price.pick()  # error: ambiguous-method
```

### Trait-Qualified Calls

Select one trait explicitly with `Trait::method(receiver, arguments...)`:

```text expression-fragment
label := Display::to_string(&value)
sum := Add::[Money]::add(left, right)
```

1. r[trait.qualified.form] `Trait::method(receiver, arguments...)` selects one trait explicitly.
2. r[trait.qualified.receiver] The receiver is the first ordinary argument and must implement the named trait instantiation. Error: `unsatisfied-trait-bound`.
3. r[trait.qualified.arguments] Remaining arguments follow normal positional/named ordering.
4. r[trait.qualified.bypass] This form bypasses member lookup and selects exactly the named trait method.
5. r[trait.qualified.type-arguments] A generic trait method takes its explicit type arguments after the method name, as in `Identity::select::[i32](picker, 42)`.
6. r[trait.qualified.trait-arguments] The trait's own type arguments stay before `::`.
7. r[trait.qualified.generic-rules] The type argument list follows the rules of [Generic Functions](07-functions.md#generic-functions).
8. r[trait.qualified.declaring] `Trait::name`, as a call or a reference, names only a member that `Trait` itself declares. Naming a supertrait's member is an error, and the message names the declaring trait. Error: `unknown-method`.

```text mixed lang/traits/method-resolution/trait-qualified-supertrait-call.hd|lang/traits/method-resolution/trait-qualified-declaring-trait.hd
trait Parent:
    fn id(&self) -> i32

trait Child < Parent:
    fn label(&self) -> string

struct Item: pass

impl Parent for Item:
    fn id(&self) -> i32: 1

impl Child for Item:
    fn label(&self) -> string: "item"

fn show(item: Item) -> i32:
    first := Parent::id(&item)  # valid: Parent declares id
    Child::id(&item)           # error: unknown-method
```

> **Note.** A dot call still reaches a supertrait's member, as in
> `item.id()`. The message says "declared by 'Parent'; write
> Parent::id".

### Associated Function Calls

An associated function is called through a type, a type parameter, or a
trait:

```text complete lang/traits/method-resolution/associated-function-calls.hd
trait Factory:
    fn create() -> Self

struct User:
    name: string

impl Factory for User:
    fn create() -> User:
        User { name: "new" }

fn make[T < Factory]() -> T:
    T::create()

first := User::create()
second := make::[User]()
```

1. r[trait.assoc-call.type] `Type::f(args)` first looks for an inherent associated function or method `f` of `Type`.
2. r[trait.assoc-call.type.traits] When `Type` has no inherent member `f`, the candidates are the members named `f` of the available traits that `Type` implements.
3. r[trait.assoc-call.type.ambiguous] Two or more trait candidates are an error, and a trait-qualified call resolves it. Error: `ambiguous-method`.
4. r[trait.assoc-call.type.none] No candidate at all is an error. Error: `unknown-method`.
5. r[trait.assoc-call.parameter] `T::f(args)`, where `T` is a type parameter, resolves `f` through the bounds of `T`, and the call uses the bound's evidence.
6. r[trait.assoc-call.parameter.one] Exactly one trait among the bounds of `T` and their supertraits must declare `f`. Two or more are an error. Error: `ambiguous-method`.
7. r[trait.assoc-call.parameter.static] `T::f()` is always resolved statically through a bound, never through a runtime type object.
8. r[trait.assoc-call.trait] `Trait::f(args)` for an associated function `f` infers `Self` like a generic argument of the call, from the arguments and the expected type.
9. r[trait.assoc-call.trait.undetermined] A `Trait::f(args)` call whose `Self` that inference does not determine is an error; write `Type::f(args)` or `T::f(args)` instead. Error: `cannot-infer-type`.

See also: [Trait-Qualified Calls](#trait-qualified-calls),
[Trait Availability](#trait-availability), and
[Templates](14-annotations.md#templates), where a `Structure::` call has
the template's `T` as its `Self`.

## Generic Bounds And Static Dispatch

A generic bound requires explicit conformance and uses static dispatch:

```text complete lang/modules/prelude/prelude-surface.hd
fn show[T < Display](value: T) -> string:
    value.to_string()
```

Bounds compose with `&`:

```text fragment lang/traits/trait-features.hd
fn audit[T < Display & Named](value: T) -> string:
    value.to_string() + " / " + value.name()
```

1. r[trait.bound.static] A generic bound requires explicit conformance and uses static dispatch.
2. r[trait.bound.compose-and] Bounds compose with `&`: the type must implement every trait joined by it.
3. r[trait.bound.repeat] A bound may list the same trait more than once, as in `T < Display & Display`. The repetition adds no requirement and is not diagnosed.
4. r[trait.bound.supertraits] A bound implies a bound on each of its trait's transitive supertraits. Inside `fn has_child[T < Child]`, a `T` value may be passed where `T < Parent` is required.
5. r[trait.bound.unsatisfied] A type argument, explicit or inferred, that does not implement a trait its parameter's bound requires is an error. Error: `unsatisfied-trait-bound`.
6. r[trait.bound.unsatisfied.cases] This includes a non-reference type for `T < AnyRef` and a reference type for `T < AnyVal`.
7. r[trait.bound.depth] A bound required directly by a use has depth 1. A bound of the implementation that proves a bound of depth `n` has depth `n + 1`.
8. r[trait.bound.depth.limit] A proof that needs a bound of depth greater than 64 is an error, whether or not a deeper proof would succeed. Error: `trait-resolution-depth`.
9. r[trait.bound.depth.fixed] The limit is fixed by this specification; no package, module, or compiler option changes it.
10. r[trait.bound.representation] The compiler may monomorphize static calls, share one body among instantiations, or use another representation.
11. r[trait.bound.representation.semantics] The chosen representation must preserve the observable semantics.

Counting one proof bound by bound:

```text complete lang/traits/generic-bounds-and-static-dispatch/bounds-a-bound-two-levels-deep-proves.hd
trait Marker

struct Box[T]:
    value: T

impl Marker for i32

impl[T < Marker] Marker for Box[T]

fn need[T < Marker](value: T) -> void:
    pass

fn deep(value: Box[Box[i32]]) -> void:
    need(value)  # three bounds deep
```

The call `need(value)` requires `Box[Box[i32]] < Marker` directly, so that bound has depth 1.
The implementation for `Box[T]` proves it from its own bound `Box[i32] < Marker`, which has depth 2.
The same implementation proves that from `i32 < Marker`, which has depth 3, and `impl Marker for i32` has no bound.
So 63 `Box` layers around `i32` need a bound of depth 64 and are accepted, and 64 layers need depth 65, an error.

```text complete lang/traits/generic-bounds-and-static-dispatch/bound-implies-supertrait.hd
trait Parent:
    fn parent(&self) -> i32

trait Child < Parent:
    fn child(&self) -> i32

fn has_parent[T < Parent](value: &T) -> i32:
    value.parent()

fn has_child[T < Child](value: &T) -> i32:
    has_parent(value) + value.child()
```

> **Why.** A fixed limit makes every implementation accept the same programs,
> and it ends bound solving that would otherwise never finish.

A type parameter is `Copy` only when a bound says so, as
[Copy](13-values-and-references.md#copy) states.

See also: the non-normative
[Implementation Model](04-type-system.md#implementation-model-non-normative).

### Declared Bounds Are Not Implied

A generic type's declared bounds are never implied where the type is
written. `Map` is declared as `Map[K < Eq & Hash, V]`, so each declaration
that writes `Map[K, V]` bounds its own `K`:

```text complete lang/traits/generic-bounds-and-static-dispatch/declared-key-bounds.hd
fn stock_of[K < Eq & Hash, V < Copy](stock: Map[K, V], item: K) -> V?:
    stock.get(&item).copied()

struct Index[K < Eq & Hash, V]:
    name: string
    entries: Map[K, V]

impl[K < Eq & Hash, V < Copy] Index[K, V]:
    fn lookup(self, key: K) -> V?:
        self.entries.get(&key).copied()
```

1. r[trait.bound.no-implied] A generic type's declared bounds are never implied where the type is written.
2. r[trait.bound.no-implied.positions] This holds wherever a type is written, including an impl header's target and trait arguments, a function or method signature, a field, and a bound.
3. r[trait.bound.no-implied.enclosing] A declaration whose generic parameter `T` appears in a written `C[T]` must itself give `T` every bound that `C`'s parameter requires. Error: `unsatisfied-trait-bound`.

So `impl[K, V] Iterable[(K, V)] for Map[K, V]` and
`fn count[K, V](m: Map[K, V]) -> usize` are errors. Writing the bound fixes
each, as in `impl[K < Eq & Hash, V] Iterable[(K, V)] for Map[K, V]`.

```text mixed lang/traits/generic-bounds-and-static-dispatch/impl-target-key-bound-not-implied.hd|lang/traits/generic-bounds-and-static-dispatch/signature-key-bound-not-implied.hd|lang/traits/generic-bounds-and-static-dispatch/field-key-bound-not-implied.hd
trait Catalog:
    fn catalog_name(&self) -> string

impl[K, V] Catalog for Map[K, V]:  # error: unsatisfied-trait-bound
    fn catalog_name(&self) -> string:
        "inventory"

fn stock_report[K, V](stock: Map[K, V], title: string) -> string:  # error: unsatisfied-trait-bound
    "Stock report: " + title

struct Index[K, V]:
    name: string
    entries: Map[K, V]  # error: unsatisfied-trait-bound
```

> **Note.** The bounds a declaration writes are ordinary bounds, so its
> bodies may use them, as `lookup` calls `get` above. There is no separate
> implied-bound mechanism.

> **Why.** Every requirement is visible in the declaration that relies on
> it, as in Rust. A bound written once at the type would otherwise leak
> silently into every impl and signature that names the type.

See also: [`trait.bound.unsatisfied`](#r-trait.bound.unsatisfied),
[`trait.avail.generic`](#r-trait.avail.generic), and
[`types.map-key.declared-bound`](04-type-system.md#r-types.map-key.declared-bound).

### Method Bounds On Enclosing Parameters

A method may bound a type parameter of the trait or implementation that
declares it, in a `where` clause after its result. Only that method needs
the bound:

```hd complete lang/traits/generic-bounds-and-static-dispatch/where-bound-call-satisfies.hd
trait Rank:
    fn rank(&self) -> i32

trait Pile[T]:
    fn top(&self) -> T

    fn top_rank(&self) -> i32 where T < Rank:
        self.top().rank()

struct Card:
    value: i32

impl Rank for Card:
    fn rank(&self) -> i32: self.value

struct Cards:
    first: Card

impl Pile[Card] for Cards:
    fn top(&self) -> Card: self.first

struct Words:
    first: string

impl Pile[string] for Words:
    fn top(&self) -> string: self.first

fn ranks(cards: Cards, words: Words) -> i32:
    _ := words.top()
    cards.top_rank()
```

1. r[trait.where.clause] A trait or implementation method may put a `where` clause after its result and before its requirement clause. The keyword introduces one or more comma-separated bounds. Each names a type parameter followed by `<` and traits joined by `&`, as in `where T < Ord & Hash, U < Display`.
2. r[trait.where.subject] Each bound names a type parameter of the enclosing trait or implementation.
3. r[trait.where.subject.error] A `where` bound that names the method's own type parameter, `Self`, or any other name is an error. So is a `where` clause on a function outside a trait or implementation. The method's own parameter takes its bound inline, as in `fn pick[T < Ord](self, value: T)`. Error: `syntax-error`.
4. r[trait.where.call] A call of the method requires each of its `where` bounds, with the parameters the call instantiates. A type that does not satisfy one is an error, reported at the call. Error: `unsatisfied-trait-bound`.
5. r[trait.where.implements] A `where` bound does not limit which types implement the trait, or which types the implementation applies to.
6. r[trait.where.body] The method's body may rely on its `where` bounds as it relies on the bounds of the declaration around it. This holds for a default body in the trait and for the body in an implementation.
7. r[trait.where.impl.repeat] An implementation method repeats the trait method's `where` bounds, each with the trait's parameters replaced by the implementation's trait arguments, in the same order.
8. r[trait.where.impl.concrete] A bound whose subject is then not one of the implementation's type parameters is not written. The implementation method's body does not rely on it.
9. r[trait.where.impl.error] An extra, missing, reordered or different `where` bound on an implementation method is an error. Error: `trait-method-signature`.
10. r[trait.where.dyn] A method with a `where` clause is unavailable on a `dyn` value, as [`trait.dyn.member.where`](#r-trait.dyn.member.where) states.

```text error-fragment lang/traits/generic-bounds-and-static-dispatch/where-bound-call-fails.hd|lang/traits/generic-bounds-and-static-dispatch/where-bound-subject-errors.hd|lang/traits/generic-bounds-and-static-dispatch/where-bound-impl-differs.hd
fn word_rank(words: Words) -> i32:
    words.top_rank()  # error: unsatisfied-trait-bound

trait Show:
    fn show(&self) -> string

struct Deck[T]:
    first: T

impl[T] Pile[T] for Deck[T]:
    fn top(&self) -> T: self.first

    fn top_rank(&self) -> i32 where T < Rank & Show:  # error: trait-method-signature
        self.first.rank()

impl[T] Deck[T]:
    fn pick[U](&self, other: U) -> T where U < Rank:  # error: syntax-error
        self.first
```

> **Why.** As Rust's method `where` clauses do, the bound stays on the
> method that needs it. A trait over arbitrary items can offer a method to find the largest item.
> Only that method needs ordered items.

See also: rustc's `compare_method_predicate_entailment`
(`compiler/rustc_hir_analysis/src/check/compare_impl_item.rs`), which
checks an implementation method's bounds against the trait method's.

### Associated Type Bindings

A trait in a generic parameter bound may bind associated types after its
positional type arguments:

```text complete lang/traits/generic-bounds-and-static-dispatch/associated-type-bindings-in-bounds-and-impl-heads-check.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

fn describe[T < Display, I < Supplier[Item = T]](source: &I) -> string:
    source.get().to_string()

struct Feed[I]:
    source: I

impl[T < Display, I < Supplier[Item = T]] Display for Feed[I]:
    fn to_string(&self) -> string:
        describe(&self.source)
```

1. r[trait.binding.form] A trait in a generic parameter bound may bind associated types after its positional type arguments.
2. r[trait.binding.meaning] `I < Supplier[Item = T]` means that `I` implements `Supplier` and that its associated type `Item` equals `T`.
3. r[trait.binding.equality] The binding is an equality constraint on the projection `I::Item`, not a new type.
4. r[trait.binding.inside] Inside the declaration, `I::Item` remains a valid projection and denotes the same type as `T`.
5. r[trait.binding.interchangeable] The two spellings are interchangeable in parameter, result, and body types.
6. r[trait.binding.use-site] At a use site, after substitution, the argument's implementation of the trait must bind the associated type to the bound type.
7. r[trait.binding.use-site.written] A written type and a construction are use sites too. Under `struct Holder[F < Supplier[Item = i32]]`, both `Holder[Words]` and `Holder { f: words }` require `Words::Item` to be `i32`.
8. r[trait.binding.inference] The constraint participates in generic argument inference, so `T` above is inferred from the `Supplier` implementation of the argument passed for `I`.
9. r[trait.binding.mismatch] An argument whose implementation binds a different type is an error. Error: `unsatisfied-trait-bound`.
10. r[trait.binding.reachable] A binding counts as a bound reachable from its parameter.
11. r[trait.binding.reachable.example] In the implementation above, `T` is therefore constrained through `I`. The implementation satisfies the rule that every generic implementation parameter be constrained.

#### Binding Names

A binding may name an associated type that a supertrait declares:

```text complete lang/traits/generic-bounds-and-static-dispatch/supertrait-associated-binding.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

trait NamedSupplier < Supplier:
    fn name(&self) -> string

fn first[T, I < NamedSupplier[Item = T]](source: I) -> T:
    source.get()
```

1. r[trait.binding.scope] The bound type may name any parameter of the same generic parameter list.
2. r[trait.binding.name-reach] A binding name must be an associated type that the named trait declares or reaches through its supertraits, as `NamedSupplier` reaches `Supplier`'s `Item`. Naming anything else is an error. Error: `unknown-associated-type`.
3. r[trait.binding.name-reach.meaning] A binding of a supertrait's associated type constrains that supertrait's projection, so `I::Item` above equals `T`.
4. r[trait.binding.name-reach.ambiguous-type] When two different associated type declarations reachable that way have the name, the binding is ambiguous. An ambiguous binding is an error. Error: `ambiguous-associated-type`.
5. r[trait.binding.once] Each projection may be bound at most once in one generic parameter list.
6. r[trait.binding.once.error] A second binding of the same parameter's associated type, in the same bound or another bound, is an error. This holds even when both bindings name the same type. Error: `duplicate-associated-binding`.
7. r[trait.binding.once.elaborated] These two rules count written bindings only. A binding that arrives through a supertrait follows [`trait.binding.super.merge`](#r-trait.binding.super.merge) instead.

```text mixed lang/traits/generic-bounds-and-static-dispatch/unknown-associated-type.hd|lang/traits/generic-bounds-and-static-dispatch/duplicate-associated-binding.hd|lang/traits/generic-bounds-and-static-dispatch/ambiguous-associated-binding.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

fn first[T, I < Supplier[Element = T]](source: I) -> T:  # error: unknown-associated-type
    source.get()

fn second[T, I < Supplier[Item = T, Item = T]](source: I) -> T:  # error: duplicate-associated-binding
    source.get()

trait Named:
    type Item

trait Keyed:
    type Item

trait Record < Named & Keyed

fn third[T, R < Record[Item = T]](record: R) -> T:  # error: ambiguous-associated-type
    panic("unreachable")
```

> **Why.** As in Rust, a subtrait's bound can fix a supertrait's
> associated type without a second bound. Only a name that two supertraits
> declare separately needs the longer spelling.

#### Binding Positions

1. r[trait.binding.positions-key] Bindings appear in generic parameter bounds, in supertrait lists, in [associated type bounds](#associated-types), in [trait value types](#bound-associated-types), and in [requirement keys](11-requirements-and-suspension.md#r-req.key.binding).
2. r[trait.binding.rejected-trait-type] The trait of an `impl` header, a trait-qualified call, and a method reference do not accept them. The grammar reports an error there. Error: `syntax-error`.
3. r[trait.binding.non-trait] A binding in the arguments of a named type that is not a trait, as in `List[i32, Item = i32]`, is an error. Error: `unknown-associated-type`.
4. r[trait.binding.ambiguous-projection] A binding does not make an ambiguous projection unambiguous. When two bounds on `I` both declare `Item`, `I::Item` is still ambiguous even if one of them binds it. Error: `ambiguous-associated-type`.

```hd complete
trait Source:
    type Item
    fn get(&self) -> Self::Item

fn demo[S < Source[Item = i32]](s: S) -> i32:
    s.get()

trait Walk:
    type Out
    type Next < Walk[Out = i32]
    fn step(self) -> Self::Next
    fn out(&self) -> Self::Out

fn deep[I < Walk](walker: I) -> i32:
    walker.step().out()
```

#### Supertrait Bindings

A supertrait may bind an associated type of its trait, so every
implementation fixes it:

```text complete lang/traits/generic-bounds-and-static-dispatch/supertrait-binding.hd
use std.ops.Add

trait Summable < Add[Out = Self]

fn double[T < Summable & Copy](value: T) -> T:
    value + value
```

1. r[trait.binding.super.form] A trait in a supertrait list may bind associated types after its positional arguments, as a bound does.
2. r[trait.binding.super.meaning] `trait C < S[A, Out = U]` requires that a type `X` implementing `C` implement `S[A]` with `Out` equal to `U`, where `A` and `U` read `X` for `Self`.
3. r[trait.binding.super.projection] For a type parameter `T < C`, and for `Self` inside `C`, the projection is known to equal `U`. So `value + value` above has type `T`.
4. r[trait.binding.super.mismatch] An `impl C for X` whose implementation of `S[A]` binds `Out` to another type is an error. Error: `missing-supertrait-implementation`.
5. r[trait.binding.super.names] The rules of [Binding Names](#binding-names) apply to a supertrait list as to a generic parameter list.
6. r[trait.binding.super.merge] When two supertrait paths of a trait bind the same associated type to the same type, the bindings merge into one.
7. r[trait.binding.super.conflict] When the two paths bind it to different types, the trait declaration is an error. The diagnostic is reported at the declaring trait and names both paths. Error: `duplicate-associated-binding`.
8. r[trait.binding.super.conflict.bound] The bounds of one generic parameter follow the same two rules, as in `T < Numbers & Words`. A conflict there is reported on that parameter's bound list. The same conflict arises when a binding disagrees with the type fixed by that bound's supertraits. Consider `T < Prices[Item = string]` under `trait Prices < Source[Item = i32]`. Error: `duplicate-associated-binding`.

```text mixed lang/traits/generic-bounds-and-static-dispatch/supertrait-binding-diamond-merge.hd|lang/traits/generic-bounds-and-static-dispatch/supertrait-binding-conflict.hd
trait Source:
    type Item
    fn get(&self) -> Self::Item

trait Counts < Source[Item = i32]:
    fn count(&self) -> i32

trait Sums < Source[Item = i32]:
    fn sum(&self) -> i32

trait Stats < Counts & Sums  # valid: both paths bind Item = i32

trait Numbers < Source[Item = i32]

trait Words < Source[Item = string]

trait Both < Numbers & Words  # error: duplicate-associated-binding
```

> **Why.** Equal bindings say the same thing twice, as a diamond often
> does. Different ones would make `i32` and `string` equal inside every
> body that names the trait.

```text mixed lang/traits/generic-bounds-and-static-dispatch/supertrait-binding-mismatch.hd
use std.ops.Add

trait Summable < Add[Out = Self]

struct Money:
    cents: i64

impl Add for Money:
    type Out = i64
    fn add(self, rhs: Money) -> i64:
        self.cents + rhs.cents

impl Summable for Money  # error: missing-supertrait-implementation
```

## Dynamic Trait Values

A trait value is a shared or mutable reference to an object with dynamic
dispatch, written `&dyn Tr` or `&mut dyn Tr`:

```text complete lang/modules/prelude/prelude-surface.hd
fn print_display(value: &dyn Display) -> void $ Console:
    println(value.to_string())
```

1. r[trait.dyn.reference-form] A trait value type is written `&dyn Tr`, `&mut dyn Tr`, `*dyn Tr`, or `*mut dyn Tr`, for a trait `Tr`.
2. r[trait.dyn.reference-contents] A trait value reference refers to a concrete object and carries dispatch metadata for the trait.
3. r[trait.dyn.reference-keyword] A bare trait name in a type position is an error: its fix-it inserts `dyn` after an existing `&` or `&mut`, and writes `&dyn` otherwise. Error: `trait-used-as-type`.
4. r[trait.dyn.bare-value-rejected] A written `dyn Tr` is invalid as a value type, including within a container or alias. Error: `trait-used-as-type`.
5. r[trait.dyn.bare-value-no-fix] The bare trait value error has no fix-it.
6. r[trait.dyn.referent-descriptor] The descriptor `dyn Tr` is valid as the immediate referent of `&`, `&mut`, `*`, or `*mut`, optionally grouped, or as an inherent implementation target.
7. r[trait.dyn.reference-no-bare-read] Explicitly dereferencing a trait value reference would produce an unsized bare value and is an error. Error: `trait-used-as-type`.
8. r[trait.dyn.keyword.positions] The type positions include parameter, result, field, payload, and local annotation types, type arguments, and associated type bindings.
9. r[trait.dyn.keyword.bare] A trait stays bare where a trait, not a type, is named. This includes a bound, a supertrait list, an implementation header's trait, a requirement key, and a trait-qualified call.
10. r[trait.dyn.value-methods] The available methods of the trait and of its transitive supertraits, and the methods of an [inherent `impl dyn` block](#inherent-methods-on-dyn-types), may be called through the value. The concrete type's inherent methods may not.

```text mixed lang/types/trait-values-and-any/parameter-bare-trait.hd
trait Greet:
    fn greet(&self) -> string

fn demo(g: Greet) -> string:  # error: trait-used-as-type
    g.greet()
```

> **Why.** `&dyn` makes the reference and runtime dispatch explicit. A bound such as `T < Greet` stays fully monomorphized.

### Dyn Types

1. r[trait.dyn.except-fn] Every trait except `Fn` and `FnMut` may be used as a `dyn` type. No rule about a trait's members makes its `dyn` type invalid.
2. r[trait.dyn.member.unavailable] A member of the trait or of a supertrait that cannot work dynamically is unavailable on the `dyn` value.
3. r[trait.dyn.member.unavailable.error] Calling an unavailable member through a `dyn` value is an error, reported at the call. Error: `dyn-member-unavailable`.

Each kind of member is available or unavailable on a `dyn` value:

| Rule | Form | On a `dyn` value |
| --- | --- | --- |
| r[trait.dyn.member.assoc-function] Associated functions | an associated function, which has no `self` receiver | unavailable |
| r[trait.dyn.member.self] `Self` | a method that names `Self` anywhere other than its receiver | unavailable |
| r[trait.dyn.member.opaque-result] Opaque results | a method whose return annotation contains `impl Trait` | unavailable |
| r[trait.dyn.assoc-type.reference-values] Associated types | a method whose signature names an associated type | available; the `dyn` type binds every associated type, as `&dyn Supplier[Item = i32]` does |
| r[trait.dyn.member.type-param] Method type parameters | a method-level type parameter, whatever its bounds, as in `T < Display` or `T < Error` | unavailable |
| r[trait.dyn.member.where] Method bounds on enclosing parameters | a method with a `where` clause on the trait's parameters, as in `fn top_rank(&self) -> i32 where T < Rank` | unavailable |
| r[trait.dyn.member.row-parameter] Row parameters | a method-level row parameter | unavailable |
| r[trait.dyn.suspending] Suspending methods | a suspending method, such as `fn fetch!(&self) -> string` | available |

4. r[trait.dyn.member.other-with-opaque] Every method outside the unavailable categories above is available.
5. r[trait.dyn.generic-trait] Generic parameters of the trait itself are allowed when the value type names one complete instantiation.
6. r[trait.dyn.generic-trait.self-default] A trait value type that omits a parameter whose default names `Self` is an error, since no `Self` is known there. Error: `partial-generic-arguments`.
7. r[trait.dyn.opaque-result.no-slot] An opaque-result method has no dynamic dispatch table slot.
8. r[trait.dyn.opaque-result.hint] A diagnostic for calling an opaque-result method through a trait value reference suggests using a generic bound.
9. r[trait.dyn.type-param.no-slot] A method with a method-level type or row parameter has no dynamic dispatch table slot.
10. r[trait.dyn.type-param.hint] A diagnostic for calling such a method through a trait value names two ways to write it. One uses a generic bound on the caller. The other uses a parameter typed `&dyn Tr` or `*dyn Tr`, which passes the value explicitly.

A method with a type parameter of its own is unavailable, while the rest of
the trait works, and a generic bound still reaches it:

```text mixed lang/traits/dynamic-trait-values/a-method-with-its-own-type-parameter-through-a-dyn-value.hd
trait Ops:
    fn name(&self) -> string
    fn take[T](&self, a: T) -> T

fn generic[S < Ops](s: &S) -> i32:
    s.take(+1)

fn dynamic(s: &dyn Ops) -> void:
    s.name()
    s.take(+1)  # error: dyn-member-unavailable

trait Sink:
    fn put(&self, v: &dyn Display) -> void
```

A method that takes `Self` is unavailable, while the rest of the trait
works:

```text mixed lang/traits/dynamic-trait-values/dyn-self-parameter-unavailable.hd|lang/traits/dynamic-trait-values/impl-trait-method-dyn-call.hd
trait Versioned:
    fn version(&self) -> i32
    fn newer_than(self, other: Self) -> bool

fn audit(record: &dyn Versioned) -> bool:
    if record.version() > 0:
        return true
    record.newer_than(record)  # error: dyn-member-unavailable

trait Source:
    fn items(&self) -> impl Iterator[i32]

fn unavailable(source: &dyn Source) -> void:
    source.items()  # error: dyn-member-unavailable
```

> **Why.** A member is judged where it is called, as in Swift 5.7, so one
> unusual member never blocks a whole trait. An associated function has no
> receiver to dispatch on. A `Self` parameter needs the concrete type,
> which the `dyn` value has erased. A method's own type parameter needs one
> copy of the method per argument, which no dispatch table can name. A bound
> associated type makes every signature that uses it concrete.

See also: [Trait Values And `Any`](04-type-system.md#trait-values-and-any).

### Bound Associated Types

A trait value type binds the trait's associated types as a bound does:

```text complete lang/traits/dynamic-trait-values/trait-value-bound-associated-type.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

struct Constant:
    value: i32

impl Supplier for Constant:
    type Item = i32
    fn get(&self) -> i32: self.value

fn read(source: &dyn Supplier[Item = i32]) -> i32:
    source.get() + 1

fn first[T < Supplier](source: T) -> T::Item:
    source.get()

fn run() -> i32:
    let source: &dyn Supplier[Item = i32] = &Constant { value: 41 }
    first(source) + read(source)
```

1. r[trait.dyn.binding.form.reference-values] A trait value type may bind associated types after its positional arguments, as in `&dyn Supplier[Item = i32]`.
2. r[trait.dyn.binding.complete.reference-values] It must bind every associated type of the trait and of its supertraits. A binding that a supertrait list fixes counts as bound, so under `trait Sub < Super[Item = T]` the types `&dyn Sub` and `&dyn Sub[Item = T]` are one type. A trait value type that leaves one unbound is an error. Error: `invalid-dyn-type`.
3. r[trait.dyn.binding.self-fixed] A binding to `Self` that a supertrait list fixes, as in `trait Summable < Add[Out = Self]`, counts as bound. The trait value does not carry it, so `Out` stays a projection.
4. r[trait.dyn.binding.names] The rules of [Binding Names](#binding-names) apply, so a binding may name a supertrait's associated type. An unknown name is an error. Error: `unknown-associated-type`. An ambiguous name is an error. Error: `ambiguous-associated-type`.
5. r[trait.dyn.binding.signatures] Through the value, each projection in a method signature denotes its bound type, so `get` above returns `i32`.
6. r[trait.dyn.binding.reference-convert] A concrete reference converts to a trait value reference only when its referent's implementation binds each associated type to the bound type. Any other such conversion is an error. Error: `type-mismatch`.
7. r[trait.dyn.binding.identity] Two trait value types are the same type when they name the same trait instantiation and bind each associated type to the same type. Order does not matter.
8. r[trait.dyn.binding.widen.reference-values] Widening to a supertrait value keeps the bindings of the associated types that the supertrait reaches, so `&dyn NamedSupplier[Item = i32]` widens to `&dyn Supplier[Item = i32]`.

```text mixed lang/traits/dynamic-trait-values/trait-value-unbound-associated-type.hd|lang/traits/dynamic-trait-values/dyn-associated-function-bound.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

trait Factory:
    type Item
    fn count() -> i32

fn unbound(source: &dyn Supplier) -> void:  # error: invalid-dyn-type
    pass

fn total[F < Factory[Item = i32]]() -> i32:
    F::count()

fn with_function(factory: &dyn Factory[Item = i32]) -> i32:
    total::[*dyn Factory[Item = i32]]()  # error: unsatisfied-trait-bound
```

> **Why.** Rust accepts `&dyn Iterator<Item = T>`, and hd had simply not
> added the form. Once every associated type is bound, every method
> signature is concrete. An associated function still has no receiver to
> dispatch on, so it stays unavailable whatever the type binds.

### Supertrait Widening

1. r[trait.dyn.supertrait-methods] A child-trait bound or dynamic value exposes the methods of its transitive supertraits.
2. r[trait.dyn.widen] A dynamic child-trait value widens implicitly to a supertrait value, losing access to child-only methods.
3. r[trait.dyn.no-narrow] No conversion reverses the widening, so converting back is an error. Error: `type-mismatch`.
4. r[trait.dyn.recover] Only a value of `Inspectable` or of a trait that extends it can recover its concrete type, through [Runtime Type Identity](#runtime-type-identity).

```hd complete
trait Animal:
    fn name(&self) -> string

trait Dog < Animal:
    fn bark(&self) -> string

struct Pup:
    name: string

impl Animal for Pup:
    fn name(&self) -> string: self.name

impl Dog for Pup:
    fn bark(&self) -> string: "woof"

fn name_of(animal: &dyn Animal) -> string:
    animal.name()

fn demo(pup: Pup) -> string:
    name_of(&pup)   # the reference converts to Animal
```

### Trait Values As Bounds

```text complete lang/traits/dynamic-trait-values/dynamic-trait-value-satisfies-own-bound.hd
trait Named < Display:
    fn name(&self) -> string

fn show[T < Display](value: T) -> string:
    value.to_string()

fn tag[T < Named](value: T) -> string:
    value.name()

fn describe(named: &dyn Named, shown: &dyn Display) -> string:
    tag(named) + show(named) + show(shown)
```

1. r[trait.dyn.bound.reference] A trait value reference satisfies bounds on its trait and supertraits when every required member is available through that reference. A method with a type or row parameter of its own and a default body is not required: its default runs at the reference type. So is a `self` or `mut self` method with a default body, as `Iterator.count` is: the object cannot move out from behind the reference ([`trait.dyn.ref.by-value-self`](#r-trait.dyn.ref.by-value-self)). Either kind with no default is required, so such a trait is no bound a trait value reference meets. Error: `unsatisfied-trait-bound`.
2. r[trait.dyn.bound.reference-shared] A shared reference provides `&self` members; a `&mut self` member requires a mutable trait value reference.
3. r[trait.dyn.bound.reference-projection] Projections through such a bound use the associated types bound by the referenced trait value.
4. r[trait.dyn.bound.reference-binding] A bound's associated-type bindings and trait arguments must match the referenced trait value's bindings and arguments. Error: `unsatisfied-trait-bound`.
5. r[trait.dyn.bound.reference-dispatch] Calls through such a bound dispatch through the referenced trait value's table, except a member whose default runs at the reference type.
6. r[trait.dyn.bound.reference-no-impl] This adds no implementation and permits no trait value reference as an implementation target.


> **Why.** Generic code under `T < Tr` may call any member of `Tr`,
> including an associated function such as `T::create()`. The availability
> condition, with the bound associated types, keeps every such call
> meaningful for a `dyn` argument.

### Conversion To Trait Values

1. r[trait.dyn.convert.reference-values] Converting a concrete reference to a trait value reference requires an implementation of the trait for its referent type. A conversion without one is an error. Error: `type-mismatch`.
2. r[trait.dyn.convert.any-type] The concrete type can be composite or primitive.
3. r[trait.dyn.type-test] A dynamic trait value supports a type test only when its trait is `Inspectable` or extends it. The test recovers an exact concrete type.
4. r[trait.dyn.no-trait-test] No test asks whether a value implements another trait.

```hd complete
trait Greet:
    fn greet(&self) -> string

struct User:
    name: string

impl Greet for User:
    fn greet(&self) -> string: "hi"

fn demo(user: User) -> *dyn Greet:
    box(user)   # the box converts through the explicit implementation
```

See also: [Runtime Type Identity](#runtime-type-identity).

### Trait Value References

A **trait value reference**, written `&dyn Tr` or `&mut dyn Tr`, is a trait
value that is a reference: it refers to one object whose type implements
`Tr`. It is made only from a reference the program writes or already
holds, as in Rust: `&s`, `&mut s`, `&S { ... }`, or a `&S` value. Bare `dyn Tr` is not a value type.

```hd complete
trait Counter:
    fn bump(&mut self) -> void
    fn total(&self) -> i32

struct Tally:
    n: i32

impl Counter for Tally:
    fn bump(&mut self) -> void:
        self.n += 1
    fn total(&self) -> i32:
        self.n

fn demo() -> i32:
    let mut tally = Tally { n: 0 }
    let shared: &mut dyn Counter = &mut tally
    shared.bump()                              # changes `tally`
    let fresh: &dyn Counter = &Tally { n: 5 }  # a new object
    tally.bump()
    tally.n + fresh.total()                    # 2 + 5
```

1. r[trait.dyn.ref.form] `&dyn Tr` and `&mut dyn Tr` are trait value references. They are reference types, as [Reference Types](13-values-and-references.md#reference-types) defines.
2. r[trait.dyn.ref.share] `&S` converts implicitly to `&dyn Tr`, and `&mut S` to `&mut dyn Tr`, when `S` implements `Tr`. The result refers to the place the source refers to.
3. r[trait.dyn.ref.written] A value that is no reference never converts to `&dyn Tr` or `&mut dyn Tr`. Using one where a trait value reference is expected is an error, so a new object is written `&e` or `&mut e`, as in `&S { ... }`. Error: `type-mismatch`.
4. r[trait.dyn.ref.written.reference-fix.reference-values] The error's fix-it writes `&` before the value, or `&mut` where `&mut dyn Tr` is expected, for a place or struct literal whose type implements `Tr`. No fix-it offers `&mut` on a readonly view.
5. r[trait.dyn.ref.convert.impl] Either conversion is an error when `S` does not implement `Tr` explicitly. Error: `type-mismatch`.
6. r[trait.dyn.ref.weaken] `&mut dyn Tr` converts implicitly to `&dyn Tr`, and both refer to the same object.
7. r[trait.dyn.ref.no-upgrade] `&dyn Tr` and `&S` never convert to `&mut dyn Tr`. Error: `mutable-upgrade`.
8. r[trait.dyn.ref.widen] A child trait value reference converts implicitly to a supertrait value reference of the same mutability, which refers to the same object.
9. r[trait.dyn.ref.member] Through `&dyn Tr`, the methods declared `&self` are available. Through `&mut dyn Tr`, the methods declared `&mut self` are available too.
10. r[trait.dyn.ref.member.mut] Calling a `&mut self` method through `&dyn Tr` is an error. Its fix-it writes `&mut dyn` in the declared type of the receiver binding. Error: `not-writable`.
11. r[trait.dyn.ref.member.other.reference-values] Other members follow [Dyn Types](#dyn-types).
12. r[trait.dyn.ref.write-ref-receiver] A method declared `&mut self` or `*mut self`, called through a trait value reference, changes the object the reference refers to. Through a reference converted from `&mut s`, that object is `s` itself.
13. r[trait.dyn.ref.by-value-self] A method declared `self` or `mut self` takes the object by value. Calling one through a trait value reference is an error. The object cannot move out from behind the reference. Its type, unknown there, may not be `Copy`. The message suggests declaring the method `&self`, or calling it on the concrete value. Error: `move-out-of-place`.
14. r[trait.dyn.ref.identity] `is` on two trait value references compares the places they refer to, by [`ref.identity.same-place`](13-values-and-references.md#r-ref.identity.same-place). Two conversions of one `&s` refer to one place, and two conversions of `&e` on a value refer to two new objects.
15. r[trait.dyn.ref.no-store] `*r = v` and `*r op= v` with a trait value reference `r` are errors, since `r` does not know the type of what it refers to. Error: `type-mismatch`.
16. r[trait.dyn.ref.counted] `*dyn Tr` and `*mut dyn Tr` are counted trait value references. Each rule of this section holds for them with `*` in place of `&` on both sides of a conversion, so `*mut S` converts to `*mut dyn Tr`.
17. r[trait.dyn.ref.counted.lend] A counted trait value reference lends itself as a local one, as [`ref.convert.lend`](13-values-and-references.md#r-ref.convert.lend) states: `*dyn Tr` converts to `&dyn Tr`.
18. r[trait.dyn.ref.counted.member] Through `*dyn Tr`, the methods declared `*self` are available too, and through `*mut dyn Tr` also those declared `*mut self`.
19. r[trait.dyn.ref.counted.new] Where `*dyn Tr` or `*mut dyn Tr` is expected, a new object is written `box(e)`, as in `box(S { ... })`. A value that is no reference is an error there, as for `&dyn Tr`. Error: `type-mismatch`.

```text mixed lang/traits/dynamic-trait-values/dyn-ref-mut-method-through-shared.hd|lang/traits/dynamic-trait-values/dyn-ref-mutable-upgrade.hd|lang/traits/dynamic-trait-values/dyn-ref-value-mutable.hd
trait Counter:
    fn bump(&mut self) -> void

fn poke(counter: &dyn Counter) -> void:
    counter.bump()  # error: not-writable

fn upgrade(counter: *dyn Counter) -> *mut dyn Counter:
    counter  # error: mutable-upgrade

trait Named:
    fn name(self) -> string

fn show(named: &dyn Named) -> string:
    named.name()  # error: move-out-of-place

struct Tally:
    n: i32

impl Counter for Tally:
    fn bump(&mut self) -> void:
        self.n += 1

fn count(counter: &mut dyn Counter) -> void:
    counter.bump()

fn demo() -> i32:
    let mut tally = Tally { n: 0 }
    # The fix-it writes `count(&mut tally)`.
    count(tally)  # error: type-mismatch
    tally.n
```

> **Why.** A trait value reference is how a callee changes what the
> caller holds. A conversion that made a new object for a value would
> drop the callee's writes. The program writes the `&` that says which
> object it means, as Rust requires. Writing `&mut` says that methods
> called through it may change the object.
>
> A `self` method would move
> an object of unknown type out from behind the reference, which Rust
> also refuses. A generic bound still calls it on the concrete value. A method call's receiver
> still takes its address, by
> [`fn.method.auto-address`](07-functions.md#r-fn.method.auto-address).

See also: [Values And References](13-values-and-references.md),
[Reference Receivers](07-functions.md#reference-receivers).

## `Any`

`Any` is the universal empty trait.

1. r[trait.any.universal] `Any` is the universal empty trait.
2. r[trait.any.all] Every value type, including an optional type, implements `Any` automatically.
3. r[trait.any.never] `never` implements `Any` as well, by [`types.any.never`](04-type-system.md#r-types.any.never).
4. r[trait.any.erases.reference-values] The reference type `&dyn Any` hides its referent's concrete type and exposes no type-specific methods.
5. r[trait.any.optional.reference-values] A reference to an optional value erases to `&dyn Any` like a reference to any other enum value.
6. r[trait.any.none.reference-values] A bare `.None` still needs an expected optional type: `let value: &dyn Any = &.None` is an error, while `let value: (&dyn Any)? = .None` is valid. Error: `missing-contextual-enum-type`.

```text mixed lang/types/optional-types/none-to-any.hd
let invalid: *dyn Any = &.None  # error: missing-contextual-enum-type
```

## Sealed Traits

A **sealed trait** is a standard trait whose implementations only the
compiler and the standard library supply.

| Rule | Trait | Implemented for |
| --- | --- | --- |
| r[trait.sealed.any] Any | `Any` | every value type ([`Any`](#any)) |
| r[trait.sealed.anyval-members] AnyVal | `AnyVal` | the primitive types, `string`, tuples (`void` included), enums (optionals and `Result` included), structs, `List`, `Map`, function types, and newtypes over them ([Trait Values And `Any`](04-type-system.md#trait-values-and-any)) |
| r[trait.sealed.anyref-members] AnyRef | `AnyRef` | the reference types, trait value references included, and the types whose values are shared objects, which lists and maps are not ([Trait Values And `Any`](04-type-system.md#trait-values-and-any)) |
| r[trait.sealed.inspectable] Inspectable | `Inspectable` | the inspectable types ([Inspectable Types](#inspectable-types)) |
| r[trait.sealed.structure] Structure | `Structure` | each derivation's target, while its template is instantiated ([The Structure Trait](14-annotations.md#the-structure-trait)) |
| r[trait.sealed.union-type] UnionType | `UnionType` | every union type ([Union Trait Templates](#union-trait-templates)) |
| r[trait.sealed.num] Num | `Num` | every integer and floating-point type ([Numeric Traits](#numeric-traits)) |
| r[trait.sealed.integer] Integer | `Integer` | `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, and `usize` ([Numeric Traits](#numeric-traits)) |
| r[trait.sealed.float] Float | `Float` | `f32` and `f64` ([Numeric Traits](#numeric-traits)) |
| r[trait.sealed.tuple] Tuple | `Tuple` | every tuple type ([Function Type Constructors](07-functions.md#function-type-constructors)) |
| r[trait.sealed.fn-read-only] Fn | `Fn` | every plain function type, except for values that [Read-Only Fn Closures](07-functions.md#r-fn.trait.read-only) leave with `FnMut` only ([Static Fn Bounds](07-functions.md#static-fn-bounds)) |
| r[trait.sealed.fn-mut] FnMut | `FnMut` | every plain function type ([FnMut Bounds](07-functions.md#fnmut-bounds)) |
| r[trait.sealed.copy] Copy | `Copy` | every type that holds no `&mut`, no type declared `impl !Copy`, and no type parameter that is not `Copy` ([Copy](13-values-and-references.md#copy)) |
| r[trait.sealed.marker] Marker | `Marker` | every type, so it constrains only the traits that extend it ([Markers](10-modules.md#markers)) |
| r[trait.sealed.send] Send | `Send` | the types whose parts are `Send`, and the types the standard library implements it for ([Markers](10-modules.md#markers)) |
| r[trait.sealed.wire] Wire | `Wire` | the types whose parts are `Wire`, remote references, and the types the standard library implements it for ([Markers](10-modules.md#markers)) |
| r[trait.sealed.remote] Remote | `Remote` | every type, so it constrains only the traits that extend it ([Remote Traits](10-modules.md#remote-traits)) |
| r[trait.sealed.atomic-value] AtomicValue | `std.sync.AtomicValue` | `bool`, `i32`, `u32`, `i64`, `u64` and `usize` ([Atomic](../std/sync.md#atomic)) |
| r[trait.sealed.atomic-int] AtomicInt | `std.sync.AtomicInt` | `i32`, `u32`, `i64`, `u64` and `usize` ([Atomic](../std/sync.md#atomic)) |
| r[trait.sealed.lane] Lane | `std.simd.Lane` | `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, `f32` and `f64` ([SIMD Types](04-type-system.md#simd-types)) |
| r[trait.sealed.int-lane] IntLane | `std.simd.IntLane` | `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32` and `u64` |
| r[trait.sealed.float-lane] FloatLane | `std.simd.FloatLane` | `f32` and `f64` |
| r[trait.sealed.signed-lane] SignedLane | `std.simd.SignedLane` | `i8`, `i16`, `i32`, `i64`, `f32` and `f64`, the lanes unary `-` accepts ([`expr.arith.unary-minus`](05-expressions.md#r-expr.arith.unary-minus)) |

1. r[trait.sealed.definition] A sealed trait is a standard trait whose implementations only the compiler and the standard library supply.
2. r[trait.sealed.list] The sealed traits are those in the table above.
3. r[trait.sealed.use-positions-structure] User code may name a sealed trait in a bound, as a supertrait, and as a `dyn` type that [`trait.dyn.except-fn`](#r-trait.dyn.except-fn) allows. `Structure` is the exception: it may be named only where [`annot.structure.named-positions`](14-annotations.md#r-annot.structure.named-positions) allows.
4. r[trait.sealed.no-user-impl] User code cannot implement a sealed trait.
5. r[trait.sealed.user-impl] An `impl` of a sealed trait outside the standard library is an error, reported on the `impl` line, whatever its target. Error: `sealed-trait-implementation`.

```text mixed lang/traits/sealed-traits/inspectable-user-implementation.hd|lang/types/trait-values-and-any/user-anyref-implementation.hd|lang/traits/sealed-traits/fn-trait-user-impl.hd
use std.ops.Fn
use std.meta.{Inspectable, TypeId}

struct User:
    name: string

struct Handle: pass

impl Inspectable for User:  # error: sealed-trait-implementation
    fn runtime_type(&self) -> TypeId: TypeId::of::[string]()

impl AnyRef for Handle  # error: sealed-trait-implementation

impl Fn[(i32,), i32, $()] for Handle:  # error: sealed-trait-implementation
    fn call(&self, args: (i32,)) -> i32: args._0
```

### Compiler-Supplied Implementations

1. r[trait.sealed.supplied] The compiler supplies the implementations listed for each sealed trait.
2. r[trait.sealed.behaves] A compiler-supplied implementation behaves like an explicit one: it satisfies bounds, constructs dynamic trait values, and counts for supertrait checks.
3. r[trait.sealed.no-replace] A compiler-supplied implementation cannot be replaced or overridden.
4. r[trait.sealed.member-names] A trait may have a sealed trait as a direct or transitive supertrait. Such a trait must not declare a member with the name of one of that sealed trait's members.
5. r[trait.sealed.member-names.impl] An implementation of such a trait must not write such a member either.
6. r[trait.sealed.member-names.error] Either is an error, reported on the member, in place of `duplicate-trait-member`. Error: `sealed-trait-implementation`.
7. r[trait.sealed.inherent-ok] An inherent method with the same name is allowed.
8. r[trait.sealed.inherent-lookup] Ordinary method lookup finds that inherent method on the concrete type, and it changes nothing that the compiler-supplied implementation reports.

```hd complete
use std.meta.Inspectable

struct User:
    name: string

fn id_of(value: User) -> string:
    "${value.runtime_type()}"   # no impl Inspectable for User written: the compiler supplies it
```

### Extending A Sealed Trait

1. r[trait.sealed.extend] A trait that extends a sealed trait is declared and implemented normally.
2. r[trait.sealed.extend.members] Its implementation writes only the child's members; the sealed supertrait's implementation comes from the compiler.
3. r[trait.sealed.extend.missing] When the target is not a type the compiler supplies the sealed trait for, the implementation is an error, as for any missing supertrait. Error: `missing-supertrait-implementation`.

```hd complete
use std.meta.Inspectable

trait Named < Inspectable:
    fn type_name(&self) -> string

struct User:
    name: string

impl Named for User:
    fn type_name(&self) -> string: "User"
```

### Numeric Traits

`std.num` declares three sealed traits for the primitive number types, so
generic code can compute over any of them:

```text complete lang/traits/sealed-traits/num-traits.hd|lang/traits/sealed-traits/num-traits-run.hd
use std.num.Num

fn sum[T < Num](items: List[T]) -> T:
    let total = T::zero()
    for item in items:
        total = total + item
    total

fn kilo[N < Num](n: N) -> N:
    n * N::from_i64(1000)
```

`Num` is declared in this shape:

```text type-fragment
pub trait Num < AnyVal & PartialOrd & Display & Add[Out = Self] & Sub[Out = Self] & Mul[Out = Self] & Div[Out = Self] & Rem[Out = Self]:
    fn zero() -> Self
    fn one() -> Self
    fn from_i64(n: i64) -> Self
```

| Rule | Trait | Supertraits |
| --- | --- | --- |
| r[trait.num.num-ordered] Num | `Num` | `AnyVal`, `PartialOrd` (and so `Eq`), `Display`, and `Add`, `Sub`, `Mul`, `Div`, and `Rem`, each as `[Out = Self]` |
| r[trait.num.integer] Integer | `Integer` | `Num`, `Ord`, `BitAnd`, `BitOr`, and `BitXor`, each as `[Out = Self]`, `Not[Out = Self]`, `Shl[u32, Out = Self]`, and `Shr[u32, Out = Self]` |
| r[trait.num.float] Float | `Float` | `Num`, `PartialOrd`, and `Neg[Out = Self]` |

1. r[trait.num.module] `std.num` declares `Num`, `Integer`, and `Float`, with the supertraits in the table above.
2. r[trait.num.sealed] The sealed number traits are `Num`, `Integer`, `Float`, `Signed`, and `Unsigned` in `std.num`. Only the standard library implements them. The last two extend `Integer` and apply to the signed and unsigned integer types respectively.
3. r[trait.num.not-newtypes] A newtype over a number, such as `type Meters(i64)`, and a library number type, such as a `BigInt`, are not `Num`. They implement the operator traits they need by hand.
4. r[trait.num.members.core] `Num` declares `zero`, `one`, and `from_i64`.
5. r[trait.num.zero-one] `T::zero()` and `T::one()` are the values 0 and 1 of `T`. A numeric literal never has a type parameter's type, so generic code builds constants from these functions.
6. r[trait.num.from-i64-checked] `T::from_i64(n)` is checked in every build. For an integer type `T`, it returns `n` as a `T` when `T` can hold it, and otherwise panics with `integer-overflow`. A floating-point type takes the nearest value.
7. r[trait.num.from-i64-cast] A [numeric cast](04-type-system.md#numeric-casts) `T(n)` stays the way to wrap.
8. r[trait.num.division] `/` and `%` keep each type's own meaning under `Num`. Integer division truncates and panics on a zero divisor, and floating-point division follows IEEE 754.
9. r[trait.num.std-operators] The standard library's operator implementations behave as the built-in operators do.
10. r[trait.num.integer.max-value] `Integer` declares `fn max_value() -> Self`, which returns the greatest value its integer type can hold.
11. r[trait.num.integer.min-value] `Integer` declares `fn min_value() -> Self`, which returns the least value its integer type can hold.

The limit methods are callable as `i32::max_value()` or, through an
`Integer` bound, as `N::max_value()`; `min_value` follows the same form.

```text mixed lang/traits/sealed-traits/num-bound-newtype.hd
use std.num.Num

type Meters(i64)

fn sum[T < Num](items: List[T]) -> T:
    let total = T::zero()
    for item in items:
        total = total + item
    total

fn total(items: List[Meters]) -> Meters:
    sum(items)  # error: unsatisfied-trait-bound
```

A library number type implements the operator and comparison traits
directly, never `Num`:

```text mixed lang/traits/sealed-traits/num-sealed-user-number.hd
use std.num.Num
use std.ops.Add

struct Cents:
    value: i64

impl Add for Cents:
    type Out = Cents
    fn add(self, rhs: Cents) -> Cents:
        Cents { value: self.value + rhs.value }

impl Eq for Cents:
    fn eq(&self, other: &Cents) -> bool:
        self.value == other.value

impl Num for Cents:  # error: sealed-trait-implementation
    fn zero() -> Cents: Cents { value: 0 }
    fn one() -> Cents: Cents { value: 1 }
    fn from_i64(n: i64) -> Cents: Cents { value: n }
```

> **Note.** The stdlib chapter [Num](../std/num.md) specifies those
> methods, such as `checked_add` on every integer type and `is_nan` on `f64`.

> **Why.** Sealing keeps the families to types whose operators the compiler
> knows. `zero` and `one` replace polymorphic literals, the simpler model of
> Rust's `num-traits` rather than Haskell's `fromInteger`.

See also: [Operator Traits](05-expressions.md#operator-traits),
[Supertrait Bindings](#supertrait-bindings), and the stdlib chapter
[Num](../std/num.md).

## Runtime Type Identity

The standard module `std.meta` lets a program erase a value so that its
concrete type can be recovered later:

```text illustrative-pseudocode
trait Inspectable:
    fn runtime_type(&self) -> TypeId

impl dyn Inspectable:
    pub fn downcast_ref[T < Inspectable](&self) -> (&T)?
    pub fn downcast_mut[T < Inspectable](&mut self) -> (&mut T)?

impl TypeId:
    pub fn of[T < Inspectable]() -> TypeId
```

1. r[trait.rtti.module] The standard module `std.meta` lets a program erase a value so that its concrete type can be recovered later.
2. r[trait.rtti.reference-imports] Its names are not prelude names; code imports them, as in `use std.meta.{Inspectable, TypeId}`.
3. r[trait.rtti.reference-surface] The block above lists the public surface.
4. r[trait.rtti.reference-bodies] The compiler supplies the bodies of `downcast_ref` and `downcast_mut`.

### `Inspectable` And `TypeId`

1. r[trait.inspect.sealed] `Inspectable` is a sealed trait.
2. r[trait.inspect.dyn] `Inspectable` may be used as a `dyn` type, as every trait but `Fn` and `FnMut` may; its only trait member is `runtime_type`.
3. r[trait.inspect.supplied] The compiler supplies its implementation for every [inspectable type](#inspectable-types).
4. r[trait.inspect.supplied.reference-methods] The implementation provides `runtime_type`; inherent recovery methods add no vtable requirement.
5. r[trait.inspect.runtime-type] `value.runtime_type()` returns the `TypeId` of the value's recorded type.
6. r[trait.inspect.static] For a value whose static type is concrete, the recorded type is its static type.
7. r[trait.inspect.dynamic] For a dynamic value of `Inspectable`, it is the concrete type recorded when the value was erased, never the trait. The same holds for a dynamic value of a trait that has `Inspectable` as a supertrait.
8. r[trait.inspectable.counted-reference] A counted reference type is inspectable when its referent is inspectable or is a trait value type. A local reference type is not.
9. r[trait.inspect.reference-recorded] For a trait value reference, `runtime_type()` returns the runtime identity of the concrete referent whose reference was erased.
10. r[trait.inspect.relaxed] `Inspectable` does not imply `Copy` ([`ref.copy.trait.explicit`](13-values-and-references.md#r-ref.copy.trait.explicit)), so a type declared `impl !Copy` is inspectable and has `runtime_type()`.

```hd complete
use std.meta.Inspectable

fn id_of[T < Inspectable](value: T) -> string:
    "${value.runtime_type()}"
```

See also: [Trait Values And `Any`](04-type-system.md#trait-values-and-any).

#### `TypeId` Values

1. r[trait.typeid.opaque-struct] `TypeId` is an opaque struct, a value that copies as any struct does. User code cannot construct one or read its fields.
2. r[trait.typeid.traits] `TypeId` implements `Eq`, `Hash`, and `Display`.
3. r[trait.typeid.of] `TypeId` has the associated function `TypeId::of::[T]()`, which returns the `TypeId` of `T`.
4. r[trait.typeid.equality] Equality holds exactly when two `TypeId` values denote the same runtime identity, as defined below.
5. r[trait.typeid.no-ops] `TypeId` has no other operations. It exposes no type arguments, fields, or shape.
6. r[trait.typeid.no-trait-query] A `TypeId` cannot answer whether a type implements a trait, and nothing can be constructed or called through it.

```hd complete
use std.meta.TypeId

fn same_type() -> bool:
    TypeId::of::[i32]() == TypeId::of::[i32]()
```

#### Runtime Identity

1. r[trait.identity.definition] Two types have the same **runtime identity** when they are the same declaration applied to type arguments that have the same runtime identity.
2. r[trait.identity.normalize] Runtime identity is compared after transparent aliases are expanded.
3. r[trait.identity.declarations] For this rule the primitive types, `string`, `List`, `Map`, each tuple arity, and `Any` count as declarations, and `void` is the tuple of arity zero.
4. r[trait.identity.trait-value] A trait value type is its trait declaration applied to its arguments.

The rules have these consequences:

| Rule | Types | Runtime identity |
| --- | --- | --- |
| r[trait.identity.alias] Alias | a transparent alias and its target | the same |
| r[trait.identity.newtype] Newtype | a newtype and its base type | different |
| r[trait.identity.reference-permission] Reference permission | `&User` and `&mut User` | different |
| r[trait.identity.arguments] Arguments | `Box[User]` and `Box[Post]` | different |
| r[trait.identity.no-conversion.reference-values] No conversion | `i32` and `i64`; `User` and `User?`; `List[FsError]` and `List[*dyn Error]` | different: no numeric conversion, optional injection, or variance applies |
| r[trait.identity.modules] Modules | two declarations named `User` in different modules | different |

See also: [Transparent Aliases And Newtypes](04-type-system.md#transparent-aliases-and-newtypes).

```hd complete
use std.meta.TypeId

fn demo() -> bool:
    TypeId::of::[List[i32]]() == TypeId::of::[List[i32]]()
```

#### Stability And Printing

1. r[trait.typeid.build] A `TypeId` depends only on which [compiled program](11-requirements-and-suspension.md#r-req.determinism.same-program) runs.
2. r[trait.typeid.stable] Its equality, hash, and printable name are therefore the same in every program instance, process, and run of one build.
3. r[trait.typeid.cross-build] They carry no promise across builds.
4. r[trait.typeid.boundary] A `TypeId` is not boundary-safe.
5. r[trait.typeid.name] The printable name, produced by `Display`, spells the type canonically, as the table below defines.
6. r[trait.typeid.name.no-parse] The name is for people and logs; nothing parses it back into a type.

| Rule | Type | Printable name |
| --- | --- | --- |
| r[trait.typeid.name.prelude] Prelude name | a prelude name | written as it is, as in `i32`, `string`, `List[string]`, or `Map[string, i32]` |
| r[trait.typeid.name.qualified] Other declaration | every other nominal declaration, including the trait of a trait value type | its absolute qualified name, as in `std.error.Error` |
| r[trait.typeid.name.package] Package declaration | a declaration in a package | the package name from `hd.toml` with each `-` written `_`, then the module path and the name, as in `acme_shop.model.User` |
| r[trait.typeid.name.single-file] Single-file declaration | a declaration in a [single-file program](10-modules.md#single-file-programs) | the file's stem, then the name, as in `shop.User` in `shop.hd` |
| r[trait.typeid.name.reference] Reference | `&T` or `&mut T` | `&` or `&mut ` followed by the canonical name of `T` |
| r[trait.typeid.name.counted-reference] Counted reference | `*T` or `*mut T` | `*` or `*mut ` followed by the canonical name of `T` |
| r[trait.typeid.name.option] Option | `Option[T]` | `T?` |
| r[trait.typeid.name.tuple] Tuple | a tuple | `(A, B)`; the empty tuple, `void` included, is `()` |
| r[trait.typeid.name.separator] Separator | elements and type arguments | separated by `, ` |

> **Note.** A tag that must persist is an explicit value with its own
> versioning.

```hd complete
use std.meta.TypeId

fn demo() -> string:
    "${TypeId::of::[i32]()}"   # "i32"
```

See also: [Runtime Boundary](11-requirements-and-suspension.md#runtime-boundary),
[Wasm Boundary](10-modules.md#wasm-boundary).

### Inspectable Types

The compiler supplies `Inspectable` for exactly the **inspectable types**:

| Rule | Inspectable type |
| --- | --- |
| r[trait.inspectable.primitive] Primitive | the primitive types and `string` |
| r[trait.inspectable.declared] Declared | a struct, enum, or newtype declared at module level, public or private, applied to inspectable type arguments |
| r[trait.inspectable.collections] Collection | `List[T]` and `Map[K, V]` with inspectable type arguments, and tuples of inspectable elements |
| r[trait.inspectable.union] Union | a union whose members are inspectable |
| r[trait.inspectable.counted-reference-type] Counted reference | a counted reference, `*T` or `*mut T`, whose referent is inspectable or is a trait value type |
| r[trait.inspectable.parameter] Type parameter | a type parameter bounded by `Inspectable` or by a trait that has it as a supertrait |

1. r[trait.inspectable.exact] The compiler supplies `Inspectable` for exactly the types in the table above.
2. r[trait.inspectable.option] The declared case includes `Option` and `Result`, so `T?` is inspectable when `T` is.
3. r[trait.inspectable.fields] What the fields hold does not matter. A struct with a function-typed field, and a newtype over a function type, are inspectable, because identity is the declaration.
5. r[trait.inspectable.argument-examples.reference-values] `List[*dyn Display]`, `Result[void, FsError]`, and `Map[string, *dyn Any]` are inspectable.

```hd complete
use std.meta.TypeId

fn demo() -> string:
    "${TypeId::of::[List[i32]]()}"   # inspectable: a collection of an inspectable argument
```

#### Types That Are Not Inspectable

These types are not inspectable, as values or as type arguments:

| Rule | Not inspectable |
| --- | --- |
| r[trait.inspectable.not.function] Function | function types, spelled or as the constructors `Fn` and `SuspendFn` from `std.ops`, closures, and function values |
| r[trait.inspectable.not.suspend] Suspension | `Suspend[T]` and suspension frames |
| r[trait.inspectable.not.local] Local declaration | struct, enum, newtype, and trait declarations local to a block suite |
| r[trait.inspectable.not.local-reference] Local reference | a type that [holds a local reference](13-values-and-references.md#r-ref.local.holding): `&T`, `&mut T`, and a struct or enum with a lifetime argument, at any depth, such as `List[&T]`, `Option[&T]` or `View['a]` |
| r[trait.inspectable.not.never] Never | `never` |
| r[trait.inspectable.not.argument] Argument | a type applied to a non-inspectable argument, such as `Box[fn() -> i32]` |
| r[trait.inspectable.not.parameter] Unbounded parameter | a type parameter without an `Inspectable` bound |

> **Why.** A recovered value carries no origin, so a local reference behind
> `&dyn Inspectable` would outlive its place. Rust's `Any` requires
> `'static` for the same reason.

```text mixed lang/traits/runtime-type-identity/closure-not-inspectable.hd
use std.meta.Inspectable

fn erase() -> void:
    let erased: &dyn Inspectable = fn(x: i32) -> i32: x + 1   # error: type-mismatch
    pass
```

### Erasure To `Inspectable`

A concrete reference converts to `&dyn Inspectable` by an expected type.

1. r[trait.erase.expected.reference-values] A concrete reference converts to `&dyn Inspectable` when its referent is inspectable, by [Trait Value References](#trait-value-references).
2. r[trait.erase.no-cast] There is no cast operator.
3. r[trait.erase.child-impl] A trait that extends `Inspectable` still needs its own explicit implementation; only its `Inspectable` part is supplied. Converting a value without one is an error. Error: `type-mismatch`.
4. r[trait.erase.recorded.reference-values] The recorded type is the static type of the referent at the erasure site.
5. r[trait.erase.parameter] For a value of a type parameter `T < Inspectable`, the recorded type is the type `T` is instantiated with, which the bound supplies at run time.
6. r[trait.erase.built] A value built from `T`, such as a `Box[T]`, records `Box` applied to that type.
7. r[trait.erase.bound-required.reference-values] Erasing a reference to a type parameter requires an `Inspectable` bound on its referent type. A reference without that evidence is not assignable to `&dyn Inspectable`. Error: `type-mismatch`.
8. r[trait.erase.widen.reference-values] Widening a dynamic value of a trait that extends `Inspectable` to `Inspectable` is ordinary supertrait widening, by [`trait.dyn.ref.widen`](09-traits.md#r-trait.dyn.ref.widen).
9. r[trait.erase.keeps] The widened value keeps its recorded concrete type. Nothing is wrapped twice.

```text complete lang/traits/runtime-type-identity/inspectable-erasure-example.hd
use std.meta.{Inspectable, TypeId}

struct Box[T]:
    value: T

fn erase[T < Inspectable & 'static](value: T) -> *dyn Inspectable:
    box(Box { value: value })

fn is_int_box(value: &dyn Inspectable) -> bool:
    value.runtime_type() == TypeId::of::[Box[i32]]()

fn read_box(value: *dyn Inspectable) -> i32:
    match value.downcast_ref::[Box[i32]]().map(fn(found): *found):
        .Some(found) => found.value
        .None => 0
```

With `let one: i32 = 1`, `erase(one)` records `Box[i32]`, so `is_int_box`
returns `true` for it and `read_box` returns `1`. `erase(1)` records
`Box[usize]`, by the
[default type](04-type-system.md#r-types.literal.local.default).
`erase("one")` records `Box[string]`, and both functions take their other
branch.

```text mixed lang/traits/runtime-type-identity/generic-erasure-without-bound.hd
use std.meta.Inspectable

fn erase[T](value: T) -> *dyn Inspectable:
    value  # error: type-mismatch
```

See also: [Assignability And Coercion](04-type-system.md#assignability-and-coercion).

### Recovering A Concrete Type

1. r[trait.downcast.shared-local-reference] `value.downcast_ref::[T]()` on `&dyn Inspectable` returns `.Some` of a `&T` exactly when its recorded concrete type has `T`'s runtime identity, and `.None` otherwise.
2. r[trait.downcast.mutable-local-reference] `value.downcast_mut::[T]()` on `&mut dyn Inspectable` performs the same test and returns `Option[&mut T]`.
3. r[trait.downcast.reference-identity] The recovered reference refers to the original place, so `is` holds between it and the reference erased to the trait value.
4. r[trait.downcast.exact.reference-values] Type arguments must match exactly: an erased `Box[i32]` is not a `Box[i64]`, and an erased `List[FsError]` is not a `List[*dyn Error]`.
5. r[trait.downcast.no-conversion] No variance, numeric conversion, optional unwrapping, newtype unwrapping, or supertrait search takes place.
6. r[trait.downcast.optional-local-reference] An erased reference to `User?` is recovered with target `User?`, giving `Option[&User?]`, and never with target `User`.
7. r[trait.downcast.copy-through-reference] Dereferencing the recovered reference with `*found` copies its value under the ordinary value-copy rules.
8. r[trait.downcast.non-copy-target] The target `T` has no `Copy` bound, so a type declared `impl !Copy` is recovered as a reference like any other.
9. r[trait.downcast.non-copy-copy-out] Copying such a recovered value out with `*found` reads it from behind a reference, which [`ref.move.out-of-place`](13-values-and-references.md#r-ref.move.out-of-place) rejects. Error: `move-out-of-place`.

```hd complete
use std.meta.Inspectable

struct User:
    name: string

fn user_name(value: &dyn Inspectable) -> string:
    match value.downcast_ref::[User]():
        .Some(user) => user.name
        .None => "not a user"

fn number(value: &dyn Inspectable) -> i32:
    match value.downcast_ref::[i32]():
        .Some(found) => *found
        .None => -1
```

> **Why.** Recovery preserves the erased reference; copying remains the
> ordinary `*found` operation for structs, enums and other values.

#### Ordinary Rules For Recovery

1. r[trait.downcast.reference-methods.reference-values] `downcast_ref` and `downcast_mut` are reference-receiver methods in the inherent blocks of `dyn Inspectable` and `dyn Error`.
2. r[trait.downcast.local-receiver] The methods take `&self` and `&mut self`, and their dependent results are elided to `self` by [`ref.dep.elide`](13-values-and-references.md#r-ref.dep.elide). A `*dyn Tr` or `*mut dyn Tr` calls the same methods by lending itself as [`ref.convert.lend`](13-values-and-references.md#r-ref.convert.lend) defines.
3. r[trait.downcast.reference-receivers.reference-values] The ordinary reference-receiver rules govern both recovery methods.
4. r[trait.downcast.evidence] The `Inspectable` evidence for `T`, passed with each call like the evidence for any bound, carries the runtime identity of `T`.
5. r[trait.downcast.pass-local-target] A generic function passes its target through an `Inspectable` bound, as in `fn get[T < Inspectable](value: &dyn Inspectable) -> (&T)?`.
6. r[trait.downcast.shared-result] `downcast_ref` returns a shared reference, whose immediate referent cannot be written. Error: `not-writable`.
7. r[trait.downcast.mutable-local-receiver] `downcast_mut` takes `&mut self`, so calling it through a shared reference is an error. Error: `not-writable`.
8. r[trait.downcast.target] The target `T` is written, or inferred from the expected type, at the call.
9. r[trait.downcast.visibility] The target must be nameable there under ordinary visibility, so a private type of another module cannot be recovered outside it.
10. r[trait.downcast.bound] A target that fails a bound is an error. Error: `unsatisfied-trait-bound`.
11. r[trait.downcast.concrete-target] The target is the referent's type; a reference-valued referent requires its reference type as the target.

```hd complete
use std.meta.Inspectable

fn get[T < Inspectable](value: &dyn Inspectable) -> (&T)?:
    value.downcast_ref()
```

> **Note.** A counted trait value calls the same method by lending itself as
> a local reference; recovery never returns a counted reference.

```text error-fragment lang/references/dependent-results/local-scope/downcast-on-a-local-trait-reference.hd
fn after_scope(use_inner: bool) -> i32:
    fallback := User { count: 0 }
    let found: &User = &fallback
    if use_inner:
        pair := Pair { a: User { count: 1 }, b: User { count: 2 } }
        let erased: &dyn Inspectable = &pair.b
        match erased.downcast_ref::[User]():
            .Some(user) => found = user
            .None => pass
    found.count  # error: local-reference-outlives-local
```

### Limits Of Runtime Identity

1. r[trait.limit.no-trait-tests] **No trait tests.** A test compares two runtime identities. Nothing asks whether a value implements a trait, and a dynamic value of one trait is never converted to an unrelated trait.
2. r[trait.limit.no-requirement-keys] **No inspectable requirement keys.** A trait that is `Inspectable` or has it as a supertrait is never a requirement key. A provider value therefore cannot be tested to recover a concrete provider.
3. r[trait.limit.signatures.reference-values] **Visible in signatures.** Only a value of an inspectable type can be erased to `&dyn Inspectable`. A value of an unbounded type parameter, of `Any`, or of a trait value type whose trait does not extend `Inspectable` cannot.
4. r[trait.limit.signatures.branch] A function can therefore branch on a value's type only when a parameter type names `Inspectable` or a trait extending it. A parameter bounded by one of them also qualifies.
5. r[trait.limit.reference-deterministic] **Deterministic.** `runtime_type`, the `TypeId` operations, and `downcast_ref` are pure functions of the build and the value, and call no provider.

```hd complete
use std.meta.Inspectable

struct User:
    name: string

fn demo(value: *dyn Inspectable) -> string:
    match value.downcast_ref::[User]():
        .Some(user) => user.name   # branches only because the parameter names Inspectable
        .None => "not a user"
```

See also: [Requirement Rows](11-requirements-and-suspension.md#requirement-rows).

## Embedding And Trait Satisfaction

Embedding never grants trait conformance: the outer type must declare its own
implementation.

1. r[trait.embed.no-conformance] Embedding never grants trait conformance: an outer type implements a trait, and satisfies its bound, only through its own implementation.

An implementation that reuses an embedded type's behavior forwards to it
explicitly, as in `fn label(self) -> string: self.Base.label()`, or with
[`by`](#trait-delegation). A bodyless implementation of a trait with a
required method is therefore `missing-trait-method`, even when an embedded
type has a matching method:

```text mixed lang/traits/embedding-and-trait-satisfaction/bodyless-impl-via-promotion.hd
trait Describe:
    fn describe(&self) -> string

struct Label:
    text: string

impl Label:
    pub fn describe(&self) -> string: self.text

struct Page:
    Label

impl Describe for Page  # error: missing-trait-method
```

> **Note.** A forwarding implementation is called as `Trait::method(x)`,
> as in `Describe::describe(service)`, and the embedded type's method
> through its path, as in `service.Logger.describe()`. Where the trait is
> available, a dot call meets both methods and is `ambiguous-method`, as
> [`names.method-lookup.ambiguous`](03-names-and-scopes.md#r-names.method-lookup.ambiguous)
> states.

See also: [Trait Delegation](#trait-delegation),
[Data Embedding](08-data-and-enums.md#data-embedding).

### Trait Methods Of Embedded Types

An embedded type's trait methods are not promoted, as
[`names.promote.member`](03-names-and-scopes.md#r-names.promote.member)
states. If `Label` implements `Describe` and `Page` embeds `Label`,
`page.describe()` never calls `Label`'s implementation, and `Page`
satisfies no `Describe` bound unless `Page` itself implements `Describe`:

```text mixed lang/traits/embedding-and-trait-satisfaction/part-trait-method-not-promoted.hd
trait Describe:
    fn describe(&self) -> string

struct Label:
    text: string

impl Describe for Label:
    fn describe(&self) -> string:
        self.text

struct Page:
    Label

fn invalid(page: Page) -> string:
    page.describe()  # error: unknown-method
```

> **Note.** For the error revamp: a `Page` may have no `describe` of its
> own, no promoted one, and no available trait method with that name. Then
> the
> `unknown-method` message should suggest `page.Label.describe()`.

See also: [Member Resolution](03-names-and-scopes.md#member-resolution).

## Trait Delegation

A trait implementation may delegate the trait to an embedded field of its
target by naming the field after `by`:

```text complete lang/traits/trait-delegation/trait-delegation.hd
trait Describe:
    fn describe(&self) -> string
    fn headline(&self) -> string:
        "* " + self.describe()

struct Logger:
    name: string

impl Describe for Logger:
    fn describe(&self) -> string:
        self.name

struct Service:
    Logger
    port: i32

impl Describe for Service by Logger

struct Worker:
    Logger

impl Describe for Worker by Logger:
    fn headline(&self) -> string:
        "worker " + self.Logger.headline()
```

1. r[trait.by.form] A trait implementation may delegate the whole trait to an embedded field of its target by naming the field after `by`, as in `impl Trait for C by E`.
2. r[trait.by.valid-part] In `impl Trait for C by E`, where `E` is not `Structure`, `C` must be a struct, and `E` must name one of its embedded fields.
3. r[trait.by.part-impl] The type of that field, with `C`'s type arguments substituted, must implement the same instantiation of `Trait`.
4. r[trait.by.invalid] Otherwise the implementation is an error, reported on the line of `by`. Error: `invalid-delegation`.
5. r[trait.by.structure] `impl Trait for C by Structure` is never a delegation. It declares a derivation template or a derivation block, as [Typed Derivation](14-annotations.md#typed-derivation) defines.
6. r[trait.by.no-trait] A header without a trait never delegates: `impl C by Structure` declares a [derivation block with no trait](14-annotations.md#derivation-blocks-with-no-trait).
7. r[trait.by.no-trait.error] `impl C by E` without a trait, where `E` is not `Structure`, is an error, reported on the line of `by`. Error: `invalid-delegation`.

```text mixed lang/traits/trait-delegation/delegation-to-ordinary-field.hd|lang/traits/trait-delegation/trait-less-delegation.hd
trait Describe:
    fn describe(&self) -> string

struct Logger:
    name: string

impl Describe for Logger:
    fn describe(&self) -> string:
        self.name

struct Service:
    Logger
    port: i32

impl Describe for Service by port  # error: invalid-delegation
impl Service by Logger  # error: invalid-delegation
```

### Generated Methods

1. r[trait.by.generated-receiver] For each method `m` of `Trait` with a receiver, defaults included, that the body does not write, the implementation has a forwarding method. It has `m`'s signature, so its inputs follow `m`'s inputs tuple, a rest element included. Its body is `Trait::m(field, arguments...)`, which passes a vararg on as a spread, and it is checked as if written. Here `field` is `self.E` for a `self` or `mut self` receiver, `&self.E` for a `&self` receiver, and `&mut self.E` for a `&mut self` receiver.
2. r[trait.by.counted-receiver] `impl Trait for C by E`, where `Trait` has a method with a `*self` or `*mut self` receiver, is an error, reported on the line of `by`. Error: `invalid-delegation`.
3. r[trait.by.written] A method written in the body replaces the generated one and follows the rules of [Implementation Declarations](#implementation-declarations), as does any other member of the body.

`impl Describe for Service by Logger` above therefore means:

```text fragment lang/traits/trait-delegation/trait-delegation-as-written.hd
impl Describe for Service:
    fn describe(&self) -> string:
        Describe::describe(self.Logger)

    fn headline(&self) -> string:
        Describe::headline(self.Logger)
```

> **Note.** The forwarding call runs the embedded field's implementation
> with the field as its receiver. So a default body there calls the field's
> methods, never the delegating implementation's: there is no overriding. A
> `&mut self` method forwards `&mut self.E`, which is writable through
> `&mut self`.

> **Why.** A delegating implementation stays shorthand for code its user
> can write. No expression makes a counted reference to a field
> ([`ref.box.object`](13-values-and-references.md#r-ref.box.object)), so a
> forwarding method has nothing to pass for a counted receiver.

See also: [Data Embedding](08-data-and-enums.md#data-embedding),
[Member Resolution](03-names-and-scopes.md#member-resolution).

### Delegated Associated Items

1. r[trait.by.assoc-types] Associated types take the embedded field's bindings: each associated type of the delegating implementation is bound to the type that the field's implementation binds.
2. r[trait.by.assoc-binding] An associated type binding in the body is an error. Error: `invalid-delegation`.
3. r[trait.by.assoc-fn] Associated functions have no receiver to forward through and are never generated. The body writes each one, as in any implementation, unless the trait gives it a default. A missing one is an error. Error: `missing-trait-method`.

```text mixed lang/traits/trait-delegation/delegation-associated-function-missing.hd
trait Named:
    fn name(&self) -> string
    fn kind() -> string

struct Logger:
    label: string

impl Named for Logger:
    fn name(&self) -> string:
        self.label

    fn kind() -> string:
        "logger"

struct Service:
    Logger

impl Named for Service by Logger  # error: missing-trait-method
```

### Delegation Is An Ordinary Implementation

1. r[trait.by.ordinary] Otherwise a delegating implementation is an ordinary trait implementation, under every rule for one. Those are [Implementation Ownership](#implementation-ownership), [Overlap](#overlap), trait visibility, bounds, dynamic trait values, and [Method Resolution](#method-resolution).

```hd complete
trait Describe:
    fn describe(&self) -> string

struct Logger:
    name: string

impl Describe for Logger:
    fn describe(&self) -> string:
        self.name

struct Service:
    Logger
    port: i32

impl Describe for Service by Logger
```

## Default-Method Conflicts

A type that implements two traits with same-named default methods makes a
dot call of that name ambiguous where both traits are available.

1. r[trait.conflict.ambiguous-available] A type may implement two traits whose default methods share a name. When both traits are available, a dot call of that name is an error. Each implementation is still valid alone. Error: `ambiguous-method`.
2. r[trait.conflict.inherent] The type may define an inherent method to provide its ordinary dot-call behavior.
3. r[trait.conflict.qualified] The caller may instead use `Trait::method(value, ...)` to select one implementation.

```text mixed lang/traits/default-method-conflicts/ambiguous-default-methods.hd
trait Named:
    fn label(&self) -> string:
        "named"

trait Tagged:
    fn label(&self) -> string:
        "tagged"

struct User:
    name: string

impl Named for User
impl Tagged for User

fn invalid(user: User) -> string:
    user.label()  # error: ambiguous-method
```

## Unsupported Trait Extensions

1. r[trait.unsupported.extensions] The language has no specialization, implicit structural conformance or trait-to-trait assertions. Only [`impl !Copy`](13-values-and-references.md#r-ref.copy.opt-out) and [`impl !Clone`](13-values-and-references.md#r-ref.clone.opt-out) are negative implementations. The only type test recovers an exact type from an `Inspectable` value.
2. r[trait.unsupported.abi] Dynamic trait-value representation is an ABI detail and must preserve the dispatch semantics in this chapter.

```text mixed lang/traits/trait-implementations/comparison-traits/derive-beside-written-impl.hd
@derive(Eq)  # error: overlapping-impl
struct Badge:
    text: string

impl Eq for Badge:
    fn eq(&self, other: &Badge) -> bool:
        self.text == other.text
```

See also: [Runtime Type Identity](#runtime-type-identity).
