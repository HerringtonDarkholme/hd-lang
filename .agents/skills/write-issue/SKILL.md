---
name: write-issue
description: Write a GitHub issue for hd-lang that a fresh agent (chat, a subagent) can act on without asking - one item, the rule, what happens today, where to look, and a done check - concise, with no history. Use when filing, splitting or rewriting an issue, or before queuing one for chat.
---

# Write An Issue

An issue is a work order for a reader with no context: a fresh agent or
the owner months later. It must say what to change, why, where, and how to
prove it is done. It must not tell the story of how the item was found.

## One Item Per Issue

- One fix, one feature or one decision per issue. Two items are two issues.
- A list of loosely related items ("smaller checks", "leftovers") is never
  an issue. Split it before filing or assigning it.
- When splitting an issue, close the old one with one line listing the new
  numbers, and say which items were dropped and why (for example "checked
  at <commit>: already works").

## Probe Before Writing

- Reproduce the problem with the current build and quote the result.
  Do not file an item from an old audit or note without re-checking it:
  many old items are already fixed.
- If it already works, do not file it. If only a test is missing, add the test
  with the change that needs it; do not file it.

## The Body

Use these labelled parts, in this order. Leave out a part that has nothing
to say. Aim for 6 to 15 lines.

1. **Rule.** The spec rule ID(s) and file:line, with one sentence of what
   the rule requires and the diagnostic code. For a design or engineering
   item with no rule, one or two sentences of the problem and why it
   matters.
2. **Today.** The smallest input and what happens now: exact command or
   program, actual output or code. Name the commit you probed at.
   For a cost item, the program goes in a code block that runs as
   written: the hd source, or a short generator script that writes it for
   a given n, never a prose description of the shape. Give the command and
   the measured work or time at two sizes (n and 4n or 10n), and keep n
   small enough to run in seconds. A later fix reproduces with exactly
   this program at exactly these sizes.
   The done check is counted work at two sizes or a same-machine A/B
   of build time, never a share of profile samples: a share moves when
   other passes change, and with machine load.
3. **Where.** The likely crate and file (`crates/hd_check/src/pat.rs`), or
   the doc section that holds the design. A pointer, not a plan.
4. **Do.** Only when the fix has a choice the owner already made, or a
   constraint ("do not edit spec/", "reuse the existing fix-it model").
5. **Done check.** The test that fails before and passes after: which kind
   (conformance fixture, CLI case, driver test), where it goes, and what it
   asserts.

For a design issue, replace Today/Where/Done with the open questions, the
options already known, and what "decided" looks like.

## Leave Out

- History: "migrated from task T123", "found in audit X", "split out of
  the M4 plan", old commit trails. Git and the issue timeline keep them.
- Links to deleted files. Point at the live doc or issue instead.
- Restating the spec at length. Cite the rule; quote at most one sentence.
- Plans the implementer should make themselves.
- Words that only the author knows (internal task names, agent lane names).

## Title And Labels

- Title: the defect or goal in plain words, under ~70 characters:
  "`pub` on a local function is accepted", not "G2 from coverage audit".
- Labels: follow the labelling guide below. Never invent labels.

## Labelling Guide

An open issue carries exactly these labels and no others.

**One priority, P0 to P4: its place in the work queue.** The next item
taken is the highest priority, oldest first, among issues that are not
blocked, parked or waiting on the owner. Priority is order, not kind: a
perf ticket can be P1 and a crash can wait at P3.

| Label | Meaning |
|---|---|
| P0 | The owner named it, or main is red. Taken before anything else. |
| P1 | Running in a lane or chat now, or the next item for a free worker. |
| P2 | The current goal's work, taken once P1 is empty. |
| P3 | A later goal's work, taken once P2 is empty. |
| P4 | Not scheduled. Taken only when a cheap fix appears. |

The current goals, in order, come from the owner: checker first, zero
unsupported, then bugs found by fuzzing and determinism checks (core line
coverage was dropped by the owner on 2026-11-29); correct programs before diagnostics;
scale on realistic shapes. When the owner reorders them, relabel.

- Moving work into a lane or chat's next slot makes it P1. Finishing
  P1 work pulls the next P2 up.
- An umbrella or a parked issue has no priority.
- A blocked issue keeps the priority it will have once unblocked. Each
  blocker carries at least that priority.

**One area: where the fix lands.**

| Label | Where |
|---|---|
| compiler | `crates/`, including the hosts |
| stdlib | `lib/std`, `spec/std` |
| language | `spec/lang`, conformance fixtures |
| cli | the `hd` command, `bench/`, CI and tooling |

**At most one state, only when the issue is not ready.**

| Label | Meaning |
|---|---|
| blocked | Linked to an open blocker as a GitHub dependency |
| owner-decision | Waits on the owner; the body states the question |
| parked | Parked by the owner; the body names what reopens it |
| umbrella | Indexes other issues; has no work of its own |

**`chat`** marks an issue in chat's queue (#1065). Without it, the issue
belongs to the lanes.

There are no kind labels such as bug, perf, design or docs: the title
says what the issue is.

## Example

```text
Title: Duplicate string match arms are not reported unreachable

**Rule.** `flow.match.unreachable` (spec/lang/06-control-flow.md): an arm
that earlier arms already cover is an error.

**Today** (at 66cf2167). `"a" => 1`, `"a" => 2`, `_ => 3` is accepted.
Integer, char and bool duplicates are already caught.

**Where.** crates/hd_check/src/pat.rs (coverage).

**Done check.** A reject fixture in spec/conformance/lang/<chapter>/<section>/,
indexed in cases.tsv, citing the rule; fails before, passes after.
```
