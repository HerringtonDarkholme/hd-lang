# Repository cleanup log

## 2026-11-29

Removed 143 concluded local agent branches and six finished remote branches.
Kept the single chat worktree, active lane checkouts, parked work, unpublished
ports, and deliveries awaiting review. The feedback watcher remains in place.

Cleaning the completed coverage build freed about 16 GiB at the first
checkpoint. The remaining target is now removed too: Cargo reported 4.8 GiB
of logical files; its measured disk allocation before removal was 3.5 GiB.
Its usable compiler had already been preserved. Removed 35 completed-ticket
scratch directories, measured at 74 MiB, and 35 loose scratch files
measured at 12 MiB. Cleared closed-ticket entries from the earlier scratch
root, retaining the open lane-gate and std-design entries.
The warm compiler target remains below #1065's 30 GiB threshold and supports
the pending diagnostic delivery; it was left in place.

Reviewed 109 documentation files and the future-work folders against the
last 12 hours of commits, closed issues and owner decisions. Retained
historical evidence and the required writing log; the sync and format
packages support active std designs. Index links resolve, the removed
`data` and `defer` keywords are absent from the keyword consumers, and the
failure ledger has no data rows. All 14 open issues remain assigned, queued,
parked or umbrellas; no issue was closed by this sweep.

The shared default hd cache was left untouched: 3.6 GiB and 61,755 packs.
