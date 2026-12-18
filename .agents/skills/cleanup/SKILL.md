---
name: cleanup
description: Run the routine repository cleanup for hd-lang (owner rule, about 11:00 and 23:00, and at progress summaries) - cargo clean between jobs, finished worktrees and branches (never parked ones), scratchpad, a text AND folder sweep of every doc against the last 12 hours of decisions, closed issues and commits, deletion of experiment and prototype folders, stale measurements, KNOWN_FAILURES rows, and an issue sweep that closes concluded issues with a log - in one commit with a one-line report. Use whenever a cleanup is due or requested.
---

# Cleanup

Cleanup removes what the last 12 hours made stale, and keeps everything
that is still live or parked. Do it yourself, with no subagents, in one
commit, and report it in one line.

## 0. Collect what changed

Before touching anything, list what changed, so the sweep has targets:

```sh
git log --since="12 hours ago" --format='%h %s' origin/main
gh issue list --state closed --search "closed:>=$(date -v-12H +%Y-%m-%dT%H:%M)" --json number,title
```

Also read the session's owner decisions, including features dropped or
removed, renamed APIs and anything parked.

## 1. Build directories

- Never `cargo clean` the main checkout. The owner's installed `hd` can
  read std from its `target/` (a dev-profile install), and a clean breaks
  it with "cannot read std manifest". Clean finished agent worktrees'
  targets only, never one a running job builds in.
- If `strings ~/.cargo/bin/hd | grep hd-std.manifest` points into a
  `target/`, reinstall it as a release build, which keeps std in
  `~/.hd/std`: `cargo install --locked --force --path crates/hd-lang`.
- Report the space freed (`du -sh` before and after).
- Delete scratch hd caches of finished jobs (`/tmp/claude-501/gate-cache.*`,
  each lane's `HD_CACHE`). Report the shared default cache's size and pack
  count (`~/Library/Caches/hd/obj`). Gates, lanes and scale runs never use
  it; if it grows, find who does.

## 2. Worktrees and branches

- `git worktree list`. Remove only finished agent worktrees.
- Never remove:
  - a worktree a live agent uses;
  - the standing checkouts (`hd-merge`, `hd-size`).
- Delete local branches whose work is merged, or whose issue is
  concluded.
- Keep a `park/*` or `wip/*` branch only while an open issue names it as
  its resume point; delete it when that issue closes (owner rule).
- Delete a remote branch once its work is on main. A cherry-picked merge
  never shows as merged, so check `git cherry origin/main <branch>`, and
  match each remaining commit's subject against main's log.

## 3. Scratchpad

Delete your own stale files. Leave files a running agent is using: its
tools, logs and measurement directories.

## 4. Docs: decide every file (do not skip)

A grep for stale issue numbers is not a cleanup: it leaves finished audits
and built designs' prototype folders in place (owner: "why all these docs
are piled up???").

List **every** file under `docs/`, the root `*.md`, each crate's `DESIGN.md`
and `.agents/skills`, and give each one decision with a reason, in a table:

| File | Decision | Reason |
| --- | --- | --- |

- **delete:** a finished audit or report; a fully built design (move any
  still-true reference text into `docs/compiler` first); a log that commits or
  issues already record (no cleanup log: git history is the log); a doc whose
  subject no longer exists.
- **update:** its claims, status or numbers are stale; fix them now.
- **keep:** still true and still needed.

The table goes in the cleanup commit body; the one-line report states the
counts (kept, updated, deleted). A run without the table is not a cleanup.

## 4a. Docs: text sweep

Check every doc against step 0's list. The docs are:
- root `*.md`;
- `docs/future-work`, `docs/compiler` and `docs/audit`;
- every crate's `DESIGN.md` and `README.md`;
- the bench READMEs;
- `.agents/skills`.

For each doc:
- **Stale references:** grep for every issue closed or parked today
  (`#N\b`), each removed feature, and each renamed API.
- **History and status:** a doc states the chosen design as it is now,
  and what not to implement. Delete status lines ("built", "accepted",
  "applied"), dates, "git history at" pointers, "used to", "formerly",
  "was removed", old measurement runs and alternatives sections. A
  discarded design keeps one short sentence saying why (owner: "remove
  all history, used to, alternative designs. just keep what was chosen,
  and what not to implement").
- **Finished reports and resolved log rows:** delete them. Git history is
  the archive.
- **Overlap:** two docs on one topic become one, and the other's links are
  fixed.
- **Removed features:** delete material for anything the owner closed,
  dropped or removed, and cut its mentions elsewhere.
- **Old proposals:** delete a proposal or design doc that no lane or chat
  is building now: parked, not accepted, or built. A parked item keeps
  its `parked` issue (owner: "remove old fucking proposals from docs.
  remove").
- **Links:** every relative link in an index resolves.

## 4b. Removed language forms (do not skip)

A doc sweep never finds a keyword or form that is still live in code. For
every keyword, syntax form or feature removed (now or still lingering),
check every copy of the language's word lists and rules:
- the lexer's `fn keyword` table (`crates/hd_syntax/src/lexer.rs`) against
  `lex.keyword.reserved-words.*`: a reserved word must start some construct;
- the REPL completion list (`crates/hd_command/src/repl/complete.rs`), the
  website highlighter (`website/src/highlight.ts`) and code-block sniffer
  (`website/src/markdown.ts`), and the editor syntax files (`editors/`);
- spec rules, examples and fixtures that exist only to reject the old form:
  delete them, so the old form fails through the normal grammar;
- the hd-lang skill's references (`.agents/skills/hd-lang/`).

A keyword that a doc sweep misses can stay reserved for months after the
form it started is gone.

## 5. Docs: folder sweep (do not skip)

A text grep never finds a whole stale directory. List them:

```sh
find docs/future-work -mindepth 1 -type d
```

Design work keeps only the doc plus, for stdlib, its signature-and-example
package in the open design PR. Delete every prototype, experiment, control
script or exploration folder that isn't part of an open design PR. Where a
kept doc cited one, delete the citation. A folder an open PR rewrites stays for that PR.

## 6. Measurements

For each measurement, check the date and commit it was taken at.
- `docs/compiler/goals.md` links the twice-daily metrics; refresh any
  pillar numbers written in the text.
- Delete every other dated measurement run. A chosen value keeps one
  sentence with the numbers that chose it.

## 7. KNOWN_FAILURES

Drop rows whose issue is closed. Each remaining row cites an open issue.

## 8. Issue sweep

For every open issue, one of these is true. Fix those that aren't.
Check its labels against the labelling guide in
`.agents/skills/write-issue/SKILL.md`, and that P1 is exactly the work
running or next.
- **Running or queued:** it is in a lane or in chat's queue (#1065).
- **Blocked:** labelled `blocked`, with each blocker linked as a GitHub
  dependency, so the blocker shows "blocking" too:
  `gh api -X POST repos/HerringtonDarkholme/hd-lang/issues/N/dependencies/blocked_by -F issue_id=<blocker's id>`.
  The blockers are queued as work. When the last blocker closes, remove
  the label and say on the issue that it is workable.
- **Waiting on the owner:** labelled `owner-decision`, with the question
  stated.
- **Parked by the owner:** labelled `parked`, naming the condition that
  reopens it.
- **An umbrella or index:** labelled `umbrella`.

Anything else gets closed:
- a measured miss, a design dead end, or an owner decision not to do it.
  Close it "not planned", with a "Conclusion (don't re-ask)" log of the
  numbers and the reason;
- work with no plan and no blocker that belongs to a later goal. Fold it
  into its umbrella as a sub-item with its measured cost, then close the
  dedicated issue.

Never re-queue a closed or parked item without naming the new evidence.

## 9. Commit and report

- Run `bash scripts/hd-tools.sh check-spec`, then make one commit:
  `Cleanup: <what changed>`, with the bullets in the body and the
  attribution trailer.
- Push.
- Report in one line: space freed, worktrees and branches removed, docs
  kept/updated/deleted (from step 4's table), folders deleted, KNOWN_FAILURES rows dropped,
  issues closed.
