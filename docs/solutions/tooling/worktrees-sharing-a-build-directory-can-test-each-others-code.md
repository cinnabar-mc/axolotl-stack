---
title: Worktrees that share a build directory can test each other's code
area: tooling
tags: [cargo, build-dir, worktree, fleet, fingerprint, memory, windows]
date: 2026-12-24
origin: "PR #135 and the parallel lanes around it"
status: current
---

## Context

Many worktrees of this repository built on one workstation. A build directory each costs tens of
gigabytes and a full build, so they shared one.

## What we learned

- Cargo gives a workspace crate the same identity in every worktree and calls it up to date by file
  time. After worktree A builds, a build in worktree B whose files are older reports "Finished"
  and runs **A's** binary. The run is green and says nothing about B.
- A lock around `cargo` does not help, because the builds do not overlap. Remember which worktree
  used the directory last; when it changes hands, touch every crate root, `build.rs` and test root
  of the new one. Third-party crates stay cached.
- Print the commit when the build *starts*, not when it is queued: a branch moves while it waits.
- Memory runs out before processors do. On Windows the limit is what the system can still *commit*,
  not free RAM; at the limit new processes fail to start, also programs that have nothing to do with
  the build. Let the queue wait for free commit memory (about 5 GB for the first
  build, 11 to 12 GB beside another one), turn debug info off, and end agents that have reported.
- One lint of the merged lanes is cheaper than a lint per lane: the lanes share most of the
  build, and the merge is what lands.

## Where it lives

The rule for parallel work: `docs/guides/agent-workflow.md`, "Parallel work".
