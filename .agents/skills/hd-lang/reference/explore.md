# When The Skill Has No Answer

Where to look next, cheapest first. hd changes, and the compiler is the
authority: when this skill and `hd` disagree, `hd` is right.

## In order

1. **The diagnostic.** Read the message and its `fix:` line
   ([reading output](../cli.md#reading-the-output)). Many messages say
   the fix outright.
2. **[diagnostics.md](diagnostics.md)**, by the diagnostic's code.
3. **A probe.** Pipe a few lines to `hd` and see what happens:
   `echo 'println(debug([3, 1, 2].sorted()))' | hd`. A probe answers
   "does this check" and "what does this print" faster than any page.
4. **The std pages**: grep [reference/std/](std/README.md) for a name
   or a job word, as in `grep -n 'fn trim' reference/std/*.md`. Each page
   is what `hd doc` prints for one std module.
5. **The std source**, for bodies and edge cases: `grep -rn 'fn trim' "$STD"`,
   with `$STD` from the line in [the std source](#the-std-source).
6. **`hd doc NAME`** for your own package, inside it: `hd doc pkg.cart.total`.
7. **The topic's page in this skill.** [SKILL.md](../SKILL.md) routes by
   situation.
8. **[limitations.md](limitations.md)**: what hd can't do yet, and what
   to do instead.
9. **The hd-lang sources** online:
   - the [specification](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/README.md):
     exact rules, one chapter per topic, with examples;
   - the [std specification](https://github.com/HerringtonDarkholme/hd-lang/tree/main/spec/std):
     one page per std module;
   - the [std source](https://github.com/HerringtonDarkholme/hd-lang/tree/main/lib/std),
     when no copy is found on disk;
   - [examples/](https://github.com/HerringtonDarkholme/hd-lang/tree/main/examples):
     small complete programs;
   - the [tour](https://herringtondarkholme.github.io/hd-lang/) and the
     [playground](https://herringtondarkholme.github.io/hd-lang/playground.html).

## The std source

hd reads std from source files on disk: `lib/std/` in a checkout or beside
the `hd` of a release archive, and `~/.hd/std/<hash>/` after
`cargo install` (`$HD_HOME` moves it; `$HD_STD` overrides all). This line
finds the tree the `hd` on your `PATH` uses, in that order:

```sh
STD=$(for d in "$HD_STD" "$(dirname "$(command -v hd)")/lib/std" "$(git rev-parse --show-toplevel 2>/dev/null)/lib/std" $(cd "${HD_HOME:-$HOME/.hd}/std" 2>/dev/null && ls -t | sed "s|^|$PWD/|"); do [ -f "$d/text.hd" ] && echo "$d" && break; done); echo "$STD"
```

Then search it: `grep -rn 'fn retry' "$STD"`, or open `"$STD"/task.hd`.
A module's file is its path: `std.collections.uniq_list` is
`collections/uniq_list.hd`, and `std.crypto` is `crypto/mod.hd`. An empty
result means no tree on disk: read the source online (step 9).

## Spec chapters by topic

| Topic | Chapter |
| --- | --- |
| tokens, indentation, literals | [01 lexical structure](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/01-lexical-structure.md) |
| the full grammar | [02 grammar](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/02-grammar.md) |
| names, scopes, `use`, member lookup | [03 names and scopes](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/03-names-and-scopes.md) |
| types, coercions, generics | [04 type system](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/04-type-system.md) |
| operators, calls, comprehensions | [05 expressions](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/05-expressions.md) |
| blocks, loops, `match`, `defer`, `using` | [06 control flow](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/06-control-flow.md) |
| parameters, closures, captures | [07 functions](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/07-functions.md) |
| structs, enums, embedding | [08 data and enums](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/08-data-and-enums.md) |
| traits, dispatch | [09 traits](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/09-traits.md) |
| packages, visibility, entry points | [10 modules](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/10-modules.md) |
| rows, providers, `!`, `Suspend` | [11 requirements and suspension](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/11-requirements-and-suspension.md) |
| `&`, `&mut`, `box`, `*T` | [13 values and references](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/13-values-and-references.md) |
| decorators, facts, derive templates, `@error` | [14 annotations](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/lang/14-annotations.md) |
| the `hd` command, capabilities | [command line](https://github.com/HerringtonDarkholme/hd-lang/blob/main/spec/cli/command-line.md) |

## When to stop

After two failed attempts at one error, and once the std pages, the
source and a probe have not settled it, stop. Say what you tried, what `hd` reported, and
what you need, instead of trying a third guess.
