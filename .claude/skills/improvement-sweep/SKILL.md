---
name: improvement-sweep
description: Improve the repository without a feature request — slop audit, useless-test purge, CI speed, compute and tool-call wins, 10x performance hunt, PR and issue triage, turning agent history into evals. Use when asked to clean up, find quick wins, speed up CI, triage the backlog, or "make it better".
---

# Improvement sweep

Pick one row. Give it to an agent with the common rules and its permission.

**Common rules.** Start from `origin/main`. Check open and recently merged PRs first. Do not compile in a
fleet. Never merge, release, force-push or delete data. Fetch GitHub data in bulk. Label numbers measured,
modelled or estimated. Keep local paths, names and transcripts out of anything public. Finish with a ranked
table, including rejected ideas and why.

**Audit** changes nothing, on disk or on GitHub. **PRs** opens one small PR per win, delivered with
`deliver-pr`; it may delete dead code and useless tests inside its own branch only.

| Sweep | May | Brief |
|---|---|---|
| Slop | audit | Read every file of a crate for tests that cannot fail, wrappers that do nothing, comments that repeat code, handling for impossible cases, logic written three times. A second agent tries to prove each find is needed: check features, cfg, build scripts, macros, plugins and data files, not only callers. |
| Tests | PRs | Baseline test time and 30 days of CI failures. Keep every test that caught something. Remove only tests that cannot fail, repeat the type system or duplicate another. Never remove regression, parity, packet-order or property tests, or one a parity row names. |
| CI | PRs | Time per job and step over recent runs, cold and warm. Split, cache or drop. Weaken no check. |
| Compute | PRs | Where did work wait on CPU, memory, disk or a lock? Crate splits, features, test layout, cache keys. |
| Tool calls | PRs | Group agent tool time by command. What could be 10x faster? Repeated scans, rebuilding helpers, megabyte outputs. |
| 10x hunt | PRs | Join, chunk load, tick, entities, encoding, compression, persistence. Quantify today's cost first: no number, no theory. Include 200 players in one spot, a slow disk, a slow client. |
| Parity honesty | audit | Sample `done` and `verified` rows. Does the named test drive the real path? Would it fail if the behaviour broke? List rows to lower. |
| Backlog | audit | Every open PR and issue against current code: fixed, duplicate, superseded, keep, next. Cite proof. Closing anything is the owner's call. |
| Agent evals | audit | Collect failures that recur in agent history: broken rules, unverified vanilla claims, merge mistakes. Turn them into cases; propose the smallest wording changes that fix them. |

Stop after two rounds that find nothing worth shipping.
