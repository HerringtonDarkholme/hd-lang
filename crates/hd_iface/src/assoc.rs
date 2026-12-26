//! Which trait declares an associated type (`docs/compiler/type-checking.md` (trait solver) §4.1): a
//! projection and a binding name the declaring trait's item, which a trait
//! may reach through its supertraits (trait.assoc.projection,
//! trait.binding.name-reach). Header lowering and the body checker both
//! read traits through these, each with its own view of the declarations.
