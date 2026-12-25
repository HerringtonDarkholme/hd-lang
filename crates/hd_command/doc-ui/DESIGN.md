# Design principles

**hd API documentation: the generator's and the reader's specification.** Code cites its sections by number (I1 to I6).

1. **Let readers start with the documentation.** Put the qualified name, authored prose and examples first. Keep package and module introductions fully visible at every viewport width.
2. **Let the signature carry meaning.** Link the symbols in the signature. Add a separate element only when it conveys something the signature cannot readily show, such as who implements a trait.
3. **Preserve author intent.** Keep declaration order, implementation boundaries, comments and examples. Two identical `impl` headers can introduce two deliberately different groups.
4. **Use facts the compiler can establish.** Apply the same rules to the standard library and third-party packages. Never infer a semantic category from a name, color or naming convention.
5. **Make the static page useful on its own.** Reading, following a link, finding an anchor and inspecting a declaration must work without JavaScript. Enhance that baseline with previews, filtering and keyboard navigation.
6. **Keep the visual language quiet.** Use mint for interaction, pink as a local tint, and a separate balanced syntax palette. Reserve the strongest contrast for the text. Decoration must earn its space.
7. **Reuse behavior across page kinds.** A type and a trait share a method-list renderer. Global search and local filtering share a query language. Code, indexes and search results share a preview renderer.
8. **Preserve context.** Make the parent module, active declaration and applicable implementation visible while reading. Keep methods in one continuous document.

## How to read this specification

The two implementation areas are [Static UI](#static-ui) and [Interactive UI](#interactive-ui). Each ends with acceptance checks. **Static** covers generated content, HTML, CSS and native links. **Interactive** covers behavior that needs scripting or additional semantic data. A feature reviewed as static may have an interactive enhancement, such as a sticky toolbar that responds to scroll direction.

**Must** marks a requirement. **Should** allows a justified exception. **Proposed** marks a design or implementation choice still open for review. Examples use hd syntax or illustrative search queries. Counts describe the review fixtures and must be computed from the current build.

The scope is generated API reference documentation. This document records intended behavior, including features already present in the reviewed UI. It does not certify the current implementation. Item codes such as S-A2 and I-B3 refer to the static and interactive review lists respectively.

## Shared semantic data

The renderer needs the following information. This is a logical contract. The storage format and compiler APIs are open.

| Producer | Facts consumed by the UI | Used by |
|---|---|---|
| Declaration index | Stable symbol identity, kind, path, owner, visibility, declaration order, source span | Pages, indexes, navigation, permalinks |
| Documentation parser | Ordered prose, headings, examples, block-level documentation and references | Introductions, implementation groups, previews |
| Typed signature | Display syntax, generic bindings, receiver, parameters, defaults, bounds, result, lifetimes, suspension and requirement rows | Formatting, token styling, search, hover |
| Type and trait resolution | Resolved symbol targets, implementation identity, trait origin, associated bindings, inherited defaults and derivation | Links, provenance, implementors |
| Reference analysis | Input-to-result relationships, example binding identities, inferred types and borrow-source spans | Correlated highlighting and tooltips |
| Example compiler | Visible snippet, complete source, resolved token spans, compilation status and host requirements | Syntax, copy, previews and REPL |
| Package and build metadata | Public API boundary, repository path mapping, revision, available REPL capabilities | Reverse index, source links, execution eligibility |

Generate stable HTML links from resolved identities. Use the same identities in search and preview data. If information is missing, preserve readable source and omit the unsupported enhancement. For instance, an unresolved type remains text, an unknown borrow gets no origin indicator, and an example with unknown host requirements gets no run action.

# Static UI

## S1. Layout and reading width

Use a stable top navigation bar, a module tree on the left, a central reading column and an on-page outline on the right when space permits. A page without an outline should return the unused space to the reading area, subject to the same line-length limit.

- Center the **entire reading column** in the space left after navigation and gutters. Breadcrumbs, headings, prose, declarations, examples, index rows and method controls share its edges.
- Limit that column to **85ch** (owner, 2026-12-20), so documentation introductions never run wider. This is a maximum, never a minimum. On smaller screens use the available width with side padding.
- Use excess space as balanced margins. Keep paragraphs, code blocks and tables aligned even when the display is very wide.
- Scale type with the available content container. Keep navigation stable. The reference range for body copy is 15–17px at the default browser text size. Preserve zoom and user font settings.
- The right rail stays in place to the bottom of the page, however short the content (owner, 2026-12-21).
- At narrower widths, remove the right rail first, then move the module tree behind an accessible navigation control. Keep the parent link and all documentation available. Wrap long names and signatures without horizontal page scrolling.

Reference CSS from the adaptive mockup, with the container outside the element whose size it controls.

```css
.reading-slot {
  container-type: inline-size;
  min-width: 0;
}

.reading {
  max-inline-size: 85ch;
  margin-inline: auto;
  font-size: clamp(0.9375rem, 0.6875rem + 0.65cqi, 1.0625rem);
  line-height: 1.65;
  overflow-wrap: anywhere;
}
```

## S2. Page templates and content order

| Page | Reading order |
|---|---|
| Package | Breadcrumb, kind, plain package name, complete package documentation and examples, module index |
| Module | Breadcrumb, kind, qualified module name, complete module documentation and examples, declaration-kind links and filter location, declaration indexes |
| Struct or enum | Breadcrumb, kind, qualified name, summary, declaration, remaining documentation and examples, inherent methods, trait implementations |
| Trait | Breadcrumb, kind, qualified name, summary, declaration, remaining documentation and examples, required associated types, required methods, provided methods, implementors |
| Type alias | Breadcrumb, kind, qualified name, summary, linked alias declaration, remaining authored documentation and examples |
| Function or constant | Breadcrumb, kind, qualified name, summary, linked declaration, remaining authored documentation and examples |

Treat the summary as part of the authored documentation. Render it once. A function or method with a requirement row gets a generated **Requirements** section before its first authored section: each required trait, linked, with its summary (owner, 2026-12-20). A row parameter is not listed. Preserve the order of all remaining blocks, including safety, complexity, panic and example sections when authored. Omit empty sections and their navigation links.

**Package and module headers.** Use a plain heading aligned with the first paragraph. Put the kind in the same quiet label row a declaration page has (Package, Module), so a title prefix shared with the next page stays in place (owner, 2026-12-22). No banner, artwork, gradient panel, showcase shortcuts or introductory disclosure control. Render the entire introduction in normal flow regardless of length. If the introduction is long, provide anchors to the indexes so experienced readers can skip ahead.

**Declaration pages.** Use a muted, clickable namespace and a prominent terminal identifier. A subtle mint-to-pink wash may distinguish the primary declaration block. Keep regular example blocks neutral. Avoid duplicate supertrait, return-type, alias-target and bound panels. Enum declarations show variants as text. Do not repeat them in a diagram. A trait's declaration is one block, as rustdoc shows it: the header and associated types, then the required and provided method signatures under a comment each. Past five methods they fold behind a "Show N methods" toggle inside the block, which works without JavaScript (owner, 2026-12-20).

**Annotations.** A declaration shows its interface annotations above it, as written, and each member's above the member, in the declaration block and on the member's row (owner, 2026-12-21). These are the attached facts that `facts_of` reads, each linked to its declaration, and `@error`, `@from`, `@must_use` and `@host`. A fact type's `@annotate` line is not part of its declaration: it is a Fact type group after the members, saying which targets the type's values annotate and how a target's type is checked, so a reader sees the type can be used as a fact (owner, 2026-12-21). Build directives (`@inline`, `@cold`, `@intrinsic`, `@track_caller`, `@cfg`) change no caller's code and are left out. A derive shows as its implementations, each marked derived, and a lifecycle mark as its label.

**Type.** One element per page carries weight, the title: 2rem at 650, its module prefix the same size at 400 in the muted color. Everything else is regular weight: the summary at 1.075rem, the body at 1rem with line height 1.75, the signature at 0.95rem on a faint wash, and inline code at 0.9em, 450, in the prose's own color (owner, 2026-12-21). Inline code is highlighted like a block, so its tokens carry the color. Documentation prose is short paragraphs, with rules as lists under a heading, not one dense paragraph.

**Motion.** Every change of state that opens, moves or replaces content eases, with one easing curve and three durations: quick (120 ms) for color and highlight changes, base (200 ms) for panels, dialogs, disclosures and swaps, and move (240 ms) for layout that slides (owner, 2026-12-21). A highlight that marks one item of a list (the search result, the rail's current method) is one element that slides between items, and the item's text color eases with it. A jump within the page glides along the same curve and ends within 500 ms however far it goes; the browser's own smooth scroll is not used, because it takes seconds on a long page. Following a link to another page cross-fades only the reading area, the browser's own view transition; the header and module tree stay still (owner, 2026-12-22). Every page, the package index included, keeps the rail's column, so the reading width is the same everywhere. The REPL dock slides up from the bottom edge and back down. A panel never moves the content beside it: the search result's preview has its own pane, beside the list or below it when narrow. Filtering and search results follow each keystroke at once. A reader who asks for reduced motion gets every change at once.

**Top bar.** It is the package's own, because `hd doc` documents any package: the package's name, **API reference**, the `[[doc.link]]` links from `hd.toml`, the package's version, and a link to its `[package] repository`. It links to no hd-lang page. The version is the one a dependent would pin: the version tag on HEAD, else HEAD's pseudo-version, so `hd.toml` states no version (`module.version.tag-only`). `--site-nav` replaces only the links; `hd doc --std` shows the toolchain's version and std's source (owner, 2026-12-21; `cli.doc.top-bar`).

**Navigation.** The left tree represents the actual module hierarchy. It runs from the window's left edge at any width; only the content beside it is capped and centered. The breadcrumb and the tree lead up, so the header has no back link (owner, 2026-12-21). Following a link to another documentation page swaps only the reading area: the header, the tree and its scroll position stay, and back and forward restore the page and its scroll (owner, 2026-12-20). A `file://` page loads normally. The right outline mirrors the current page's sections. Use alphabetical module browsing where appropriate. Do not invent semantic module categories, type-specific illustrations or a hand-curated collection chooser.

## S3. Typography and syntax · S-A1–A7

Support light and dark themes. Keep names in navigation and indexes neutral. Distinguish declaration kinds with labels and restrained icons. Use the same icon for all declarations of a given kind. Pink is a tint for focus, selection and correlation, never a whole category of text.

| Token or element | Required treatment |
|---|---|
| Qualified names | Muted parent path, higher-contrast final name. Link each resolvable parent. |
| Named types and traits | Shared type syntax color. Underline links subtly in signatures, strengthening on hover or focus. |
| Generic type parameters | A distinct color, upright. Muted amber is a candidate. Use binding identity to distinguish a generic variable from a named type. |
| Associated types | Standard type styling and declaration links. No dedicated associated-type color. |
| Lifetime annotations | Italic with a subdued syntax color. No permanent background. Correlation appears only during interaction. |
| Default arguments | Apply approximately 80% opacity to the initializer, including the equals sign. Preserve token colors and sufficient contrast. |
| Suspending functions | Style the complete `fn!` token distinctly at its normal weight. No badge. |
| Examples | Distinguish keywords, functions and methods, types, variants, literals, comments and locals using a balanced code palette. |

Suggested syntax families are violet keywords, blue callables, teal named types, green strings and warm numeric literals. Choose a distinct shade for generics and verify legibility in both themes. No separate UI palette per declaration kind. Preserve visible keyboard focus independently of syntax color.

## S4. Signature layout · S-B1

Format from the signature AST with a maximum width. Preserve the original semantic tokens and their links through line breaking.

1. Keep the signature on one line when it fits.
2. When the parameter list forces wrapping, keep the name, generic parameters and lifetimes together if that portion fits.
3. Expand the generic list only when it independently exceeds the available measure. Break at syntactic boundaries and indent continuations.
4. Keep reference qualifiers with their types and keep the closing delimiter and result together where practical. Use natural wrapping as a last resort for an indivisible long identifier.

Preferred layout when only the arguments need another line.

```hd
pub fn find_ref[F < FnMut(&T) -> bool, 'a](
    &'a self,
    mut test: F
) -> (&'a T)?
```

**Proposed implementation.** Generate a compact token stream with AST-defined break opportunities. Select layouts using the content width. Avoid emitting duplicate accessible copies of the same signature. The precise line-breaking algorithm remains open.

## S5. Module indexes · S-E1–E4

Use a compact two-column name and summary layout on desktop. Stack each entry on narrow screens. Group by declaration kind, preserve source order within a group, and show a count and anchor for each nonempty group.

| Kind | Default name column | Hover or focus preview |
|---|---|---|
| Struct, enum, trait | Name only (owner, 2026-12-20) | Declaration header with its generic and lifetime parameters; no fields, variants or summary |
| Type alias | Alias name only | Full definition including alias target |
| Function | Function name only | Full signature, including bounds, parameters and return type |
| Constant | Constant name only | Type and initializer when publicly available |

Preserve links to the detail pages so the full information is accessible without hover. Use the common preview behavior in I1.

## S6. Method lists and implementation structure · S-C1–C4, S-F1–F5

Use a single renderer for method sections, headings, counts, signature rows, descriptions, examples, anchors, filters and navigation.

| Owner | First section | Second section | Subsequent information |
|---|---|---|---|
| Struct or enum | Inherent methods | Trait methods grouped by implementation | Further authored sections as applicable |
| Trait | Required associated types | Required and provided methods | Public implementors |

Both sections appear in **one continuous scroll**. Section controls are links. They never switch tabs or hide the other section. Skip an empty section entirely.

### Implementation boundaries

- Keep each source `impl` block distinct, including adjacent blocks with identical signatures. Preserve source order. Never regroup methods by receiver or by inferred purpose.
- Render the linked, syntax-highlighted `impl` signature as its heading, including original generic constraints. Avoid separate constraint badges.
- Accept ordinary documentation comments attached to an `impl` block. Render their Markdown, headings and examples directly below its signature. A separate grouping decorator is unnecessary.
- Present associated type bindings and associated constants before methods, each as a member row like a method's, unboxed, with its anchor and an outline entry (owner, 2026-12-20). Preserve order within each member category. Link associated references such as `Self::Out` to their declarations when resolvable.
- Preserve implementation-level disclosure controls, with method content available by default. A collapsed block retains its heading and anchor. Section jumps and method targets must reveal the requested content.
- Mirror the same blocks in the right outline. Prefer an author-supplied block heading, otherwise use the inherent `impl` signature or the implemented trait name. Use enough type arguments to distinguish specializations. Keep separate anchors even when labels match.

### Uniform method rows

Use an unboxed, syntax-highlighted signature with a bold callable name, a local permalink, then the documentation and neutral example blocks. Apply identical type sizes, spacing, section-title styles and muted counts across required, provided, inherent and implemented methods. A method without prose still uses this same row.

**Provenance** should answer where the method came from. Preserve the local method anchor and existing link to the trait contract. Label an inherited default once with a muted `provided` annotation. Leave explicitly written implementations unmarked, including overrides. Label generated implementation blocks once with `derived`. Do not repeat the label on each method.

### Trait implementors · S-D1

Build a reverse index of public implementations in the documented package set. After the trait's own methods, list linked implementation signatures and retain conditional bounds. Do not imply that this list covers external packages outside the index. Do not add a separate subtrait tree.

## S7. Examples and lifecycle metadata · S-G1–G3, S-H4–H5

**Examples.** Compile documentation examples in their intended scope. Use resolved symbols to highlight and link types, variants, constructors, methods and function references, including calls on inferred receivers. In code examples, reveal link underlines on hover or focus. Keep ordinary text and unresolved symbols readable. Preserve author-written assertions. Do not automatically append captured output or diagnostic panels.

Render the authored example inline. When supporting imports or declarations were omitted for brevity, make the complete source available through **Show all code**, which reveals the omitted lines in place, in the same code block (owner, 2026-12-20). Never render a second block. Without JavaScript the toggle still works. This control applies only to supplemental source. It must never conceal authored package or module prose, examples or documentation sections.

**Lifecycle metadata.** Add compiler-recognized `@deprecated` and `@experimental` decorators with no runtime overhead. The following spellings are proposed language syntax.

```hd
@deprecated("Use push instead")
pub fn append_item(&mut self, item: T) -> void:
    ...

@experimental("The scheduling API is subject to change")
pub fn parallel_sort(&mut self) -> void:
    ...
```

Allow a bare `@experimental`. Support modules, declarations, methods, fields and enum variants wherever legal. The compiler, documentation generator and editor should consume the same metadata.

| Surface | Deprecated | Experimental |
|---|---|---|
| Compiler | Warn on use | No warning by default |
| Completion | Lower rank and strikethrough | Small stability indicator |
| Documentation index | Strike through the name, retain the link | Small text indicator |
| Detail and hover | Show the author's warning and replacement guidance if supplied | Show a restrained stability notice and any supplied message |
| Search | Retain and downrank | Retain normal ranking |

**Static rendering.** A `deprecated` or `experimental` label follows the marked name in the page title, the member entry and the index row, and an index row strikes through a deprecated name. The message follows the opening paragraph, which holds the summary. A marked member gets an entry even without documentation. The search shard and the page data carry each mark as `dep` or `exp`, with its message as inline HTML (`cli.doc.lifecycle`).

**Open language decisions.** Confirm exact decorator grammar, permitted targets, message requirements for deprecation, propagation from parent declarations and diagnostic suppression rules. Do not invent a replacement, version or stability promise.

## S8. Navigation and source · S-I1, I2, I4–I7

- Keep a persistent parent link. A declaration links back to its module. A module links to its containing module or package. Retain clickable qualified namespaces and breadcrumbs.
- Provide a compact section-jump row. Methods share the row with their local filter. Module links jump to declaration kinds. Keep implementation headings sticky while their content is in view. A later heading replaces the previous one.
- Generate permanent anchors for declarations, implementation blocks, methods, fields, variants, associated items and documentation headings. Preserve existing public fragments where possible, including `#List.push`.
- Generate anchors from symbol identity. Distinguish multiple implementations with the same display text. Prefer a stable compiler ID or explicit authored ID. Positional numbers alone are unsuitable. Stability for indistinguishable repeated blocks is an open generator decision.
- Reveal permalink icons on hover and keyboard focus. Use scroll offsets that account for sticky controls. Highlight only the target signature with a thin pink left edge and a fading tint, without moving its text (owner, 2026-12-21). The remainder of its prose stays neutral.
- When repository metadata is available, provide a muted **Source ↗** link to the file and declaration line range, preferably pinned to the documented revision. Omit unreliable links.
- Render native section links and a readable default outline. The interactive behaviors in I6 enhance this structure.

## S9. Static acceptance checks

| Fixture | Pass condition |
|---|---|
| Long package and module documentation | All paragraphs, headings and examples are visible on load. No overview toggle, truncation, banner or sample declaration shortcuts. |
| 390, 960, 1280, 1600 and 1920px viewports | Reading column uses available space up to the shared cap. Extra space forms balanced margins. No page-level horizontal overflow. |
| `std.collections.List` | All inherent and trait entries can be read continuously. Original implementation boundaries remain intact. No receiver chart or receiver groups. |
| `std.iter.Iterator` and `std.cmp.Ord` | Iterator shows required and provided sections. Ord omits an empty provided section. Method rows match the struct template. |
| `std.cmp.Ordering`, `std.meta.Field` and `std.cmp.min` | Linked declarations convey variants, alias target and bounds without duplicated panels. |
| Two identically named impls with different doc headings | Both survive, with separate outline entries, ordered methods and distinct links. |
| No script and missing metadata | The reference remains readable. Native links work. No blank controls, invented facts or broken source links. |

# Interactive UI

## I1. Shared semantic previews · I-A1, I-C1–C4, I-C6

Use one preview component for linked symbols, compact index entries, eligible example bindings and search results. The preview supplements the existing link. Clicking the symbol continues to open its canonical destination.

- Show the preview after approximately 300ms of pointer dwell on the symbol's name, never on the rest of its row. Also support keyboard focus. Do not require hover to navigate.
- A hover or focus preview shows three things: the kind's icon (the same icon as the index rows), the syntax-highlighted declaration header, and the summary's first paragraph on one line. No qualified name, fields, variants or "open declaration" link, since the trigger already links to the declaration (owner, 2026-12-21). A search result's preview adds the qualified name, the kind and up to six lines of declaration.
- Keep the preview open while the pointer or focus moves into its links. Dismiss on Escape, focus departure or pointer exit. Do not recursively open another preview from inside it.
- Keep the panel within the viewport. Avoid covering the trigger or shifting the document. Opened by the pointer, the panel starts at the pointer, under the line of the trigger the pointer is on, and follows the pointer while it moves over the trigger; past the trigger it stays, so the pointer can reach it (owner, 2026-12-21). Opened by focus, it starts at the trigger. On touch devices, preserve normal link activation.
- Never rewrite the original signature in place. Show resolved facts inside the preview. When information is incomplete, fall back to the declaration or omit the unavailable detail.

| Trigger | Preview content |
|---|---|
| Struct or enum | Declaration including fields or variants that fit, plus summary |
| Trait | Header and required method signatures that fit |
| Function or method | Complete signature where practical, including bounds and requirements |
| Type alias or constant | Full definition or public constant value when available |
| Generic parameter | Applicable constraints, including inherited enclosing bounds. Link resolved traits. |
| Associated type | Resolved binding when known, otherwise the associated type declaration |
| Requirement row | Normalized known requirements, preserving unresolved row variables |
| Example local | Binding name and inferred type, plus borrow information when established |

Do not add permanent type hints, inline alias expansion, explicit invented lifetimes, or an additional method-resolution panel.

## I2. Correlated highlighting and borrow inspection · I-B1–B3, I-B6–B7, I-H5

Use two visual signals with distinct meanings. A **translucent pink background** marks the same binding. A **dashed mint underline** marks the source of a borrow. Retain the ordinary syntax colors in both cases.

| Trigger | Scope | Behavior |
|---|---|---|
| Lifetime | Current signature | Highlight occurrences bound to the same lifetime declaration. |
| Generic type or requirement row parameter | Current signature | Highlight its declaration, uses and occurrences in bounds. Show applicable constraints through I1. |
| Returned reference | Current signature | Highlight its known source, including an elided receiver origin. Use the dependency indicator when an identity highlight is also present. |
| Local variable | Current compiled example | Highlight occurrences of the same binding after a short delay. Ignore shadowed names. |
| Borrowed example binding | Current compiled example | Combine identity highlighting, the source underline and the inferred-type preview. |

For this example, hovering or focusing either occurrence of `first` highlights both occurrences. Underline the source expression `xs` in `xs.first_ref()`, leaving unrelated occurrences of `xs` untouched.

```hd
let xs = [1, 2, 3]
let first = xs.first_ref()
assert(first.is_some())
```

The tooltip shows the inferred type from the compiler and a line such as **↳ Borrows from xs**. Use a 2px dashed mint underline with a small offset. If the compiler cannot establish a source, omit the underline and borrow explanation. Never infer the relationship from the method name.

Remove transient highlights when the interaction ends. Do not correlate prose mentions, highlight associated-type bindings across blocks, trace moves or display last-use markers.

## I3. Global search and local filtering · I-D1–D5, I-D7, I-F2, I-F4

Use one query parser and two search scopes. The header searches indexed public declarations and methods. The local filter searches only eligible rows on the current page. A plain query keeps ordinary name or substring matching. Structural search starts only with explicit syntax.

### Query forms

| Query | Intended match |
|---|---|
| `push` or `List.push` | Name or qualified name |
| `-> string` | Callable returning the named type |
| `-> List[T]` | Callable returning an instance of the generic type |
| `List[string] ->` | A matching receiver or any matching parameter |
| `&mut List[T] ->` | A mutable reference parameter or receiver |
| `string -> i32` | Both an input match and an output match on the same callable |
| `List[T] -> T?` | A consistent substitution for the same variable on both sides |
| `impl Display` | Public implementors, preserving conditions on their implementation signatures |
| `fn!` | Suspending callables |
| `fn! -> Result` | Suspending callables returning the named outer type |
| `fn! string -> Result` | Suspending callables matching both sides |

### Matching rules

1. Resolve type identities through the symbol index. Distinguish equal spellings from different modules and show qualified names in ambiguous results.
2. A bare return-type name matches the outer resolved type. Explicit generic arguments refine the structural match. Do not match a type merely because it occurs somewhere inside a different result type.
3. Input matching includes receivers, using the enclosing type for `Self`. Unqualified input queries accept owned and borrowed forms. Explicit `&` and `&mut` distinguish the requested reference mode.
4. Bind repeated query variables consistently within each candidate. For `List[T] -> T?`, a candidate taking `List[string]` and returning `string?` matches. The same input with an `i32?` result fails.
5. Structural matching can substitute variables in generic declarations. It does **not** prove constraints, solve trait obligations or certify that a concrete call type-checks. Retain conditional bounds in the result or its preview.
6. Use the public implementor index for `impl Trait`. Use the suspension flag for `fn!`. Do not derive suspension from the function's name or result type.
7. Preserve useful feedback for incomplete queries. A query under construction must not crash the page or overwrite the source listing.

**Query syntax.** Split at the first arrow outside brackets and parentheses. Group a callable input as `(fn(A) -> B) -> B`. In a type or trait pattern, match complete trailing path segments. `Map` matches both `a.Map` and `b.Map` and excludes `HashMap`. Show qualified results for all matching paths. Use a longer path to narrow the search. Repeated variables compare the complete resolved identities.

A single uppercase letter stands for a query variable unless a public type has that name. A qualified path or a name in backticks is literal. Backticks around a whole name query escape syntax such as `fn!`. Incomplete structural input shows a hint and keeps the full local listing visible.

### Results and filtering

- Display each result's kind icon (the index rows' icon; modules a folder), name, owning path and kind (owner, 2026-12-21). Rank deprecated declarations lower and retain their indicator. Experimental declarations keep normal ranking.
- On keyboard selection or pointer hover, show the selected result's declaration, notices and summary in a pane beside the list, or below it on a narrow screen, so the rows never move (owner, 2026-12-21). The pane does not repeat the row's name and kind. Keep the selected row in view. Do not add a recent-history list.
- Local method filtering must support the same input, output, combined type and suspension queries. Match across both method sections. Hide empty groups and synchronize counts, section links and the right outline. Clearing restores source order and the complete listing.
- Package and module text filters affect the indexes only. Keep the authored documentation visible. Show a clear empty state and a way to clear the query even when no rows match.
- No dedicated filters for method origin, generic constraints, examples or introduction versions. No implementation-availability simulation.

## I4. Method density · I-G1

Provide one small two-state control next to the method filter: an icon button named **Signatures only** by its tooltip, pressed while on (owner, 2026-12-21). Default to **Full**. Switching moves: each method on screen grows or shrinks to its new height while its prose fades, and the method being read keeps its place (owner, 2026-12-21).

| Mode | Visible method content |
|---|---|
| Full | Signature, provenance, authored explanation, examples and associated actions |
| Signatures only | Signature, necessary grouping and constraints, anchors and concise provenance |

Changing density must preserve the current query, section structure, target and source order. It must not hide package, module or type-level documentation. Keep implementation headings and block-level documentation intact. The control applies only to individual method bodies. Do not add a first-paragraph mode.

## I5. Example actions · I-H1, I-H2

**Toolbar.** An example's actions are icon buttons at the block's top right: Show all code, Run and Copy (owner, 2026-12-20). Without JavaScript, Show all code is a labelled checkbox under the block. Showing all code animates line by line (owner, 2026-12-21): each omitted line grows from nothing and fades in, so the lines below slide down, and the lines on screen slide sideways as omitted indentation appears. They never jump. Hiding runs the same steps backwards.

**Copy.** Provide a keyboard-accessible copy action on example blocks. Copy exactly the code on screen: the omitted lines only while Show all code shows them, with no separate "copy with imports" action (owner, 2026-12-20). Preserve code indentation and exclude UI text. The button's tooltip names it. On success its icon becomes a check mark and a "Copied" label shows beside it for 1.5 seconds; a failure shows "Copy failed" (owner, 2026-12-21).

**Run in REPL.** Each Run starts a fresh session in the inline browser REPL. Send the complete example as one input, including hidden lines, imports and supporting declarations. Prepend only missing `std.testing` imports for `assert` and `assert_equal` calls. Use the compiler’s reordered input when it hoists declarations. Top-level bang calls run directly, without a wrapper or extra indentation. Pass a compatible compiler version when known. Eligibility depends on the target, dependencies and required host capabilities. Expose the action only when the example can run in that REPL. A successful native compilation alone is insufficient. Keep code readable and copyable when execution is unavailable.

Do not embed an editor, reset button, live diagnostics or automatic output panel in API pages.

## I6. Keyboard and navigation · I-I1–I4, I-I7–I8

| Input | Action |
|---|---|
| `/` | Focus or open global API search |
| `.` | Focus the current page's module, symbol or method filter when available |
| `↑` / `↓` | Move through search results and update the selected preview |
| `Enter` | Open the selected result |
| `Esc` | Dismiss the foreground preview or search. In a local filter, clear the query and restore focus. |
| `j` / `k` | Move to the next or previous visible method, skipping filtered entries and collapsed blocks |

Show small shortcut hints in the applicable input fields. Ignore single-key shortcuts during text entry, IME composition or modified browser commands. Allow users to disable single-key shortcuts. Restore focus to the initiating control on dismissal. Navigation must also work without keyboard shortcuts.

### Sticky controls and outline tracking

- Keep jump links and the method filter on a single compact row where space allows. Allow wrapping on small screens. Hide this row on downward scroll and reveal it on upward scroll. Keep it visible while a child control has focus.
- Preserve the current implementation heading until the next block takes its place. Calculate anchor offsets from the actual visible sticky stack. A deep link must not land underneath the controls.
- Highlight the active method in the right sidebar with the subtle pink gradient. Automatically open its implementation group. Close a previous automatically opened group when appropriate. Preserve manually expanded groups. Scroll the rail only when the active entry leaves its visible area.
- Respect a manually collapsed group during passive scrolling. **Proposed precedence** is to reopen it for an explicit deep link or search selection that targets a member. Clear a conflicting filter only when necessary to reveal that target.
- Preserve left-sidebar scroll position and manually expanded module groups across navigation in the same tab using `sessionStorage`. Reveal a new active module only if it would otherwise be offscreen. Navigation must continue to work when storage is unavailable.
- Leave main-document Back and Forward behavior to the browser. No custom restoration of per-page reading position, filter, density or expansion history.

## I7. Interactive acceptance checks

| Test | Pass condition |
|---|---|
| Use pointer and keyboard on an index function, alias and constant | Same preview component and content. Focus can reach links. Escape closes. No nested preview. |
| Hover a generic variable or lifetime | Only matching binding occurrences light up. Reused spellings in other scopes remain unchanged. |
| Inspect `first` in the borrowing example | Identity uses pink, source uses a dashed mint underline, tooltip names the source. Unknown origin produces no fabricated relationship. |
| Search `List[T] -> T?` | Consistent concrete matches pass, inconsistent results fail. No trait-solving claim. |
| Search `impl Display` and `fn!` | Only indexed implementors or correctly flagged callables appear. Conditional bounds remain available. |
| Filter `List` by `push` | In the review fixture, `push`, `push_byte` and `literal_push` remain. No empty impl headings. Clearing restores all 138 entries. |
| Visit `Iterator` and jump to Provided methods | The review fixture retains one required and 45 provided methods in a continuous document. `Ord` has no empty provided section. |
| Press Signatures only twice | Method prose disappears and returns. No change to authored page introductions or the active filter. |
| Follow a deep link into a collapsed impl | Target becomes visible below fixed controls. Only its signature receives the target tint. |
| Navigate with `j`, `k`, `/` and `.` | Filter and disclosure state are respected. Typing in search boxes never activates unrelated shortcuts. |
| Copy and run examples | Copy takes the code on screen. Run passes the complete source with its imports. Unsupported or unknown host capabilities suppress the REPL action. |
| Navigate between modules with a scrolled sidebar | Manual expansion survives. Visible active module causes no unnecessary jump. |

## I8. Delivery boundaries and unresolved choices

**Deferred.** Platform availability, conditional compilation and feature visibility, introduction-version metadata, full generic unification and trait solving. The review did not independently decide a feature-gating UI. It was treated as part of conditional compilation.

**Excluded.** Generic page specialization, manual trait availability simulation, version filtering, custom reading history, recently visited symbols, copy-qualified-path controls, semantic method grouping, receiver charts, variant diagrams, repeated signature summaries and bespoke illustrations. No extra reverse-reference panels or contextual actions for subtraits, input/output references, aliases, re-exports, examples, overriding implementations, conversions or factories. The accepted exception is the public trait implementor list and its search query.

**Open before implementation.** Finalize decorator legality and diagnostics, stable identifiers for repeated impls, query variable disambiguation, source-link mapping and the compiler-to-REPL capability contract. Preview data transport, client index format and caching are implementation choices. The accepted behavior does not depend on a particular JavaScript framework.
