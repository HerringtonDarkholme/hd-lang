# Grammar

Status: language specification draft.

This chapter collects the hd-lang grammar in EBNF.

1. r[grammar.scope.syntax] The grammar specifies syntactic form, not name resolution, typing, exhaustiveness, or runtime behavior.
2. r[grammar.scope.tokens] The grammar consumes the token stream produced by [Lexical Structure](01-lexical-structure.md).
3. r[grammar.scope.layout-tokens] `NEWLINE`, `INDENT`, `DEDENT`, `SUITE_END`, and `EOF` are abstract layout tokens.
4. r[grammar.scope.comments] Comments do not appear in this grammar.
5. r[grammar.scope.consolidated] The feature chapters refine the semantic constraints on these productions, but do not maintain separate extension grammars.

```hd complete
fn demo() -> i32:
    x := +1
    x + 1
```

## Source Files And Suites

A source file is a sequence of top-level items:

```ebnf
source_file = [ lifecycle_line ], { NEWLINE | top_level_item }, EOF ;

top_level_item = use_decl
               | tests_block
               | decorated_decl
               | declaration
               | top_level_statement
               ;

top_level_statement = suite_statement
                    | simple_statement, NEWLINE
                    ;
```

1. r[grammar.suite.same-line] A same-line `suite_body` ends at `SUITE_END`.
2. r[grammar.suite.indented] An indented `suite_body` begins on the following logical line.
3. r[grammar.suite.nonempty] The production requires at least one statement in an indented body; use `pass` when an explicit no-op body is required.
4. r[grammar.suite.local-declarations] Named declarations and implementations may also occur in executable block suites.
5. r[grammar.suite.use-top-level] Use declarations remain top-level items.
6. r[grammar.suite.methods] Methods occur inside trait and implementation declarations through their dedicated grammar productions.
7. r[grammar.limit.nesting] An implementation may limit how deeply brackets, suites, closures, and string interpolations nest within one another. The limit is implementation-defined.
8. r[grammar.limit.nesting.error] Source that nests deeper than that limit is an error, reported on the first construct past it. Error: `nesting-too-deep`.
9. r[grammar.limit.chain] An implementation may limit binary operators, prefix operators and postfix operations along any path from an expression to an operand, including brackets. Each prefix operator such as `*`, `-` or `&mut` counts as one link. Binary `**` also counts as one. A member or path call counts as one operation with its name.

   The same limit applies to the `?` marks after one type. The limit is implementation-defined: `hd` allows 10,000, and the browser build of the compiler allows 500, because its engine's stack is fixed.
10. r[grammar.limit.chain.error] Exceeding that limit in an expression or type suffix is an error at the first excess operator, postfix operation or `?`. That is the 10,001st in `hd` and the 501st in the browser build. Error: `nesting-too-deep`.

### Error Recovery

Error recovery limits cascades from rejected syntax:

```text mixed lang/grammar/source-files-and-suites/recovery-first-error-in-statement.hd|lang/grammar/source-files-and-suites/unclosed-delimiter-suppresses-fallout.hd
fn broken(a: i32, b: i32, c: i32) -> i32:
    value := a and b < c < a  # error: syntax-error
    +1

fn unfinished() -> i32:
    values := [  # error: unclosed-delimiter
        +1
    +2

fn checked() -> string:
    broken(1)  # no error: `broken` holds a parsing error
    +3  # error: type-mismatch
```

1. r[grammar.recovery.statement] After the first parsing error in a statement, an implementation must suppress further parsing errors rooted in that statement.
2. r[grammar.recovery.unclosed] After an `unclosed-delimiter` error, an implementation must suppress parsing errors on later lines within that delimiter.
3. r[grammar.recovery.item] A top-level item whose source holds a parsing error is not checked, and a use of a name it declares or binds reports nothing more. Every other top-level item of the file is checked. An item's source runs from its first token to the next top-level item. An error found while parsing an item belongs to that item wherever it is reported. In `enum impl`, the missing name reported at `impl` is the enum's.

> **Why.** One diagnostic identifies the root cause without presenting its
> syntactic fallout as independent mistakes. Checking the other items
> reports every independent mistake in one run, as Go's `go/types` and
> TypeScript do after a syntax error.

## Test Blocks

A file may hold one `tests:` block, whose items are compiled only for tests:

```ebnf
tests_block = "tests", ":", NEWLINE, INDENT, tests_item, { tests_item },
              DEDENT ;

tests_item = use_decl
           | decorated_decl
           | declaration
           | top_level_statement
           ;
```

```text complete lang/grammar/test-blocks/tests-block-items.hd
fn late_fee(days: i32) -> i32:
    if days > 30: 5 else: 0

tests:
    use std.testing.assert_equal

    fn overdue() -> i32: 31

    it("charges a fee after 30 days"):
        assert_equal(late_fee(overdue()), 5, reason="one day late")
```

1. r[grammar.tests.block] A `tests:` block is a top-level item that holds its module's test-only items.
2. r[grammar.tests.item-forms] Its items take the forms of top-level items: use declarations, decorated declarations, declarations, and statements.
3. r[grammar.tests.top-level] A `tests:` block may appear only at module top level. A `tests:` block inside a suite or inside another `tests:` block is an error. Error: `syntax-error`.
4. r[grammar.tests.once] A file may have at most one `tests:` block. A second block is an error. Error: `duplicate-tests-block`.
5. r[grammar.tests.registration] Each statement of the block must be a test registration call, as [`module.testing.position-statements`](10-modules.md#r-module.testing.position-statements) specifies.
6. r[grammar.tests.keyword] `tests` is a reserved word, so it never names a declaration or binding.

```text error-fragment lang/grammar/test-blocks/tests-block-in-function.hd|lang/grammar/test-blocks/duplicate-tests-block.hd
fn helper() -> void:
    tests:  # error: syntax-error
        pass

tests:
    it("first block"):
        pass

tests:  # error: duplicate-tests-block
    it("second block"):
        pass
```

> **Why.** Like Rust's `#[cfg(test)] mod tests`, one block groups a file's
> test-only code, and the normal build never sees it.

See also: [Tests Blocks](03-names-and-scopes.md#tests-blocks),
[Standard Testing](10-modules.md#standard-testing).

## Statements

Statements, including local declarations, follow this grammar:

```ebnf
statement = suite_statement
          | function_decl
          | data_decl
          | enum_decl
          | trait_decl
          | type_decl
          | impl_decl
          | simple_statement, NEWLINE
          ;

suite_statement = suite_expression
                | trailing_block_call
                | "_", ":=", suite_right_side
                | identifier, ":=", { identifier, ":=" },
                  suite_right_side
                | "let", pattern, [ ":", type ], "=",
                  suite_right_side
                | "using", [ "!" ], identifier, [ ":", type ], "=",
                  suite_right_side
                | let_else_statement
                | assignment_target, ( "=" | compound_assign_op ),
                  suite_right_side
                | "return", suite_right_side
                | "break", suite_right_side
                ;

suite_right_side = suite_expression | trailing_block_call ;

simple_statement = let_statement
                 | using_statement
                 | discard_statement
                 | assignment_statement
                 | return_statement
                 | break_statement
                 | continue_statement
                 | expression_statement
                 ;

let_statement = "let", pattern, [ ":", type ], "=",
                closed_expression ;

let_else_statement = "let", pattern, [ ":", type ], "=",
                     closed_expression, "else", ":", suite_body ;

using_statement = "using", [ "!" ], identifier, [ ":", type ], "=",
                  closed_expression ;

discard_statement = "_", ":=", closed_expression ;

assignment_statement = assignment_target, ( "=" | compound_assign_op ),
                       closed_expression ;
assignment_target = postfix_expression | dereference_expression ;

compound_assign_op = "+=" | "-=" | "*=" | "/=" | "%="
                   | "&=" | "|=" | "^=" | "<<=" | ">>="
                   ;

return_statement = "return", [ closed_expression ] ;
break_statement = "break", [ closed_expression ] ;
continue_statement = "continue" ;
expression_statement = closed_expression ;

inline_statement = "let", pattern, [ ":", type ], "=", inline_expression
                 | "using", [ "!" ], identifier, [ ":", type ], "=", inline_expression
                 | "_", ":=", inline_expression
                 | assignment_target, ( "=" | compound_assign_op ),
                   inline_expression
                 | "return", [ inline_expression ]
                 | "break", [ inline_expression ]
                 | continue_statement
                 | inline_expression
                 ;
```

### Let Statements

A `let` statement binds the names of a pattern to the parts of its
initializer:

```text complete lang/grammar/statements/let-data-pattern.hd
struct Point:
    x: i32
    y: i32

fn total(point: Point, pair: (i32, i32)) -> i32:
    let Point { x, y: py } = point
    let (low, _) = pair
    let sum = x + py
    sum = sum + low
    sum
```

1. r[grammar.stmt.let-pattern] A `let` takes any `match` pattern: a name, `_`, a literal, or a tuple, data, or variant pattern, nested to any depth.
2. r[grammar.stmt.let-pattern.tuple] A multi-name `let` is a tuple pattern, so its names stand in parentheses, as in `let (a, b) = ...`.
3. r[grammar.stmt.let-list.bare] A multi-name `let` without parentheses, as in `let a, b = ...` or `let mut log, db = ...`, is an error whose fix-it adds the parentheses. Error: `syntax-error`.
4. r[grammar.stmt.let-pattern.parenthesized] Parentheses around one pattern with no comma form no pattern, so `let (a) = ...` is an error. Error: `syntax-error`.
5. r[grammar.stmt.let-pattern.mut] In a `let` pattern, `mut` may precede each name the pattern binds, as in `let mut user = ...`, `let (mut log, db) = ...`, and `let Point { mut tags, name } = ...`.
6. r[grammar.stmt.let-mut.per-name] A `mut` belongs to the one name it precedes. What it makes writable is a semantic rule of [Writable Places](04-type-system.md#writable-places).
7. r[grammar.stmt.let-mut.only-let] Only `let` accepts it: `mut user := ...` and `for mut item in items:` are errors. Error: `syntax-error`.
8. r[grammar.stmt.let-pattern.semantic] Whether a pattern may fail, and so needs an `else`, is a semantic rule of [Let Patterns](06-control-flow.md#let-patterns).

```text mixed lang/grammar/statements/let-list-without-mut.hd|lang/grammar/statements/let-mut-short-binding.hd|lang/grammar/statements/let-mut-bare-list.hd|lang/grammar/statements/let-bare-list.hd|lang/grammar/statements/let-list-one-name.hd
fn pair() -> (List[i32], List[i32]): ([1], [2])

fn invalid() -> void:
    let (first, second) = pair()  # valid: no mut needed
    mut total := 0  # error: syntax-error
    let mut log, db = pair()  # error: syntax-error
    let a, b = pair()  # error: syntax-error
    let (only) = pair()  # error: syntax-error
```

> **Why.** In `let mut log, db`, a reader may take `mut` as covering both
> names. The parentheses show that it belongs to `log` alone. A multi-name
> `let` uses them even without `mut`, since one shape reads better than two
> spellings.

### Let-Else Statements

A **let-else** statement adds `else:` and a block, which runs when the
pattern does not match:

```text complete lang/grammar/statements/let-else.hd
fn find(id: i32) -> i32?:
    if id == 0: .Some(7) else: .None

fn sum(id: i32) -> i32?:
    let .Some(first) = find(id) else: return .None
    let .Some(second) = find(id + 1) else:
        return .None
    .Some(first + second)
```

1. r[grammar.stmt.let-else] A `let` statement may end in `else`, `:`, and a suite body, as the `let_else_statement` production states.
2. r[grammar.stmt.let-else.same-line] The else body may be a same-line suite, as in `let .Some(user) = find(id) else: return .None`, or an indented suite.
3. r[grammar.stmt.let-else.closed] The initializer of a let-else is a `closed_expression`, so it cannot end in a suite. Parentheses hold such an initializer, as in `let .Some(v) = (if c: a else: b) else: return`.
4. r[grammar.stmt.let-else.not-inline] A let-else is never a same-line suite body. In `if ok: let .Some(v) = f() else: return`, layout ends the `if` suite before `else`, so the `else` belongs to the `if`.
5. r[grammar.stmt.let-else.semantic] The else block must diverge, which is a semantic rule of [Let Patterns](06-control-flow.md#let-patterns).

> **Why.** An else body that returns early keeps the matched names at the
> function's own indentation. Rust's `let ... else` and Swift's
> `guard let ... else` read the same way.

### Short Binding Lists

A `:=` binding binds exactly one name; destructuring uses `let`:

```text complete lang/grammar/statements/binding-list.hd|lang/lexical/physical-and-logical-lines/paren-line-new-statement.hd
fn pair() -> (usize, usize): (1, 2)

fn split() -> usize:
    total := 0
    let (low, high) = pair()
    total + low + high
```

1. r[grammar.stmt.short-binding.one-name] `:=` binds exactly one name, as in `total := 0`.
2. r[grammar.stmt.short-binding.let-only] A pattern before `:=`, such as `(a, b) := pair`, `Point { x, y } := p`, or `.Some(v) := found`, is an error whose fix-it writes `let` and `=`, as in `let (a, b) = pair`. Error: `missing-let`.
3. r[grammar.stmt.short-binding.bare-list] A bare list before `:=`, as in `a, b := pair`, is an error whose fix-it writes `let (a, b) = pair`. Error: `syntax-error`.
4. r[grammar.stmt.typed-binding.let] A binding with a type annotation must begin with `let`. So `x: T = v` is an error whose fix-it writes `let x: T = v`, or `x := v` without the type. Error: `missing-let`.

```text mixed lang/grammar/statements/short-binding-data-pattern.hd|lang/grammar/statements/short-binding-tuple-pattern.hd|lang/grammar/statements/bare-binding-list.hd|lang/grammar/statements/binding-list-one-name.hd|lang/grammar/statements/declaration-without-let.hd
struct Point:
    x: i32
    y: i32

fn sum(p: Point, pair: (i32, i32)) -> i32:
    Point { x, y } := p  # error: missing-let
    (low, high) := pair  # error: missing-let
    a, b := pair  # error: syntax-error
    display_name: string = "Ada"  # error: missing-let
    x + y
```

> **Note.** For `x: T = v`, the `missing-let` message reads: "a binding
> with a type annotation must begin with 'let'; write `let x: T = ...`, or
> `x := ...` without the type". It does not call the binding mutable.

> **Why.** One way to destructure is easier to read and to write than
> two. `let` already takes every pattern, and `:=` stays the short form
> for one name.

### Discard Statements

1. r[grammar.stmt.discard] The dedicated discard forms make `_ := expression` a statement without making the placeholder `_` an identifier or a binding pattern.
2. r[grammar.stmt.discard.suite] The suite form of a discard exists for the same reason when the discarded expression owns an indented suite.
3. r[grammar.stmt.using-split] A statement that starts with the contextual word `using`, an optional glued `!`, and a name on the same line is a `using_statement`. The semantic rules are in [Using Bindings](06-control-flow.md#using-bindings).
4. r[grammar.stmt.using-split.one-name] A `using` or `using!` statement binds exactly one name: no pattern and no `mut`.

```hd complete
fn twice(n: i32) -> i32: n * 2

fn demo() -> void:
    _ := twice(21)   # the value is discarded
```

### Suite Statements

1. r[grammar.stmt.suite] A `suite_statement` is a statement whose outermost expression owns a suite.
2. r[grammar.stmt.suite.end] Its final `DEDENT`, or the `SUITE_END` of a same-line suite, terminates the statement; it does not require another `NEWLINE`.
3. r[grammar.stmt.suite.right-side] This separate production is what permits `value := if ...`, `let callback = fn ...`, and similar direct right-hand-side forms.
4. r[grammar.stmt.suite.trailing-block] Every right-hand side that accepts a suite expression, after `:=`, `let ... =`, `=`, `_ :=`, `return`, and `break`, also accepts a trailing block call.
5. r[grammar.stmt.chain] A chain of bindings continues only with single names, as in `a := b := if c: 1 else: 2`.
6. r[grammar.stmt.suite.in-delimiters] A suite expression nested inside delimiters remains part of its enclosing expression, and the enclosing statement ends normally after the closing delimiter.

```hd complete
fn choose(flag: bool) -> i32:
    y := if flag: +1 else: +2
    y
```

### Statements Ending At A Newline

1. r[grammar.stmt.closed] A statement that ends at `NEWLINE` takes a `closed_expression`, which cannot end in a suite. Layout emits no `NEWLINE` after a suite's `SUITE_END` or `DEDENT`.
2. r[grammar.stmt.closed.suite-alternatives] Only the `suite_statement` alternatives may end in a suite.
3. r[grammar.stmt.closed.examples] Thus `y := if c: 1 else: 2` is a statement, but `_ := y := if c: 1 else: 2` and `return y := if c: 1 else: 2` are syntax errors. Error: `syntax-error`.
4. r[grammar.stmt.closed.parenthesized] Parenthesizing the inner binding makes them valid.

```text mixed lang/grammar/statements/discard-binding-ends-in-suite.hd|lang/grammar/statements/return-binding-ends-in-suite.hd
fn choose(flag: bool) -> i32:
    _ := y := if flag: 1 else: 2  # error: syntax-error
    return y := if flag: 1 else: 2  # error: syntax-error
```

### Same-Line Suite Bodies

1. r[grammar.inline.statement] A same-line suite body is an `inline_statement`.
2. r[grammar.inline.closed-by-layout] Layout closes a same-line suite at the end of its logical line and at any comma at the suite's own delimiter depth.
3. r[grammar.inline.no-comma] The body therefore contains no comma at that depth and no indented suite.
4. r[grammar.inline.no-if] It also contains no same-line `if` at that depth: `if a: if b: 1 else: 2 else: 3` and `fn f() -> i32: if c: 1 else: 2` are syntax errors. Error: `syntax-error`.
5. r[grammar.inline.nested-if] Parentheses nest a conditional, as in `if a: (if b: 1 else: 2) else: 3`, and an indented body may hold one.
6. r[grammar.inline.else-if] `else if` continues the same conditional rather than nesting one.
7. r[grammar.inline.loops] Same-line `for` and `while` loops may still appear directly in a same-line suite.
8. r[grammar.inline.let-pattern] A `let` statement may be a same-line suite body, because a pattern's commas stand inside brackets, as in `if ok: let (a, b) = pair` and `if ok: let Point { x, y } = p`.
9. r[grammar.inline.bare-comma] The bare comma forms still close the suite, so `if ok: a, b := pair` and `if ok: let a, b = pair` are syntax errors. Error: `syntax-error`.

> **Note.** The `late_fee` example starts its `if` in an indented function
> body, not a same-line suite, so it is valid.

```text mixed lang/grammar/statements/nested-same-line-if.hd|lang/grammar/statements/same-line-if-in-function-body.hd|lang/grammar/statements/same-line-suite-comma.hd|lang/grammar/statements/same-line-suite-bare-let-list.hd
fn pair() -> (i32, i32): (1, 2)

fn pick(a: bool, b: bool) -> i32:
    v := if a: if b: 1 else: 2 else: 3  # error: syntax-error
    v

fn sign(x: i32) -> i32: if x < 0: -1 else: 1  # error: syntax-error

fn release(flag: bool) -> void:
    if flag: a, b := pair()  # error: syntax-error
    if flag: let a, b = pair()  # error: syntax-error
```

> **Note.** A binding is scoped to its block, so a name that a same-line
> suite binds is never read after the suite ends. The
> [`unused-local-binding`](06-control-flow.md#r-flow.unused.lint)
> warning reports it:

```text mixed lang/grammar/statements/same-line-let-list-underscore.hd|cli/lint-unused-bindings/src/main.hd
fn pair() -> (i32, i32): (1, 2)

fn split(ready: bool) -> void:
    if ready: let (low, high) = pair()  # warning: unused-local-binding
```

### Expressions Followed By Another Token

1. r[grammar.continued.positions] Where another token follows an expression inside brackets, the grammar uses `continued_expression`.
2. r[grammar.continued.position-list] Those positions are the header of a control-flow expression written directly inside brackets, a comprehension clause, and a map key. They are also a spread before `...` and a parameter decorator.
3. r[grammar.continued.no-same-line-suite] A `continued_expression` cannot end in a same-line suite, because layout would extend that suite over the following token.
4. r[grammar.continued.layout] Layout ends a same-line suite only at a line boundary outside brackets, at a comma or closing delimiter at its depth, or before `else`.
5. r[grammar.continued.indented-suite] A `continued_expression` may end in an indented suite, except a closure body.
6. r[grammar.continued.no-closure] After an indented closure body inside brackets, the next line must start with `,` or a closing delimiter, so `indented_suite_expression` has no closure alternative.
7. r[grammar.closed.outside-brackets] Outside brackets, an expression followed by another token cannot end in any suite.
8. r[grammar.closed.header-positions] A control-flow header in a statement and a match guard therefore take a `closed_expression`.
9. r[grammar.closed.bracketed-suite] A suite may still appear inside brackets within the header, as in `if check(fn(x): ...):`.
10. r[grammar.closed.indented-header] But a statement `if fn() -> bool:`, followed by the closure's indented body and then a line beginning `: 1 else: 2`, is a syntax error. Its header ends in an indented suite. Error: `syntax-error`.
11. r[grammar.closed.nested-statements] The statements of a suite nested inside brackets follow the same rule, because they are statements too.

```text mixed lang/grammar/statements/header-after-indented-suite.hd
fn pick() -> i32:
    if fn() -> bool:  # error: syntax-error
        true
    : 1 else: 2
```

See also: [Physical And Logical Lines](01-lexical-structure.md#physical-and-logical-lines).

### Semantic Statement Rules

1. r[grammar.stmt.semantic] Whether a statement may appear in a particular value-producing block is a semantic rule.
2. r[grammar.stmt.break] In particular, `break` is valid only inside a loop, and `break` with a value is valid only in a loop with an `else` suite.
3. r[grammar.stmt.assign-place] An assignment target must resolve to a reassignable local, a writable place's field or element, a [call place](05-expressions.md#callable-values), or a [tuple of places](05-expressions.md#tuple-assignment). Other postfix expressions are errors. Error: `invalid-assignment-target`.
4. r[grammar.stmt.compound-assign] A compound assignment `place op= value` takes the same left side as an assignment, and its right side follows the same forms as `=`. [Compound Assignment](05-expressions.md#compound-assignment) defines it.
5. r[grammar.stmt.no-copy-assignment] A statement `place ...= value` is a syntax error. Error: `syntax-error`.

```hd complete
fn demo() -> void:
    let x = 1
    x = x + 1   # x is a reassignable local
```

```text mixed lang/grammar/statements/copy-assignment-local.hd
fn invalid() -> void:
    let value = 1
    value ...= 2  # error: syntax-error
```

See also: [Data Embedding](08-data-and-enums.md#data-embedding).

## Declarations

A declaration is an optionally public named declaration or an
implementation:

```ebnf
declaration = [ "pub" ], ( function_decl
                         | data_decl
                         | enum_decl
                         | trait_decl
                         | type_decl )
            | impl_decl
            ;
```

1. r[grammar.decl.impl-no-pub] `pub` is not accepted before an `impl` declaration.

> **Why.** Implementations are not independently named module members.

### Functions

```ebnf
function_decl = "fn", callable_name, [ function_generic_params ], parameter_clause,
                [ "->", function_result_type ], [ requirement_clause ], ":",
                suite_body ;

function_result_type = result_type ;
opaque_result_type = "impl", bound_trait_type ;

callable_name = identifier, [ "!" ] ;

suite_body = inline_suite_body
           | NEWLINE, INDENT, statement, { statement }, DEDENT
           ;

inline_suite_body = inline_statement, SUITE_END ;

parameter_clause = "(", [ parameter_list ], ")" ;
parameter_list = parameter, { ",", parameter }, [ "," ] ;

parameter = receiver_parameter
          | { parameter_decorator }, value_parameter
          ;

parameter_decorator = "@", continued_expression ;
value_parameter = [ "mut" ], identifier, ":", parameter_type, [ "=", expression ]
                | [ "mut" ], identifier, "...", ":", type
                ;

parameter_type = type | anonymous_parameter_type | crossing_parameter_type ;
anonymous_parameter_type = "impl", bound_trait_type, [ "&", lifetime ] ;
crossing_parameter_type = "fn", [ "!" ], "(", [ type_list ], ")", "->", type,
                          "+", bound_trait_type, [ "&", lifetime ],
                          [ requirement_clause ] ;

receiver_parameter = "self" | "mut", "self"
                   | "&", [ lifetime ], "self" | "&", [ lifetime ], "mut", "self"
                   | "*", "self" | "*", "mut", "self" ;
```

1. r[grammar.fn.receiver] The receiver forms are valid only for methods.
2. r[grammar.fn.receiver-ref] `&self` and `&mut self` are receivers that take a reference; [Reference Receivers](07-functions.md#reference-receivers) states their meaning.
3. r[grammar.fn.receiver-counted] `*self` and `*mut self` are receivers that take a counted reference, for a method that keeps `self`. [Reference Receivers](07-functions.md#reference-receivers) states their meaning.
4. r[grammar.fn.param-mut] `mut` before a parameter name marks a parameter whose value changes. [Parameters](07-functions.md#parameters) states its meaning.
5. r[grammar.fn.decorator-param-targets] Among function parameters, parameter decorators are valid only on value parameters of module-level named functions and of methods. Variant payload parameters also accept them, as [Enums](#enums) states.
6. r[grammar.fn.decorator.lines] Within a multiline parameter clause, each decorator may occupy its own prefix line; delimiter line breaks do not terminate the parameter.
7. r[grammar.fn.vararg-name] A [vararg](07-functions.md#varargs) parameter writes `...` after its name, as in `values...: List[i32]`; it takes no default and must be the final positional parameter.
8. r[grammar.fn.semantic] Default-argument ordering and the requirement-free rule are semantic constraints defined in [Functions](07-functions.md).
9. r[grammar.fn.opaque-result-nested] `impl` may occur in a named-function result annotation, including nested ordinary type arguments, tuples and optional types.
10. r[grammar.fn.impl-parameter] A named function's complete value-parameter annotation may be `impl` followed by one bound trait type and, optionally, `&` followed by one lifetime.
11. r[grammar.fn.impl-type.positions] Outside a named-function result annotation or the complete annotation of one of its value parameters, `impl` is invalid. In particular, it is invalid in fields, bindings, closure annotations, function types, requirement rows and nested parameter types. Error: `syntax-error`.
12. r[grammar.fn.opaque-bound.no-nesting] An `impl` type must not appear inside another `impl` bound. Error: `syntax-error`.
13. r[grammar.fn.crossing-parameter] A named function or method may use a crossing function type as a complete value-parameter annotation. Its result precedes `+`, one marker, optionally `&` with one lifetime, then the row. [Crossing Closures](07-functions.md#crossing-closures) gives its meaning.
14. r[grammar.fn.crossing-parameter.positions] A marker bound anywhere else is an error. This excludes fields, bindings, closure annotations, results, type arguments and nested parameter types. Error: `syntax-error`.

```text mixed lang/functions/parameters/nonfinal-vararg-declaration.hd
fn scaled(values...: List[i32], factor: i32) -> i32: factor  # error: nonfinal-vararg
```

### Data Types

```ebnf
data_decl = "struct", identifier, [ type_params ], ":", data_suite ;

data_suite = "pass", SUITE_END
             | NEWLINE, INDENT,
               ( "pass", NEWLINE
               | data_member, { data_member } ), DEDENT
             ;

data_member = { decorator_line }, ( data_field | embedded_field ), NEWLINE
              ;

data_field = [ "pub" ], identifier, ":", type, [ "=", closed_expression ] ;
embedded_field = named_type ;
```

1. r[grammar.data.embedded] An embedded field must denote a struct type.
2. r[grammar.data.embedded.no-pub] An embedded field takes no `pub` marker, so `pub Base` in a struct body is an error. Error: `syntax-error`.
3. r[grammar.data.default] Field default expressions have the requirement-free constraint specified in [Field Defaults](08-data-and-enums.md#field-defaults).

```text mixed lang/grammar/declarations/pub-embedded-field.hd
pub struct Base:
    id: string

pub struct Post:
    pub Base  # error: syntax-error
    pub title: string
```

> **Why.** An embedded field is always public.

See also: [Struct Declarations](08-data-and-enums.md#struct-declarations).

### Enums

```ebnf
enum_decl = "enum", identifier, [ type_params ],
            [ enum_parameter_clause ], ":",
            NEWLINE, INDENT, enum_variant, { enum_variant }, DEDENT ;

enum_variant = { decorator_line }, identifier, [ variant_parameter_clause ],
               [ "->", variant_shared_data ], NEWLINE ;

enum_parameter_clause = "(", [ enum_parameter_list ], ")" ;
enum_parameter_list = enum_parameter, { ",", enum_parameter }, [ "," ] ;
enum_parameter = [ identifier, ":" ], type, [ "=", expression ] ;
variant_parameter_clause = "(", [ data_parameter_list ], ")" ;
data_parameter_list = data_parameter, { ",", data_parameter }, [ "," ] ;
data_parameter = { parameter_decorator }, [ identifier, ":" ], type ;

variant_shared_data = identifier, argument_clause ;
```

1. r[grammar.enum.variant-result] The optional variant result initializes constructor data shared by every variant, as in `NotFound -> StatusCode(404)`.
2. r[grammar.enum.defaults] Only shared enum constructor parameters may declare defaults.
3. r[grammar.enum.defaults.rules] Their ordering and requirement-free constraints follow function-parameter defaults.
4. r[grammar.enum.payload-decorator] A variant payload parameter may carry parameter decorators, as in `Moved(to: string, @rename("why") reason: string)`. They attach [facts](14-annotations.md#facts) to that payload member.

### Traits And Implementations

```ebnf
trait_decl = "trait", identifier, [ type_params ],
             [ "<", trait_supertrait_bounds ],
             ( NEWLINE
             | ":", NEWLINE, INDENT,
               trait_member, { trait_member }, DEDENT )
             ;

supertrait_bounds = bound_trait_type, { "&", bound_trait_type } ;
trait_supertrait_bounds = supertrait_bound, { "&", supertrait_bound } ;
supertrait_bound = bound_trait_type ;

trait_member = associated_type_decl
             | { decorator_line }, "fn", callable_name, [ function_generic_params ],
               parameter_clause,
               "->", function_result_type, [ method_where_clause ],
               [ requirement_clause ],
               ( NEWLINE | ":", suite_body )
             ;

impl_decl = "impl", [ generic_params ], impl_header_types,
            [ "by", identifier ],
            ( NEWLINE
            | ":", NEWLINE, INDENT,
              impl_member, { impl_member }, DEDENT )
            ;

impl_header_types = trait_type, "for", type
                  | "!", trait_type, "for", type
                  | type
                  ;

impl_member = associated_type_decl
            | { decorator_line }, method_decl
            | intrinsic_method
            | derivation_line
            ;

intrinsic_method = "@", "intrinsic", NEWLINE, "fn", callable_name,
                   [ function_generic_params ], parameter_clause,
                   "->", function_result_type, NEWLINE ;

derivation_line = ( identifier | "Self" ), ( "=" | "+=" ), closed_expression,
                  NEWLINE ;

method_decl = [ "pub" ], "fn", callable_name, [ function_generic_params ],
              parameter_clause, [ "->", function_result_type ],
              [ method_where_clause ], [ requirement_clause ], ":", suite_body ;

method_where_clause = "where", where_bound, { ",", where_bound } ;
where_bound = identifier, "<", supertrait_bounds ;

associated_type_decl = "type", identifier, [ "<", supertrait_bounds ],
                       [ "=", type ], NEWLINE ;
```

1. r[grammar.impl.inherent] `impl T:` is an inherent implementation.
2. r[grammar.impl.trait] `impl Trait for T:` is a trait implementation.
3. r[grammar.impl.negative] `impl !Trait for T` is a negative implementation. [Copy](13-values-and-references.md#copy) states where one is valid.
4. r[grammar.impl.delegation-field] Except when `E` is `Structure`, `impl Trait for T by E` delegates the trait to the embedded field `E` of `T` and may omit its body.
5. r[grammar.trait.marker] A trait declaration without a body is a marker trait.
6. r[grammar.impl.bodyless] A trait implementation may omit its body when the trait is a marker or when every trait method has a default.
7. r[grammar.impl.pub-method] A `pub` method is permitted only in an inherent implementation; trait method visibility follows the trait. A `pub` trait method or trait implementation method is an error. Error: `trait-method-visibility`.
8. r[grammar.trait.method-end] A bodyless trait method ends at `NEWLINE`; a default method has `:` followed by a suite.
9. r[grammar.trait.supertrait] `trait Child < Parent:` declares `Parent` as a supertrait and opens the body with `:`.
10. r[grammar.decl.bound-vs-colon] In declarations, `<` introduces a bound (a supertrait or a generic parameter bound), while `:` means "has type" or opens a suite.
11. r[grammar.trait.method-receiver] A function member whose first parameter is a receiver (`self`, `mut self`, `&self`, or `&mut self`) is a method; a receiverless member is an associated function.
12. r[grammar.trait.associated-type] Associated type declarations omit `=` in a trait requirement and provide `= type` in an implementation.
13. r[grammar.trait.associated-type.bound] Only a trait's associated type declaration may name bounds after `<`. Bounds in an implementation's declaration are an error. Error: `syntax-error`.
14. r[grammar.impl.inline-bounds.v2] Generic implementations state every bound on their own parameters inline in the generic parameter list. Only a method can have a separate `method_where_clause`. It bounds the enclosing trait's or implementation's parameters ([Method Bounds On Enclosing Parameters](09-traits.md#method-bounds-on-enclosing-parameters)).
15. r[grammar.impl.by-structure] `impl Trait for T by Structure` declares a derivation template or a derivation block, as [Typed Derivation](14-annotations.md#typed-derivation) defines.
16. r[grammar.impl.by-no-trait] `impl T by Structure`, without a trait, declares a derivation block with no trait, as [Derivation Blocks With No Trait](14-annotations.md#derivation-blocks-with-no-trait) defines.
17. r[grammar.impl.by-no-trait.other] In a header without a trait, `by` followed by any other name is a semantic error, not a grammar error, as [`trait.by.no-trait`](09-traits.md#r-trait.by.no-trait) defines.
18. r[grammar.impl.derivation-line] A `derivation_line` is a member line. Its placement and meaning are defined in [Member Lines](14-annotations.md#member-lines).
19. r[grammar.impl.derivation-line.forms] Which right sides a member line accepts is a semantic rule of [Member Lines](14-annotations.md#member-lines), not a grammar rule.
20. r[grammar.impl.intrinsic-method] An `intrinsic_method` is an implementation method without a body. [Intrinsic Methods](09-traits.md#intrinsic-methods) defines where one is valid.

```text mixed lang/grammar/declarations/pub-trait-method.hd|lang/grammar/declarations/colon-supertrait.hd
pub trait Printable:
    pub fn to_string(&self) -> string  # error: trait-method-visibility

trait Named:
    fn name(&self) -> string

trait Greeter: Named  # error: syntax-error
```

See also: [Trait Delegation](09-traits.md#trait-delegation).

### Type Declarations

```ebnf
type_decl = "type", identifier, [ type_params ],
            ( "=", ( type | row_alias_target ) | "(", type, ")" ), NEWLINE ;
row_alias_target = "$", requirement_row ;
```

1. r[grammar.type-decl.alias] The `=` form declares a transparent alias.
2. r[grammar.type-decl.newtype] The parenthesized form declares a nominal single-field newtype.
3. r[grammar.type-decl.row-alias.dollar] An `=` form whose right side is a row after `$`, as in `type AppRow = $ Db + Cache` or `type NoRow = $()`, declares a row alias.
4. r[grammar.type-decl.row-alias.bare] A right side that joins keys with `+` but has no `$`, as in `type AppRow = Db + Cache`, parses, and [`req.row.alias.dollar.missing`](11-requirements-and-suspension.md#r-req.row.alias.dollar.missing) rejects it.
5. r[grammar.type-decl.alias.bare-trait.reference-values] A right side of one trait without `$`, as in `type Store = Db`, parses as a type, and [`types.trait.value.dyn-required.reference-values`](04-type-system.md#r-types.trait.value.dyn-required.reference-values) rejects it.
6. r[grammar.type-decl.row-alias.no-and] `&` joins bounds only, so `type Both = $ Db & Cache` is an error. Error: `syntax-error`.

```text mixed lang/grammar/declarations/row-alias-and-operator.hd
trait Db

trait Cache

type AppRow = $ Db + Cache

type Both = $ Db & Cache  # error: syntax-error
```

See also: [Row Aliases](11-requirements-and-suspension.md#row-aliases).

## Generic Parameters And Bounds

```ebnf
type_params = "[", type_parameter, { ",", type_parameter }, [ "," ], "]" ;
generic_params = "[", generic_parameter, { ",", generic_parameter }, [ "," ], "]" ;
function_generic_params = "[", function_generic_parameter,
                          { ",", function_generic_parameter }, [ "," ], "]" ;

type_parameter = [ variance ], identifier, [ "<", trait_bounds ],
                 [ type_default ]
               | const_parameter_decl
               | row_parameter_decl, [ type_default ]
               | lifetime ;
generic_parameter = identifier, [ "<", trait_bounds ]
                  | const_parameter_decl
                  | row_parameter_decl
                  | lifetime ;
row_parameter_decl = "$", identifier ;
function_generic_parameter = identifier, [ "<", trait_bounds ], [ type_default ]
                           | const_parameter_decl
                           | row_parameter_decl, [ type_default ]
                           | lifetime ;
const_parameter_decl = identifier, "<", "const", type ;
type_default = "=", type_argument ;
variance = "+" | "-" ;

trait_bounds = trait_bound, { "&", trait_bound } ;
trait_bound = bound_trait_type | lifetime ;
bound_trait_type = qualified_name, [ bound_type_arguments | fn_bound_arguments ] ;
fn_bound_arguments = "(", [ type_list ], ")", "->", type,
                     [ requirement_clause ] ;
bound_type_arguments = "[", bound_type_argument_list, [ "," ], "]" ;
bound_type_argument_list = generic_argument, { ",", generic_argument },
                           { ",", associated_type_binding }
                         | associated_type_binding,
                           { ",", associated_type_binding }
                         ;
associated_type_binding = identifier, "=", type ;
generic_argument = type_argument | lifetime ;
trait_type = qualified_name, [ type_arguments ] ;
```

### Const Generic Parameter Syntax

1. r[grammar.generic.const.declaration] A const generic parameter writes its name, `< const`, and its declared type, as in `N < const usize`.
2. r[grammar.generic.const.positions] A const generic parameter may occur in the generic parameter list of a struct, enum, trait, `type` declaration, function, method, or implementation.
3. r[grammar.generic.const.no-default] A const generic parameter takes no default in stage 1, so `N < const usize = 4` is an error. Error: `syntax-error`.
4. r[grammar.generic.const.argument] A positional generic argument may be an expression when its corresponding parameter is const.

```hd complete
struct Fixed[T, N < const usize]:
    value: T

fn keep[T, N < const usize](value: Fixed[T, N]) -> Fixed[T, N]:
    value
```

> **Why.** The `const` marker distinguishes a value slot from a type slot.
> The declared type fixes evaluation and identity before specialization.

### Multiple Bounds

1. r[grammar.generic.bound.and] Several trait bounds on one type are joined with `&`, as in `T < Eq & Hash`, and the type implements every one.
2. r[grammar.generic.bound.and.positions] `&` joins bounds in every bound position: a generic parameter, a supertrait list, and an implementation's generic parameters.
3. r[grammar.generic.bound.and.examples] For example, `trait Ord < Eq & PartialOrd` and `impl[T < Eq & Hash] Hash for Bag[T]` join bounds with `&`.
4. r[grammar.generic.bound.and.types-only] Bounds appear only in type positions, so a bound's `&` never conflicts with the bitwise `&` of an expression.
5. r[grammar.generic.bound.lifetime] A type parameter's bounds may include a lifetime, as in `T < Display & 'static`. A supertrait list or an associated type's bounds that write one is an error. Error: `syntax-error`.

```hd complete
trait Named:
    fn name(&self) -> string

trait Tagged:
    fn tag(&self) -> string

fn label[T < Named & Tagged](value: T) -> string:
    value.name() + value.tag()   # T implements both traits
```

> **Why.** `&` means both at once, as in Java `<T extends A & B>`, TypeScript
> and Scala 3 `A & B`, and Swift `P & Q`. It leaves `+` to requirement rows,
> so each operator has one meaning.

### Associated Type Bindings In Bounds

1. r[grammar.generic.binding] A trait in a generic parameter bound may end its bracketed arguments with associated type bindings. So `I < Supplier[Item = T]` requires `I` to implement `Supplier` with `I::Item` equal to `T`.
2. r[grammar.generic.binding.order] Bindings follow every positional type argument.
3. r[grammar.generic.binding.positions-key.reference-values] Bindings are valid in `trait_bounds`, in `supertrait_bounds` as in the associated type bound `type Next < Walk[Out = i32]`, and in `trait_supertrait_bounds` as in the trait list `trait Summable < Add[Out = Self]`. They are also valid in a `dyn_type`, as in the trait value type `&dyn Supplier[Item = i32]`, and in a `requirement_key`, as in `$ Store[Item = User]`.
4. r[grammar.generic.binding.trait-type-only] The trait of an implementation header is a `trait_type`, and the qualifier of a trait-qualified call or a method reference is an `expression_trait_type`. Neither takes a binding in its arguments. A binding there is an error. Error: `syntax-error`.
5. r[grammar.generic.binding.named-type] A binding in a `named_type` has no meaning; [Binding Positions](09-traits.md#binding-positions) rejects it, and a trait value type writes its bindings after `dyn`.

```text mixed lang/grammar/generic-parameters-and-bounds/associated-binding-outside-bound.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

struct Constant:
    value: string

impl Supplier[Item = string] for Constant:  # error: syntax-error
    fn get(&self) -> string: self.value
```

See also: [Associated Type Bindings](09-traits.md#associated-type-bindings).

### Type-Argument Default Syntax

A generic parameter may end in `=` and a default type argument, after its
bound:

```text complete lang/grammar/generic-parameters-and-bounds/type-argument-defaults.hd
trait Supplier:
    type Item
    fn get(&self) -> Self::Item

struct Constant: pass

impl Supplier for Constant:
    type Item = string
    fn get(&self) -> string: "constant"

fn pick[T, I < Supplier[Item = T] = Constant](source: I) -> T:
    source.get()
```

1. r[grammar.generic.default.type-row] A `type_default` may end a type or row parameter of a struct, enum, trait, `type` declaration, function, or method, after any bound.
2. r[grammar.generic.default.binding] A binding sits inside a bound trait's brackets, while a default follows them at the level of the parameter list. `I < Supplier[Item = T] = Constant` has both.
3. r[grammar.generic.default.impl] The generic parameters of an implementation use `generic_params`, which has no default. A default there is an error. Error: `syntax-error`.
4. r[grammar.generic.default.semantic] Default order, the names a default may use, and when it applies are semantic rules of [Type-Argument Defaults](04-type-system.md#type-argument-defaults).

```text mixed lang/grammar/generic-parameters-and-bounds/impl-generic-default.hd
struct Box[T]:
    value: T

impl[T = i32] Box[T]:  # error: syntax-error
    fn get(&self) -> T: self.value
```

### Generic Parameter Modifiers

1. r[grammar.generic.variance] Variance markers are valid on generic type declarations, not function generic parameters.
2. r[grammar.generic.row-marker] A `$` before a generic parameter's name, as in `fn map[T, U, $R]`, declares a row parameter, as [Row Parameters](11-requirements-and-suspension.md#row-parameters) specifies.
3. r[grammar.generic.row-marker.no-bound] A row parameter takes no bound, so `$R < Log` is an error. Error: `syntax-error`.
4. r[grammar.generic.row-marker.default] A row parameter's default is a row type argument, as in `$R = $()`.
5. r[grammar.generic.bound.no-mut] A bound takes no `mut` prefix, so `T < mut Named` is an error. Error: `syntax-error`.
6. r[grammar.generic.lifetime] A `lifetime`, as in `fn first['a]`, declares a lifetime parameter, as [Lifetime Parameters](04-type-system.md#lifetime-parameters) specifies.
7. r[grammar.generic.lifetime.alone] A lifetime parameter takes no variance marker, bound, or default, so `'a < Log` is an error. Error: `syntax-error`.

```text mixed lang/grammar/generic-parameters-and-bounds/row-parameter-bound.hd|lang/grammar/generic-parameters-and-bounds/lifetime-parameter-bound.hd|lang/grammar/generic-parameters-and-bounds/const-generic-parameter-default.hd|lang/grammar/generic-parameters-and-bounds/const-generic-parameter-positions.hd
trait Log

fn run[$R < Log](job: fn() -> void $ R) -> void $ R:  # error: syntax-error
    job()

fn first['a < Log](x: &'a i32) -> void: pass  # error: syntax-error

struct Fixed[N < const usize]:
    value: i32

fn const(value: i32) -> i32:
    value

struct Defaulted[N < const usize = 4]:  # error: syntax-error
    value: i32
```

See also: [Keywords And Reserved Words](01-lexical-structure.md#keywords-and-reserved-words).

## Types

```ebnf
type = union_type ;
union_type = type_member, { "|", type_member } ;
type_member = reference_access_type, { "?" }
            | function_type
            ;

reference_access_type = reference_type
                      | ref_type
                      ;

ref_type = "&", [ lifetime, { ".", identifier } ], [ "mut" ],
           ( reference_type | counted_ref_type )
         | counted_ref_type
         ;
counted_ref_type = "*", [ "mut" ], reference_type ;

reference_type = opaque_result_type
               | named_type
               | dyn_type
               | "Self"
               | tuple_type
               | grouped_type
               | associated_type_projection
               | context_type
               ;

named_type = qualified_name, [ bound_type_arguments ] ;
dyn_type = "dyn", bound_trait_type ;
type_arguments = "[", type_argument, { ",", type_argument }, [ "," ], "]" ;
type_argument = type
              | row_type_argument
              | const_argument
              ;
row_type_argument = "$", requirement_row ;
const_argument = expression ;

tuple_type = "(", ")"
           | "(", type, ",", [ type_list ], ")"
           | "(", rest_type, ",", ")"
           ;
rest_type = type, "..." ;

grouped_type = "(", type, ")" ;

function_type = "fn", [ "!" ], "(", [ type_list ], ")",
                "->", type, [ requirement_clause ] ;
type_list = type, { ",", type }, [ ",", rest_type ], [ "," ]
          | rest_type, [ "," ]
          ;

result_type = result_union_type ;
result_union_type = result_type_member, { "|", result_type_member } ;
result_type_member = reference_access_type, { "?" }
                   | result_function_type
                   ;
result_function_type = "fn", [ "!" ], "(", [ type_list ], ")",
                       "->", result_type ;

associated_type_projection = ( qualified_name | "Self" ), "::", identifier ;

qualified_name = identifier, { ".", identifier } ;

requirement_clause = "$", requirement_row ;
requirement_row = requirement_list
                | "(", ")"
                ;
requirement_list = requirement_key, { "+", requirement_key } ;
requirement_key = bound_trait_type ;
```

### Union Type Syntax

```hd complete
fn keep(value: i32 | string) -> i32 | string:
    value
```

1. r[grammar.type.union] A type may join two or more member types with `|`.
2. r[grammar.type.union.only-type] This use of `|` belongs to the type grammar; expression `|` remains the bitwise-or operator.

### Requirement Clauses

1. r[grammar.type.row.plus-keys] A requirement row lists separate requirement keys joined by `+`, as in `$ Db + Cache`.
2. r[grammar.type.row.single] A single key is written alone, as in `$ Console`.
3. r[grammar.type.row.empty] `$()` is the empty row.
4. r[grammar.type.row.one-form] Every position writes a row the same way: a header, a bodyless trait method, a function type, a row type argument, and `$.Context[...]`.
5. r[grammar.type.row.one-form.examples] The header `fn load(id: UserId) -> User $ Db + Cache:` and the type `fn(UserId) -> User $ Db + Cache` write one row.
6. r[grammar.type.row.no-mut-key] A requirement key has no `mut` prefix, so `$ R + mut Logger` is an error. Error: `syntax-error`.
7. r[grammar.type.row.no-parentheses] Parentheses never surround a nonempty row, so the former `$(A + B)` is an error. Error: `syntax-error`.
8. r[grammar.type.row.in-type.comma] Inside a type, a comma after a key ends the row, so `fn f(cb: fn() -> i32 $ A, B) -> i32:` is an error. Error: `syntax-error`.
9. r[grammar.type.row.key-binding] A requirement key may end its bracketed arguments with associated type bindings, as a bound does: `$ Store[Item = User]`.
10. r[grammar.type.row.key-binding.everywhere] Every place that names a key takes the same form, including `$.use`, `$.with`, `$.context`, and `$.Context[...]`. In a provider entry the binding's `=` sits inside the brackets, as in `$.with(Store[Item = User]=store)`.

```text mixed lang/grammar/types/parenthesized-row.hd|lang/grammar/types/a-comma-after-a-row-in-a-type-ends-the-row.hd
trait Clock

trait Logger

fn grouped() -> void $(Clock + Logger): pass  # error: syntax-error

fn run(callback: fn() -> void $ Clock, Logger) -> void: pass  # error: syntax-error
```

### Lifetime Arguments

A lifetime may stand among a named type's arguments, as in `Parser[string, 'a]`.

```hd complete
struct Parser[T, 'src]:
    src: &'src T

fn source['a](parser: &Parser[string, 'a]) -> &'a string:
    parser.src
```

1. r[grammar.type.lifetime-argument] A named type's or a bound's argument list may hold lifetimes beside its type arguments. [Lifetime Structs](13-values-and-references.md#lifetime-structs) gives their meaning.
2. r[grammar.type.lifetime-argument.expression] An expression's type argument list, as in `pick::[i32]`, holds no lifetime, so `pick::['a]` is an error ([`types.lifetime.arguments.type-const`](04-type-system.md#r-types.lifetime.arguments.type-const)). Error: `syntax-error`.

### Row Operators

1. r[grammar.type.row.plus-only] `+` is the only row operator: it joins keys into one row.
2. r[grammar.type.row.plus-marker] Outside a row, `+` appears only before the marker of a crossing parameter's type, by [`grammar.fn.crossing-parameter`](#r-grammar.fn.crossing-parameter). Several bounds on one type are joined with `&`, as in `T < A & B`.
3. r[grammar.type.row.no-subtraction] A `-` between requirement keys, as in the former `$ R - K`, is an error. Error: `syntax-error`.
4. r[grammar.type.row.extension] Removing a key from a callback row is written by extension instead, as [Requirement Polymorphism](11-requirements-and-suspension.md#requirement-polymorphism) specifies.

```text mixed lang/grammar/types/row-subtraction.hd
trait Logger

fn drop_logger[R](callback: fn() -> void $ R) -> void $ R - Logger: callback()  # error: syntax-error
```

### Row Type Arguments

1. r[grammar.type.row-argument] For a row-kinded generic parameter, a type argument may be a row after `$`, as in `Fn[(), void, $ Logger + Clock]`, or `$()` for the empty row.
2. r[grammar.type.row-argument.dollar] A row argument always starts with `$`, even for one key or a row alias, as in `Fn[(), void, $ Db]`.
3. r[grammar.type.row-argument.bare] A bare name for a row-kinded parameter parses as a type, which [`req.row.slot.bare`](11-requirements-and-suspension.md#r-req.row.slot.bare) rejects.
4. r[grammar.type.row-argument.kind] Using a row argument for a type-kinded parameter, or a type for a row-kinded one, is an error. Error: `generic-kind-mismatch`.

```text mixed lang/grammar/types/row-kind-mismatch.hd
struct Box[T]:
    value: T

fn invalid(value: Box[$()]) -> void: pass  # error: generic-kind-mismatch
```

### Modifiers, Optionality, And Grouping

1. r[grammar.type.no-mut] No type starts with `mut`: `mut Suspend[i32]`, `mut Point`, and `mut fn() -> i32` as a type, or `mut fn() -> i32:` as a closure header, are errors. A binding that changes writes `mut` before its name, and a writable reference writes `&mut T` or `*mut T`. Error: `syntax-error`.
2. r[grammar.type.optional] Optionality applies to the complete reference access type and may be nested.
3. r[grammar.type.optional.function] In `fn() -> T?`, `?` belongs to the innermost result type; an optional function type must be grouped, as in `(fn() -> T)?`.
4. r[grammar.type.group] Parentheses group types; unlike a one-element tuple type, grouping has no trailing comma.
5. r[grammar.type.dyn.reference-values] A `dyn_type` writes `dyn` and a trait name with its arguments and bindings, as in the referent of `&dyn Supplier[Item = i32]`. A bare descriptor is rejected as a value type.
6. r[grammar.type.dyn.mut] A reference's `mut` precedes `dyn`, as in `&mut dyn Counter`, so `dyn mut Counter` is an error. Error: `syntax-error`.
7. r[grammar.type.dyn.optional.reference-values] `?` applies to the whole trait value reference: `*dyn Display?` is an optional reference.
8. r[grammar.type.row-owner] Inside a type, a requirement clause following nested function types likewise belongs to the innermost ungrouped function type. That holds in a parameter type, a field type, and a type argument.
9. r[grammar.type.row-owner.grouped] Parentheses select an outer owner.
10. r[grammar.type.ref] `&T` and `&mut T` write local reference types. [Reference Types](13-values-and-references.md#reference-types) states their syntax rules.
11. r[grammar.type.counted-ref] `*T` and `*mut T` write counted reference types, with the same syntax rules. A `*` in a type is never multiplication or a dereference.

```hd complete
fn readers() -> (fn() -> i32)?:
    .None   # the group makes the function itself optional
```

### Tuple Rest Types

A `rest_type` is a type followed by `...`. It may end a tuple type or a
function type's parameter list:

```text complete lang/grammar/types/tuple-rest-syntax.hd
fn total(pair: (i32, List[i32]...), callback: fn(i32, List[i32]...) -> i32) -> i32:
    callback(pair...)

fn only(values: (List[i32]...,)) -> usize: values._0.len()
```

1. r[grammar.type.rest] A [rest element](04-type-system.md#rest-elements) may be the last element of a tuple type or of a function type's parameter list. Alone in a tuple type, it keeps the one-element trailing comma, as in `(List[i32]...,)`.
2. r[grammar.type.rest.elsewhere] `...` anywhere else in a type is an error. This covers `values: i32...`, `List[i32...]`, `(List[i32]...)`, and a rest element before another element. Error: `syntax-error`.

```text mixed lang/grammar/types/tuple-rest-not-last.hd|lang/grammar/types/vararg-ellipsis-after-type.hd
fn early(values: (List[i32]..., i32)) -> i32: 0  # error: syntax-error
fn sum(values: i32...) -> i32: 0                 # error: syntax-error
```

### Header Requirement Clauses

A header owns the requirement clause at its end, so a function-typed result
with its own row is parenthesized:

```text fragment lang/grammar/types/declaration-owns-requirement-clause.hd
fn make() -> fn() -> i32 $ Console + Log:            # make requires both keys
    _ := $.use(Console, Log)
    fn() -> i32: 1

fn wrap() -> (fn() -> i32 $ Log + Trace) $ Console:  # the result requires both
    _ := $.use(Console)
    fn() -> i32 $ Log + Trace:
        _ := $.use(Log, Trace)
        2
```

1. r[grammar.type.header.owner] A declaration or closure header owns the requirement clause directly before its `:`.
2. r[grammar.type.header.trait-method] A bodyless trait method owns the clause directly before its line end.
3. r[grammar.type.header.result] Its result is a `result_type`, whose function types, however nested, carry no requirement clause, so the clause cannot attach to the result.
4. r[grammar.type.header.parenthesized-result] A function-typed result with its own row is parenthesized.
5. r[grammar.type.header.applies] The rule applies to named functions, methods, trait methods, and closures: in `fn() -> fn() -> i32 $ Console:`, the closure requires `Console`.
6. r[grammar.type.header.two-clauses] Writing `fn() -> i32 $ Log $ Console` as a declaration result is an error. Error: `syntax-error`.

```text mixed lang/grammar/types/unparenthesized-result-row.hd
trait Log

fn make() -> fn() -> i32 $ Log $ Console:  # error: syntax-error
    fn() -> i32 $ Log: 1
```

See also: [Requirements and Suspension](11-requirements-and-suspension.md).

## Use Declarations

A use declaration imports a path or a group of names:

```ebnf
use_decl = "use", use_path, [ "as", identifier ], NEWLINE
         | [ "pub" ], "use", use_path, ".", use_group, NEWLINE
         ;

use_path = use_root, { ".", identifier } ;
use_root = "pkg"
         | "std"
         | "dep", ".", identifier
         | "self"
         | "super", { ".", "super" }
         ;

use_group = "{", use_item, { ",", use_item }, [ "," ], "}" ;
use_item = identifier, [ "as", identifier ] ;
```

1. r[grammar.use.no-import-export] `import` and `export` are not declaration keywords.
2. r[grammar.use.contextual-words] `pkg`, `std`, `dep`, and `super` are contextual use-root words, and `as` is contextual before an alias.
3. r[grammar.use.needs-root] `use` begins a use declaration only when a use root follows it. Error: `syntax-error`.
4. r[grammar.use.self-root] The reserved word `self` also acts as a relative use root.

See also: [Keywords And Reserved Words](01-lexical-structure.md#keywords-and-reserved-words).

## Expressions

The expression grammar is ordered from lowest to highest precedence.

```ebnf
expression = binding_expression ;

binding_expression = identifier, ":=", binding_expression
                   | conditional_expression
                   ;

conditional_expression = if_expression
                       | for_expression
                       | while_expression
                       | match_expression
                       | closure_expression
                       | context_scope
                       | range_expression
                       ;

suite_expression = statement_if_expression
                 | statement_for_expression
                 | statement_while_expression
                 | statement_match_expression
                 | closure_expression
                 | context_scope
                 ;

closed_expression = identifier, ":=", closed_expression
                  | range_expression
                  ;

inline_expression = identifier, ":=", inline_expression
                  | inline_suite_expression
                  | range_expression
                  ;

continued_expression = identifier, ":=", continued_expression
                     | continued_conditional_expression
                     ;

continued_conditional_expression = indented_suite_expression
                                 | range_expression
                                 ;

indented_suite_expression = indented_if_expression
                          | indented_for_expression
                          | indented_while_expression
                          | match_expression
                          | "$", ".", "with", "(", context_entries, ")",
                            ":", indented_suite_body
                          ;

inline_suite_expression = inline_for_expression
                        | inline_while_expression
                        | inline_closure_expression
                        | inline_context_scope
                        ;

range_expression = logical_or_expression,
                   [ "..", [ logical_or_expression ]
                   | "..=", logical_or_expression ]
                 | "..", [ logical_or_expression ]
                 | "..=", logical_or_expression
                 ;

logical_or_expression = logical_and_expression,
                        { "||", logical_and_expression } ;
logical_and_expression = comparison_expression,
                         { "&&", comparison_expression } ;

comparison_expression = pipe_expression,
                        [ comparison_operator, pipe_expression ] ;
comparison_operator = "==" | "!=" | "<" | "<=" | ">" | ">=" | "is" ;

pipe_expression = bitwise_or_expression,
                  { "|>", bitwise_or_expression } ;

bitwise_or_expression = bitwise_xor_expression,
                        { "|", bitwise_xor_expression } ;
bitwise_xor_expression = bitwise_and_expression,
                         { "^", bitwise_and_expression } ;
bitwise_and_expression = shift_expression,
                         { "&", shift_expression } ;
shift_expression = additive_expression,
                   { ( "<<" | ">>" ), additive_expression } ;
additive_expression = multiplicative_expression,
                      { ( "+" | "-" ), multiplicative_expression } ;
multiplicative_expression = unary_expression,
                            { ( "*" | "/" | "%" ), unary_expression } ;

unary_expression = prefix_expression
                 | power_expression
                 ;
prefix_expression = ( "+" | "-" | "~" | "!" ), unary_expression
                  | "&", [ "mut" ], unary_expression
                  ;
power_expression = ( postfix_expression | dereference_expression ),
                   [ "**", unary_expression ] ;
dereference_expression = "*", ( dereference_expression
                              | postfix_expression
                              | prefix_expression ) ;

postfix_expression = primary_expression, { postfix_suffix } ;
postfix_suffix = ".", identifier, [ "::", function_type_arguments ]
               | "[", expression, "]"
               | argument_clause
               | suspension_call_suffix
               | "?"
               ;
suspension_call_suffix = "!", [ "::", function_type_arguments ],
                         argument_clause ;
```

### Precedence And Associativity

1. r[grammar.expr.binding] `:=` is right-associative and has the lowest precedence.
2. r[grammar.expr.no-comparison-chain] Comparisons do not chain, so `a < b < c` is an error. Error: `comparison-chaining`.
3. r[grammar.expr.power] Exponentiation is right-associative.
4. r[grammar.expr.power.unary] The right operand of `**` may therefore begin with a unary operator.
5. r[grammar.expr.pipe] `|>` is left-associative and binds more tightly than comparison and more loosely than `|`.
6. r[grammar.expr.pipe.step] Each pipe step is a `bitwise_or_expression`, so a step with a comparison, `&&`, `||`, or a control-flow expression needs parentheses.
7. r[grammar.expr.prefix-operand] At the start of an operand, `&` or `&mut` is a prefix operator of `unary_expression`. A leading `*` starts a `dereference_expression`, which `**` takes whole as its base. [Reference Expressions](13-values-and-references.md#reference-expressions) states their rules.

```text mixed lang/grammar/expressions/chained-comparison.hd
inside := 0 < value < 10  # error: comparison-chaining
```

### Range Syntax

A range expression joins two bounds with `..` or `..=`. A `..` may leave
out either bound or both, and a `..=` may leave out its start:

```text complete lang/grammar/expressions/range-expressions.hd
fn parts(n: usize) -> usize:
    let total = 0
    for i in 0..n + 1:
        total = total + i
    from := 1..
    upto := ..2
    closed := 0..=1
    closed_upto := ..=1
    every := ..
    total
```

1. r[grammar.expr.range.precedence] `..` and `..=` bind more loosely than `||` and more tightly than control-flow expressions and `:=`, as in Rust. So `0..n + 1` is `0..(n + 1)`.
2. r[grammar.expr.range.non-assoc] A range expression is non-associative: a range bound is never itself an unparenthesized range, so `a..b..c` is an error. Error: `syntax-error`.
3. r[grammar.expr.range.open-end] After `..`, an end bound is present exactly when the next token can begin an operand. So `text[1..]`, `for i in 0..:`, and `f(1.., x)` have no end bound.
4. r[grammar.expr.range.open-start] A `..` at the start of an operand begins a range with no start bound, as in `text[..2]`.
5. r[grammar.expr.range.full] A `..` with neither bound, as in `text[..]`, is a range expression, the full range.
6. r[grammar.expr.range.inclusive-to] An operand starting with `..=` denotes a range with no start bound and an inclusive end, as in `text[..=2]`.
7. r[grammar.expr.range.inclusive-needs-end] A `..=` must have an end bound. A `..=` with no end bound, as in `1..=` or a bare `..=`, is an error. Error: `syntax-error`.
8. r[grammar.expr.range.pipe-step] A pipe step is a `bitwise_or_expression`, so a range in a pipe step needs parentheses.

```text mixed lang/grammar/expressions/range-chained.hd|lang/grammar/expressions/range-inclusive-no-end.hd
fn invalid() -> void:
    a := 0..1..2       # error: syntax-error
    b := 1..=          # error: syntax-error
```

> **Why.** A range sits below `||`, as in Rust, so arithmetic and
> comparisons in a bound need no parentheses. Leaving out a bound always
> means "from the start" or "to the end". So `text[1..]` reads the same in
> any position, and `text[..]` is the whole string.

### Multi-Name Bindings

A binding expression binds one name, so a list or a tuple may hold one
as its last element:

```text complete lang/grammar/expressions/list-item-binding-expression.hd
fn pair() -> (i32, i32): (1, 2)

fn items(a: (i32, i32)) -> List[(i32, i32)]:
    [a, b := pair()]
```

1. r[grammar.expr.multi-binding.element] A list item or a tuple element may be a binding expression. So `[a, b := value]` and `(a, b := value)` each hold `a` and the binding `b := value`, as `[a, (b := value)]` does.
2. r[grammar.expr.multi-binding.let-only] A name list before `:=` inside an expression, as in `((a, b) := value)` or `[(a, b) := value]`, is an error. Its fix-it writes `let (a, b) = value` as a statement before the expression. Error: `syntax-error`.

```text mixed lang/grammar/expressions/multi-binding-in-list.hd|lang/grammar/expressions/multi-binding-nested.hd
fn pair() -> (i32, i32): (1, 2)

wrapped := [(a, b) := pair()]  # error: syntax-error
whole := ((low, high) := pair())  # error: syntax-error
```

> **Why.** Destructuring is a `let` statement, on its own line. Python's
> `:=` also takes one name, and Go's `:=` is a statement. The single-name
> binding, as in `if (n := f()) > 0:`, stays an expression.

### Bang And Dot Tokens

1. r[grammar.expr.bang-suffix] `!(` or `!::[` after a completed operand begins a suspension call suffix at ordinary call precedence.
2. r[grammar.expr.prefix-not] A `!` at the start of an operand is the prefix logical-not operator of `unary_expression`, so `!fetch!(id)` negates a suspending call's result.
3. r[grammar.expr.not-equal] `!=` is a single token by longest match: `f!=g` is the comparison `f != g`.
4. r[grammar.expr.member-identifier] A member suffix takes an identifier after `.`, so the tuple selection `t._0._1` is two member suffixes.
5. r[grammar.expr.no-numeric-member] An integer or floating-point literal after `.` forms no suffix, so `t.0` and `t.0.1` are errors. Error: `syntax-error`.

```text mixed lang/grammar/expressions/numeric-member-access.hd|lang/grammar/expressions/numeric-member-access-float.hd
first := pair.0       # error: syntax-error
second := nested.0.1  # error: syntax-error
```

### Type Arguments In Expressions

In an expression, an explicit type-argument list follows `::`, the
**type-argument marker**. A type keeps its plain brackets:

```text complete lang/grammar/expressions/expression-type-arguments.hd
struct Box[T]:
    value: T

fn first[T < Copy](items: List[T]) -> T: items[0]

fn demo(names: List[string]) -> Box[string]:
    head := first::[string](names)
    Box::[string] { value: head }
```

1. r[grammar.expr.type-arguments.marker] In an expression, an explicit type-argument list follows `::`: a generic function takes `first::[string](names)`, a method `parser.parse::[User](text)`, and a reference `Json::decode::[User]`.
2. r[grammar.expr.type-arguments.type-name] A type name in an expression also takes its type arguments after `::`. This holds in a data expression such as `Box::[i32] { value: 1 }` and in a qualified call such as `Add::[i32]::add(price, 5)`.
3. r[grammar.expr.type-arguments.in-types] In a type, type arguments follow the name directly, as in `List[i32]`, with no `::`.
4. r[grammar.expr.index-only] `[` directly after a completed operand always begins an indexing suffix, never type arguments, so `handlers[i](event)` indexes `handlers` and calls the element.
5. r[grammar.expr.type-arguments.unmarked] A data expression or qualified call whose type name takes brackets without `::`, as in `Box[i32] { value: 1 }` or `Add[i32]::add(price, 5)`, is an error. Error: `syntax-error`.

```text mixed lang/grammar/expressions/type-name-brackets-without-marker.hd
struct Box[T]:
    value: T

fn boxed() -> Box[i32]:
    Box[i32] { value: 1 }  # error: syntax-error
```

> **Why.** Each form has one reading that a parser can see. Brackets after
> an expression always index, and `::[` always gives type arguments. So
> neither a reader nor a tool needs name resolution to tell them apart.
> Rust marks expression type arguments the same way, as in
> `parse::<i32>()`.

### Method Type Arguments

1. r[grammar.expr.method-type-arguments.valid] An explicit method type-argument list is valid only when the selected member is generic and the expression proceeds to an ordinary call.
2. r[grammar.expr.method-type-arguments.bang] A bang call writes the `!` on the name and the list after it, as the declaration `fn fetch![T](...)` does. The calls are `fetch!::[User](key)`, `parser.load!::[User](text)`, and `Store::load!::[User](key)`.

```text mixed lang/grammar/expressions/qualified-bang-call-type-arguments-before-bang.hd
struct Identity: pass

impl Identity:
    fn echo![Value](value: Value) -> Value:
        value

fn run!() -> i32:
    Identity::echo::[i32]!(42)  # error: syntax-error
```

### Primary Expressions

```ebnf
primary_expression = literal
                   | "self"
                   | string_expression
                   | generic_function_reference
                   | qualified_name
                   | contextual_variant_expression
                   | trait_qualified_call
                   | method_reference
                   | context_use
                   | context_create
                   | tuple_or_group_expression
                   | list_expression
                   | map_expression
                   | data_expression
                   | pipe_placeholder
                   | "pass"
                   ;

pipe_placeholder = "_" ;

generic_function_reference = qualified_name, "::", function_type_arguments ;
function_type_arguments = "[", function_type_argument,
                          { ",", function_type_argument }, [ "," ], "]" ;
function_type_argument = type_argument | "_" ;
contextual_variant_expression = ".", identifier ;
trait_qualified_call = expression_trait_type, "::", identifier,
                       ( [ "::", function_type_arguments ], argument_clause
                       | suspension_call_suffix ) ;

method_reference = expression_trait_type, "::", identifier,
                   [ "::", function_type_arguments ] ;

expression_trait_type = qualified_name, [ "::", type_arguments ] ;
expression_named_type = qualified_name, [ "::", bound_type_arguments ] ;

literal = boolean_literal
        | suffixed_literal
        | float_literal
        | integer_literal
        | char_literal
        ;

string_expression = interpreted_string_expression
                  | interpreted_multiline_string_expression
                  | prefixed_string_expression
                  ;

interpreted_string_expression = '"', { string_segment }, '"' ;
interpreted_multiline_string_expression = '"""',
                                          { multiline_string_segment },
                                          '"""' ;
string_segment = string_text
               | escape_sequence
               | dollar_text
               | "$", identifier
               | "$", "self"
               | "${", expression, "}"
               ;
multiline_string_segment = multiline_string_text
                         | escape_sequence
                         | dollar_text
                         | "$", identifier
                         | "$", "self"
                         | "${", expression, "}"
                         ;
prefixed_string_expression = string_prefix, '"',
                             { prefixed_string_segment }, '"'
                           | string_prefix, '"""',
                             { prefixed_multiline_segment }, '"""' ;
prefixed_string_segment = prefixed_string_character
                        | "$", identifier
                        | "$", "self"
                        | "${", expression, "}"
                        ;
prefixed_multiline_segment = prefixed_multiline_character
                           | "$", identifier
                           | "$", "self"
                           | "${", expression, "}"
                           ;

tuple_or_group_expression = "(", ")"
                          | "(", expression, ")"
                          | "(", tuple_element, ",", [ tuple_elements ], ")"
                          | "(", tuple_spread, ",", ")"
                          ;
tuple_elements = tuple_element, { ",", tuple_element },
                 [ ",", tuple_spread ], [ "," ]
               | tuple_spread, [ "," ]
               ;
tuple_element = expression ;
tuple_spread = continued_expression, "..." ;

list_expression = "[", [ list_items ], "]"
                | list_comprehension
                ;
list_items = list_item, { ",", list_item }, [ "," ] ;
list_item = expression
          | continued_expression, "..."
          ;

map_expression = "{", [ map_items ], "}"
               | map_comprehension
               ;
map_items = map_item, { ",", map_item }, [ "," ] ;
map_item = continued_expression, ":", expression ;

data_expression = expression_named_type, "{", [ data_items ], "}" ;
data_items = [ "...", expression, "," ],
             data_field_item, { ",", data_field_item }, [ "," ]
             | "...", expression, [ "," ]
             ;
data_field_item = identifier, ":", expression
                | identifier
                ;
```

#### Pipe Placeholder

1. r[grammar.primary.pipe-placeholder] `_` in expression position is the pipe placeholder.
2. r[grammar.primary.pipe-placeholder.semantic] The grammar accepts it as any primary expression; [Pipe Expressions](05-expressions.md#pipe-expressions) limits it to pipe steps.

```hd complete
fn wrap(text: string, mark: string) -> string:
    "$mark$text$mark"

fn demo(text: string) -> string:
    text |> wrap(_, "*")   # _ marks where the piped value goes
```

#### Copies In Data Expressions

1. r[grammar.primary.update-spread] A prefix `...` in a data expression begins a copy-update spread, which copies the named members of its operand.

```hd complete
struct Point:
    x: i32
    y: i32

fn move_right(p: Point) -> Point:
    Point { ...p, x: p.x + 1 }
```

See also: [Data Embedding](08-data-and-enums.md#data-embedding).

#### Field Shorthand In Data Expressions

1. r[grammar.primary.field-shorthand] A `data_field_item` that is a bare `identifier` is **field shorthand**: `x` means `x: x`, as in `Point { x, y }`.
2. r[grammar.primary.field-shorthand.mixed] Shorthand and labeled items may be mixed in one data expression, as in `Point { x, y: 0 }`, and may follow a copy-update spread.

```text complete lang/data/construction-and-access/data-field-shorthand.hd
struct Point:
    x: i32
    y: i32

fn build(x: i32, y: i32) -> Point:
    Point { x, y }
```

> **Why.** It mirrors the bare `field` of a
> [data pattern](#patterns), so building and destructuring a value read alike.

See also: [Data Literals](08-data-and-enums.md#data-literals).

#### Reflection

1. r[grammar.primary.no-reflection-syntax] Declaration reflection has no dedicated syntax.

```hd complete
@derive(Debug)
struct Point:
    x: i32

fn label(p: Point) -> string:
    debug(p)   # "Point { x: 1 }": the name reaches text through a derivation
```

#### Suffixed Literals

1. r[grammar.primary.literal-call] A `suffixed_literal` token and a `prefixed_string_expression` are primary expressions, each standing for a call as [Literal Suffixes](05-expressions.md#literal-suffixes) specifies.
2. r[grammar.pattern.no-literal-call] `literal_pattern` admits neither a suffixed literal nor a prefixed string, so `5s` or `r"a"` in a pattern is an error. Error: `syntax-error`.

```text mixed lang/grammar/expressions/suffixed-literal-pattern.hd
fn describe(count: i32) -> string:
    match count:
        5px => "five"  # error: syntax-error
        _ => "other"
```

See also: [Literal Suffixes](01-lexical-structure.md#literal-suffixes).

#### Prefixed Strings

The rules of [Suffixed Literals](#suffixed-literals) cover a prefixed
string too:

```text mixed lang/grammar/expressions/prefixed-string-pattern.hd
fn describe(text: string) -> string:
    match text:
        r"a" => "letter"  # error: syntax-error
        _ => "other"
```

1. r[grammar.primary.prefix-after-dot] A prefixed string directly after `.` is an error. This holds whether a module path stands before the dot, as in `text.r"item"`, or a value, as in `value.tag"item"`. Error: `qualified-string-prefix`.

```text mixed lang/grammar/expressions/qualified-string-prefix.hd|lang/grammar/expressions/qualified-string-prefix-value.hd
use std.text

fn label() -> string:
    text.r"item"  # error: qualified-string-prefix

fn quote(value: string) -> string:
    value.tag"item"  # error: qualified-string-prefix
```

> **Note.** The `qualified-string-prefix` message says that only a bare
> name in scope can be a string prefix, and suggests importing it. For
> `text.r"\d+"` it reads: "only a bare name in scope can be a string
> prefix; write `use std.text.r`, then `r"..."`".

> **Why.** A bare prefix keeps one rule for every name a literal calls,
> and `use` already names where it comes from. A path before a prefix
> would need its own resolution, beside module paths, methods, and
> fields.

See also: [Prefixed Strings](01-lexical-structure.md#prefixed-strings).

#### Forms Resolved By Name

1. r[grammar.primary.resolution] Name resolution distinguishes a data expression from a map expression and an enum variant selection from ordinary field access.
2. r[grammar.primary.function-type-argument] Each function type argument is a type or the inference placeholder `_`.
3. r[grammar.primary.placeholder] Inside a body, the placeholder may also appear as a type argument at any depth within two contexts. These are `let` annotations (`let names: List[_] = ...`) and function type arguments (`collect::[Map[_, _]]()`). Anywhere else it is a syntax error ([`types.generic.placeholder.local`](04-type-system.md#r-types.generic.placeholder.local)).
4. r[grammar.primary.qualified-type-arguments] In a qualified call such as `Type::name::[T](...)`, `Trait::name::[T](...)`, or `Type::name!::[T](...)`, type arguments of the qualifying type or trait stay before the member's `::`. One example is `Add::[Money]::add`.
5. r[grammar.primary.member-type-arguments] Method-level type arguments follow the member name, as in the dot call `parser.parse::[User](text)`.
6. r[grammar.primary.member-type-arguments.rules] That list is valid only when the selected member is generic, and it follows the explicit-list rules of [Generic Functions](07-functions.md#generic-functions).

```hd complete
struct Point:
    x: i32
    y: i32

fn demo() -> i32:
    p := Point { x: 1, y: 2 }   # a data expression: Point names a struct type
    m := {"x": +1}              # a map expression
    p.x + m.get(&"x").copied().unwrap_or(+0)
```

#### Prefix And Suffix `...`

1. r[grammar.primary.list-spread] A list element ending in `...` is a spread that expands a list's elements in place.
2. r[grammar.primary.ellipsis-positions] The two positions of `...` never overlap.
3. r[grammar.primary.prefix-copy] A prefix `...` always copies: its one position is the copy-update spread of a data expression.
4. r[grammar.primary.suffix-spreads] A suffix `...` always spreads: it expands the elements or entries of its operand in arguments, list elements, and provider-context entries, as in `$.with(ctx...)`.
5. r[grammar.primary.tuple-spread] The last element of a tuple expression may also be a suffix spread, as in `(1, 2, [3, 4]...)`. A spread alone keeps the one-element trailing comma, `(xs...,)`, so `(xs...)` and a spread before another element are errors. Error: `syntax-error`.
6. r[grammar.primary.prefix-elsewhere] A prefix `...` anywhere else, including before a provider-context entry, is an error. Error: `syntax-error`.

```text mixed lang/requirements/provider-scopes/prefix-context-spread-in-context.hd
trait Tag:
    fn name(&self) -> string

fn widen(base: $.Context[$ Tag]) -> $.Context[$ Tag]:
    $.context(...base)  # error: syntax-error
```

See also: [List And Map Expressions](05-expressions.md#list-and-map-expressions).

#### Member References

1. r[grammar.primary.method-reference] A `::` member without an argument clause, such as `User::domain`, `Json::decode::[User]`, or `user::domain`, is a `method_reference`.
2. r[grammar.primary.method-reference.meaning] [Method References](07-functions.md#method-references) gives its meaning; with an argument clause, the same form is a call.
3. r[grammar.primary.method-reference.no-bang] A reference with type arguments directly followed by `!(` is not a bang call of that reference. So `Identity::echo::[i32]!(42)` is an error, and the call is `Identity::echo!::[i32](42)`. Error: `syntax-error`.

```hd complete
struct User:
    domain: string

impl User:
    fn label(self) -> string: self.domain

fn demo(user: User) -> string:
    f := user::label
    f()
```

### Calls And Arguments

```ebnf
argument_clause = "(", [ argument_list ], ")" ;
argument_list = positional_argument, { ",", positional_argument },
                [ ",", named_argument, { ",", named_argument } ], [ "," ]
              | named_argument, { ",", named_argument }, [ "," ]
              ;

positional_argument = expression
                    | continued_expression, "..."
                    ;
named_argument = identifier, "=", expression ;
```

1. r[grammar.call.positional-first] Positional arguments, including positional spreads, must precede named arguments. Error: `argument-order`.

```text mixed lang/grammar/expressions/positional-after-named.hd
resize(width=640, 480)  # error: argument-order
```

See also: [Positional Spreads](05-expressions.md#positional-spreads), for what a spread fills.

#### Trailing Blocks

A call whose final parameter is a zero-argument function may use an indented
trailing block. The call may stand as a complete statement, or as the complete
right-hand side of `:=`, `let ... =`, `=`, `_ :=`, `return`, or `break`:

```ebnf
trailing_block_call = postfix_expression, ":", indented_suite_body ;
indented_suite_body = NEWLINE, INDENT, statement, { statement }, DEDENT ;
```

1. r[grammar.call.trailing-block] A call whose final parameter is a zero-argument function may use an indented trailing block. The call may stand as a complete statement, or as the complete right-hand side of `:=`, `let ... =`, `=`, `_ :=`, `return`, or `break`.
2. r[grammar.call.trailing-block.no-arguments] When there are no ordinary arguments, the call omits `()`, as in `transaction:`.
3. r[grammar.call.trailing-block.accepted] This production is accepted only at delimiter depth zero when the call is the complete statement or one of those complete right-hand sides.
4. r[grammar.call.trailing-block.eligible] It is also accepted only when name and type resolution identify a callable with an eligible final parameter. A trailing block on any other call is an error. Error: `trailing-block-ineligible`.
5. r[grammar.call.trailing-block.next-line] Its body must begin on the next logical line. A body on the same line is an error. Error: `syntax-error`.
6. r[grammar.call.trailing-block.not-header] It is not accepted in an `if`, `while`, `for`, or `match` header or inside brackets. A trailing block there is an error. Error: `trailing-block-position`.

```text mixed lang/grammar/expressions/trailing-block-in-brackets.hd
fn run(callback: fn() -> i32) -> i32: callback()

values := [run:  # error: trailing-block-position
    1]
```

The next-line rule also rules out a trailing block call as a same-line
suite body. Written on the call's line, the body breaks the next-line rule.
Written on the next line, it is an indented suite, which a same-line suite
never holds ([`grammar.inline.no-comma`](#r-grammar.inline.no-comma)):

```text mixed lang/grammar/expressions/trailing-block-same-line-body.hd
fn trailing(body: fn() -> void) -> void: body()

fn close_all(close: bool) -> void:
    if close: trailing(): pass  # error: syntax-error
```

```text mixed lang/grammar/expressions/trailing-block-in-same-line-suite.hd
fn trailing(body: fn() -> void) -> void: body()

fn close_all(close: bool) -> void:
    if close: trailing:  # error: syntax-error
        pass
```

The valid forms indent the `if` body, or pass the closure as an argument:

```text complete lang/grammar/expressions/trailing-block-under-if.hd
fn trailing(body: fn() -> void) -> void: body()

fn close_all(close: bool) -> void:
    if close:
        trailing:
            pass
    if close: trailing(fn(): pass)
```

### Closures

```ebnf
closure_expression = closure_header, suite_body ;
inline_closure_expression = closure_header, inline_suite_body ;
closure_header = "fn", [ "!" ], closure_parameter_clause,
                 [ "->", result_type ], [ requirement_clause ], ":" ;

closure_parameter_clause = "(", [ closure_parameter_list ], ")" ;
closure_parameter_list = closure_parameter,
                         { ",", closure_parameter }, [ "," ] ;
closure_parameter = ( [ "mut" ], identifier | pattern ), [ ":", type ] ;
```

1. r[grammar.closure.parameter-types] Omitted closure parameter types require an expected function type.
2. r[grammar.closure.annotations] A standalone or otherwise ambiguous closure must provide enough annotations to determine its complete function type.
3. r[grammar.closure.param-mut] A closure parameter may begin with `mut`, as a function parameter may.
4. r[grammar.closure.param-pattern] A closure parameter may be a [pattern](#patterns) in place of a name, as a `for` loop's is. So `fn((a, b)): a + b` takes one tuple, and `fn(_): 0` ignores its argument. Inside the pattern, `mut` is an error by [`grammar.pattern.mut-let-only`](#r-grammar.pattern.mut-let-only).

See also: [Closure Annotations](07-functions.md#closure-annotations), which says when a closure may infer its result type.

## Control-Flow Expressions

```ebnf
condition = continued_expression
          | "let", pattern, "=", continued_expression
          ;
closed_condition = closed_expression
                 | "let", pattern, "=", closed_expression
                 ;

if_expression = "if", condition, ":", suite_body,
                { "else", "if", condition, ":", suite_body },
                [ "else", ":", suite_body ]
                ;

for_expression = "for", pattern, "in", continued_expression, ":",
                 suite_body, [ "else", ":", suite_body ]
                 ;

while_expression = "while", condition, ":", suite_body,
                   [ "else", ":", suite_body ]
                   ;

indented_if_expression = "if", condition, ":", indented_suite_body
                       | "if", condition, ":", suite_body,
                         { "else", "if", condition, ":",
                           suite_body },
                         "else", [ "if", condition ], ":",
                         indented_suite_body
                       ;

indented_for_expression = "for", pattern, "in", continued_expression,
                          ":", ( indented_suite_body
                               | suite_body, "else", ":",
                                 indented_suite_body )
                          ;

indented_while_expression = "while", condition, ":",
                            ( indented_suite_body
                            | suite_body, "else", ":", indented_suite_body )
                            ;

inline_for_expression = "for", pattern, "in", closed_expression, ":",
                        inline_suite_body, [ "else", ":", inline_suite_body ]
                        ;

inline_while_expression = "while", closed_condition, ":", inline_suite_body,
                          [ "else", ":", inline_suite_body ]
                          ;

match_expression = "match", continued_expression, ":", NEWLINE, INDENT,
                   match_arm, { match_arm }, DEDENT
                   ;

statement_if_expression = "if", closed_condition, ":", suite_body,
                          { "else", "if", closed_condition, ":",
                            suite_body },
                          [ "else", ":", suite_body ]
                          ;

statement_for_expression = "for", pattern, "in", closed_expression,
                           ":", suite_body, [ "else", ":", suite_body ]
                           ;

statement_while_expression = "while", closed_condition, ":", suite_body,
                             [ "else", ":", suite_body ]
                             ;

statement_match_expression = "match", closed_expression, ":", NEWLINE,
                             INDENT, match_arm, { match_arm }, DEDENT
                             ;

match_arm = pattern, [ "if", closed_expression ], "=>", arm_body ;
arm_body = suite_expression
         | simple_statement, NEWLINE
         | NEWLINE, INDENT, statement, { statement }, DEDENT
         ;
```

1. r[grammar.flow.for-in-brackets] A `for` loop is an expression, so it may also appear inside brackets, as in `[for x in xs: body]` or `(for (k, v) in m: body)`.
2. r[grammar.flow.if-else] An `if` used where a value is required must have an `else`; statement-position `if` may omit it.
3. r[grammar.flow.semantic] The `if` and loop rules above are semantic rules, not separate grammar productions.
4. r[grammar.flow.for-pattern] A `for` loop or a comprehension `for` clause takes a pattern before `in`, as `let` does. So `for (key, value) in entries` uses a tuple pattern, and `for Point { x, y } in points` a data pattern.
5. r[grammar.flow.let-condition] `if`, `else if` and `while` take `let`, a pattern, `=` and an expression in place of a condition, as the `condition` production states. The pattern is a `let` pattern, so `mut` may precede a name in it. It takes no type annotation.
6. r[grammar.flow.let-condition.alone] The expression runs to the `:`, so `if let p = a && b:` matches the value of `a && b`. Any other place for `let` in a condition is an error, as in `if ok && let .Some(v) = f():`. Error: `syntax-error`.
7. r[grammar.flow.for-list.bare] A bare list, as in `for key, value in entries`, is an error whose fix-it adds the parentheses. Error: `syntax-error`.

```text mixed lang/grammar/control-flow-expressions/for-bare-name-list.hd|lang/grammar/control-flow-expressions/for-tuple-binding-else.hd
fn names(scores: Map[string, i32]) -> List[string]:
    for (name, score) in scores:  # valid
        pass
    for name, score in scores:  # error: syntax-error
        pass
    [for (name, score) in scores => name]
```

> **Why.** A `for` loop and a `let` take the same patterns, so one shape
> reads the same in both. The commas of a pattern stand inside brackets,
> so a same-line suite may hold the loop.

```text error-fragment lang/grammar/control-flow-expressions/let-condition-after-and.hd
fn read(ready: bool, next: i32?) -> i32:
    if ready && let .Some(n) = next:  # error: syntax-error
        return n
    0
```

> **Why.** One pattern and one value make one test, whose end is the `:`.
> Nest a second `if`, or match a tuple, to test more.

See also: [Let Statements](#let-statements),
[Let Conditions](06-control-flow.md#let-conditions) for what one means,
[For Loops](06-control-flow.md#for-loops) for which patterns a loop accepts, and
[Loop Values](06-control-flow.md#loop-values) for a loop's type.

## Patterns

```ebnf
pattern = "_"
        | literal_pattern
        | binding_pattern_atom
        | variant_pattern
        | data_pattern
        | tuple_pattern
        | unit_pattern
        | range_pattern
        ;

literal_pattern = boolean_literal
                | [ "-" ], ( integer_literal | float_literal )
                | string_literal
                | char_literal
                ;

binding_pattern_atom = [ "mut" ], identifier ;

variant_pattern = qualified_variant_name, [ pattern_argument_clause ]
                | ".", identifier, [ pattern_argument_clause ]
                | identifier, pattern_argument_clause
                ;
qualified_variant_name = identifier, ".", identifier,
                         { ".", identifier } ;
pattern_argument_clause = "(", [ pattern_argument_list ], ")" ;
pattern_argument_list = positional_pattern,
                        { ",", positional_pattern },
                        [ ",", named_pattern, { ",", named_pattern } ], [ "," ]
                      | named_pattern, { ",", named_pattern }, [ "," ]
                      ;
positional_pattern = pattern ;
named_pattern = identifier, "=", pattern ;

data_pattern = qualified_name, "{", [ data_pattern_fields ], "}" ;
data_pattern_fields = data_pattern_field,
                      { ",", data_pattern_field }, [ "," ] ;
data_pattern_field = [ "mut" ], identifier
                   | identifier, ":", pattern
                   ;

tuple_pattern = "(", pattern, ",", [ tuple_pattern_elements ], ")"
              | "(", spread_pattern, ",", ")"
              ;
tuple_pattern_elements = pattern, { ",", pattern },
                         [ ",", spread_pattern ], [ "," ]
                       | spread_pattern, [ "," ]
                       ;
spread_pattern = ( "_" | binding_pattern_atom ), "..." ;

unit_pattern = "(", ")" ;

range_pattern = range_pattern_bound, ( "..=" | ".." ), range_pattern_bound
              | range_pattern_bound, ".."
              | ( "..=" | ".." ), range_pattern_bound
              ;
range_pattern_bound = [ "-" ], integer_literal ;
```

1. r[grammar.pattern.variant] Variant patterns may use a qualified enum variant name or `.Variant` when the matched value's type supplies one enum.
2. r[grammar.pattern.bare-variant] The unqualified `identifier, pattern_argument_clause` form parses so that a checker can report it as an error. Error: `bare-variant-pattern`.
3. r[grammar.pattern.positional-names] Positional binding names need not match payload field names.
4. r[grammar.pattern.named] In a payload list, only `field=pattern` is a named pattern.
5. r[grammar.pattern.named-last] No positional pattern may follow a named pattern. Error: `pattern-order`.
6. r[grammar.pattern.mut-let-only] `mut` may precede a binding name only in a `let` pattern. In a `match` arm's pattern, as in `.Some(mut user) => ...`, it is an error. Error: `syntax-error`.
7. r[grammar.pattern.data-field] In a data pattern, bare `field` binds that field's value to a new name of the same spelling.
8. r[grammar.pattern.data-field.nested] `field: pattern` matches the field against a nested pattern, and `field: name` binds it to `name`.
9. r[grammar.pattern.data-unlisted] Unlisted fields are ignored.
10. r[grammar.pattern.tuple-spread] The last element of a tuple pattern may be a **spread pattern**, a name or `_` followed by `...`, as in `(a, b, xs...)`. Alone, it keeps the one-element trailing comma, `(xs...,)`, so `(xs...)` and a spread pattern before another element are errors. Error: `syntax-error`.
11. r[grammar.pattern.unit] `()` is the **unit pattern**. A tuple pattern needs a comma, so `()` is never a tuple pattern.
12. r[grammar.pattern.range] A **range pattern** takes one of five forms: `a..=b`, `a..b`, `a..`, `..=b`, or `..b`.
13. r[grammar.pattern.range.bound] Each bound of a range pattern is an integer literal, which a `-` may precede. A bound of any other kind, such as `'a'`, `1.5`, or a name, is an error. Error: `syntax-error`.
14. r[grammar.pattern.variant-no-spread] A spread pattern belongs to tuple patterns only. One in a variant pattern's argument list, as in `.V(a, rest...)`, is an error. Error: `syntax-error`.

```text error-fragment lang/control-flow/match-expressions/bare-some-call-pattern.hd|lang/grammar/patterns/named-pattern-before-positional.hd|lang/grammar/patterns/match-arm-mut-pattern.hd
enum Pair:
    Values(left: i32, right: i32)

fn value_or_zero(value: i32?) -> i32:
    match value:
        Some(number) => number  # error: bare-variant-pattern
        .None => 0

fn invalid(value: Pair) -> i32:
    match value:
        Pair.Values(left=l, r) => l + r  # error: pattern-order

fn rebind(value: Pair) -> i32:
    match value:
        Pair.Values(mut l, r) => l + r  # error: syntax-error
```

```text complete lang/grammar/patterns/range-patterns.hd|lang/control-flow/match-expressions/range-patterns/range-pattern-exclusive-to.hd
fn bucket(n: i32) -> string:
    match n:
        ..=-1 => "negative"
        0 => "zero"
        1..10 => "small"
        10..=99 => "medium"
        100.. => "large"

fn sign(n: i32) -> string:
    match n:
        ..0 => "negative"
        _ => "other"
```

> **Why.** The five forms are Rust's, as of Rust 1.80, so the same bounds
> read the same in both languages. Every range expression form but a bare
> `..` is also a pattern.

See also: [Match Expressions](06-control-flow.md#match-expressions).

### Labels

1. r[grammar.label.bracket] Labels follow their brackets.
2. r[grammar.label.braces] Inside `Type { ... }`, in data expressions and data patterns alike, a field label is followed by `:`.
3. r[grammar.label.parentheses] Inside parentheses, in named arguments, variant payloads, and payload patterns, a label is followed by `=`.
4. r[grammar.label.data-pattern-equals] A data pattern written with `field = pattern` is an error. Error: `syntax-error`.

```text mixed lang/grammar/patterns/data-pattern-equals-label.hd
struct Point:
    x: i32
    y: i32

fn first(p: Point) -> i32:
    match p:
        Point { x = 0, y } => y  # error: syntax-error
        Point { x, y: _ } => x
```

## Comprehensions

```ebnf
list_comprehension = "[", comprehension_clauses, "=>", expression, "]" ;

map_comprehension = "{", comprehension_clauses, "=>",
                    continued_expression, ":", expression, "}" ;

comprehension_clauses = comprehension_for,
                        { comprehension_for | comprehension_if } ;
comprehension_for = "for", pattern, "in", continued_expression ;
comprehension_if = "if", continued_expression ;
```

1. r[grammar.comprehension.first-for] The first clause must be `for`.
2. r[grammar.comprehension.order] Later `for` and `if` clauses execute from left to right.
3. r[grammar.comprehension.no-let] Comprehensions do not have a `let` clause; `:=` binding expressions may be used inside guards or result expressions.

## Requirements And Provider Contexts

```ebnf
context_use = "$", ".", "use", "(", requirement_key,
              { ",", requirement_key }, [ "," ], ")" ;

context_create = "$", ".", "context", "(", context_entries, ")" ;
context_type = "$", ".", "Context", "[", type_argument, "]" ;
context_scope = "$", ".", "with", "(", context_entries, ")",
                ":", suite_body ;
inline_context_scope = "$", ".", "with", "(", context_entries, ")",
                       ":", inline_suite_body ;

context_entries = context_entry, { ",", context_entry }, [ "," ] ;
context_entry = requirement_key, "=", expression
              | continued_expression, "..."
              ;
```

1. r[grammar.row.sets] Requirement rows denote unordered sets of keys after name resolution.
2. r[grammar.row.parameter.marked] A generic parameter declared `$R` is a row parameter, and a row writes it by name as a complete requirement key.
3. r[grammar.row.parameter.extension] Listing a row parameter beside other keys extends that row with them.

## Annotations

```ebnf
decorated_decl = decorator_line, { decorator_line },
                 ( [ "pub" ], ( data_decl | enum_decl | function_decl
                              | trait_decl | newtype_decl )
                 | impl_decl )
               | lifecycle_line, { lifecycle_line }, [ "pub" ],
                 ( let_statement | type_decl ) ;

decorator_line = "@", ( derive_decorator | closed_expression ), NEWLINE ;

lifecycle_line = "@", ( "deprecated" | "experimental" ),
                 [ "(", [ argument_list ], ")" ], NEWLINE ;

newtype_decl = "type", identifier, [ type_params ], "(", type, ")", NEWLINE ;

derive_decorator = "derive", "(", qualified_name,
                   { ",", qualified_name }, [ "," ], ")" ;
```

1. r[grammar.annot.item-targets] Decorator lines may precede a struct, enum, function, trait, newtype, or implementation declaration.
2. r[grammar.annot.member-targets] Decorator lines may also precede a struct field, an enum variant, and a method of a trait or implementation. The `data_member`, `enum_variant`, `trait_member`, and `impl_member` productions show this.
3. r[grammar.annot.alias-lines] Only `lifecycle_line`s may precede a transparent alias. Any other decorator line before one is an error. Error: `syntax-error`.
4. r[grammar.annot.derive-traits] The names in a `derive_decorator` are traits. [Opting In](14-annotations.md#opting-in) defines which traits it accepts.
5. r[grammar.annot.binding-lines] Only `lifecycle_line`s may precede a top-level `let` binding. Placing another decorator before the binding is an error. Error: `syntax-error`.
6. r[grammar.annot.module-line] A `lifecycle_line` on the first line of a source file is the [module's](14-annotations.md#r-annot.lifecycle.module), not the next declaration's.

Member metadata written away from a declaration uses a derivation block
with no trait, an `impl_decl`, as [`grammar.impl.by-no-trait`](#r-grammar.impl.by-no-trait)
states.

See also: [Typed Derivation](14-annotations.md#typed-derivation).
