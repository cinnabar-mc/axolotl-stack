---
name: coordinate-lanes
description: Run several agents on this repository at once — plan lanes from the parity catalog, dispatch builders and reviewers, keep the ledger, land the results. Use when asked to parallelise, swarm, use subagents on a batch of work, burn down parity rows, or merge a pile of open PRs.
---

# Coordinate lanes

You plan, brief, settle findings, merge and report. You do not do large edits or long reads: children
do, and you keep their conclusions. Rules and reasons: `docs/guides/agent-workflow.md`.

## Before the first dispatch

1. `git fetch`; pin the base SHA. Check every planned item against `main`, open PRs and recently merged
   ones: 10 to 20 percent of any plan is already done.
2. Settle with the owner, once: may agents merge to `main`? Direct or staging? Which models? Anything
   beyond that (force-push, release, closing other people's PRs, spending) is asked each time.
3. Start a ledger outside the repository and update it on every event. It is what survives compaction:

   ```markdown
   ## Asked (verbatim)          <- never delete a line, only mark it
   ## Decisions
   ## Lanes      | lane | parity rows | files owned | decision nos. | task | PR | head | review | gate |
   ## Merge queue (in order, with the reason)
   ## Owed       (not compiled, not measured, red-green not run)
   ## Follow-ups (P2/P3 not fixed, with source)
   ```

## Plan lanes

- Pick rows from `docs/parity/PARITY.md` "Where to help", by family or facet: one facet often unblocks
  dozens of rows. Skip rows someone else claims in `docs/parity/claims.toml`.
- Sort each row by what it needs: **code only** (the evidence is committed or ships as data), **a BDS
  measurement first**, or **an owner's decision**. Builders get only the first kind.
- One owner per file. List each lane's files and name the ones it must not touch. Shared hot files
  (`Cargo.toml`, workflows, `mod.rs` of a busy module) go to one lane per wave.
- Give each lane its own decision numbers.

## Dispatch

Use the templates in the `deliver-pr` skill (`references/briefs.md`). A child knows nothing but its
brief: include the base SHA, rows, files, limits and report format. Builders get their own worktree;
reviewers and researchers share a read-only checkout and read by SHA. Send independent work in one
batch. Build the parity tool once and give builders its path.

## On every result

1. Settle it now: dispatch the review, the fix, the re-review or the merge it unlocks, all of them.
2. Update the ledger. Fill empty lanes. Never watch one gate while other work could start.
3. Do not poll. End the turn when nothing is left to start; completions wake you.

After a restart, read the state of tasks, branches and PRs before starting anything again.

## Report

Lead with the answer. Table of what landed (PR, what a player notices, review SHA, gate). Then
measured / estimated / not tested, then **what is not done**, checked line by line against "Asked" and
split into: can build now, needs a BDS measurement, needs the owner.
