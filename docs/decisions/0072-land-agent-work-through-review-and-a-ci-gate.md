---
status: accepted
date: 2026-12-24
decision-makers: [Jviguy]
---

# Land agent work through independent review and a CI gate

## Context and Problem Statement

Agents work here in parallel lanes. By 2026-12-24 sixteen pull requests were open, five of them stacked
drafts, and none of the last 30 merged ones had a recorded review. Each lane built on one workstation, all
of them edited the same parity files, and lanes picked decision numbers that collided. The owner asked to
adopt the workflow of a sibling Bedrock client project, described in a playbook, and to fit it into the
parity catalog and docs. Which parts do we take, and what plays the role of its private build host and its
evidence ledger?

## Considered Options

- Adopt the playbook as written: a second evidence ledger (`gates.toml`), a private build host, squash merges.
- Fit it to what we have: the parity catalog as plan and ledger, GitHub's runners as the build host.
- Keep working as before, and ask agents to be more careful.

## Decision Outcome

Chosen option: "fit it to what we have", because the catalog already lists every vanilla thing with status,
tests, evidence and claims, and GitHub already builds each PR's merge result for free on a public repository.

- Every PR gets an independent review of its exact head, with its parity rows as the spec.
- `main` receives only a tree that CI built. `tools/agents/gate.ts` reads from the CI run which merge it
  built and compares that with what a merge would land.
- Fleet builders do not run tests locally and compile only in turn, through a lock. BDS measurement is a separate lane, one session at a time.
- Rows gain `provisional`, and `parity diff` shows what a branch moved or lost.
- We keep merge commits, and black-box evidence only (0016).

The procedure is [docs/guides/agent-workflow.md](../guides/agent-workflow.md).

### Consequences

- Good, because a reviewer has a checkable spec for each PR, and a merge that drops parity rows shows.
- Good, because the workstation is free for BDS sessions.
- Bad, because test failures surface only when the coordinator or CI runs the merged lanes, so small mistakes
  cost a round trip.
- Bad, because `main` moving invalidates a gate. A wave of PRs therefore lands through a staging branch.

### Confirmation

`tools/agents/gate.ts` before and after each merge, `parity check` in CI, and `review-change`.
