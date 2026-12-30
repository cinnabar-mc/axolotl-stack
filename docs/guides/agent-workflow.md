# Agent workflow

How several agents work on this repository at once and still land correct code. It adapts a
multi-agent playbook from a sibling Bedrock client project to what we already had: the
[parity catalog](../parity/README.md) is the plan and the scoreboard, OpenSpec holds larger designs,
and CI is the merge gate. Why: [decision 0072](../decisions/0072-land-agent-work-through-review-and-a-ci-gate.md).

One person or agent on one task needs only "Every pull request" below.

## The loop

```
parity rows ─► lane + claim ─► measure BDS ─► build ─► independent review ─► gate ─► merge ─► compound
     ▲                                          ▲            │ findings                          │
     │                                          └── fix ◄────┘ (3 rounds at most)                │
     └──────────── rows moved, gaps rewritten, quirks, solutions, decisions ◄────────────────────┘
```

| Step | Skill | Output |
|---|---|---|
| Plan lanes, dispatch, keep the ledger | `coordinate-lanes` | lanes with rows and files, a ledger |
| Find out what vanilla does | `bedrock-research` | every clause of the rule, with evidence |
| Build, review, fix, merge one PR | `deliver-pr` | a landed PR |
| Check a diff against repo rules | `review-change` | verdict on one SHA |
| Update the catalog | `parity-update` | rows, `PARITY.md` |
| A crash, a hang or wrong behaviour | `triage-bug` | a proven cause, or what to collect next |
| A slow tick, join or build | `audit-performance` | ranked, checked findings |
| No feature asked for, make it better | `improvement-sweep` | audits or small PRs |

## Every pull request

1. **Its parity rows are its spec.** A reviewer checks that each moved row is true, not that the code
   looks fine. Put `cargo run -p parity -- diff` in the body. Work without rows gets 3 to 5
   outcomes a stranger could check.
2. **An independent review of the exact head**, by someone who did not write it and has not read the
   author's reasoning. One-line fixes too. A later commit needs a new look at the delta.
3. **A green gate on what lands.** `bun tools/agents/gate.ts pr <n> <reviewed-sha>` passes only when
   CI built that head merged into today's base. "Reviewed" and "compiled" are different claims. A PR
   that edits `.github/workflows` or `.github/actions` runs its own checks: read that change first, then
   pass `--ci-reviewed`.
4. **A bug fix shows its test failing without the fix**: `tools/agents/red-green.sh`.
5. **Merge the base in; never rebase or force-push a branch under review.** We land with merge
   commits, so a PR's history stays bisectable.
6. **Say what is unverified.** In the PR, and in the row: `gaps` for missing behaviour, `provisional`
   for a value of ours where vanilla's is unmeasured.

## Parallel work

- **Fleet builders do not run tests, and compile only in turn.** Five `cargo` builds at once stall a
  workstation, and worktrees can share one build directory. Builders run `rustfmt --check` on touched
  files and `git diff --check`; if the coordinator provides a lock that lets one `cargo` command run at a
  time, they may also run `cargo clippy --all-targets` through it once the change is complete. They say in
  the PR what was not compiled or run. The coordinator tests the merged lanes. One agent working alone
  still runs the checks in [AGENTS.md](../../AGENTS.md).
- **CI runs are shared.** The organisation's repositories draw on one small pool of runners. In a wave, PRs
  target the staging branch, where the full suite runs only on the staging branch's own PR.
  The work budgets also run on server changes targeting `feat/v70-protocol`.
  A lane's own type-check runs on GitHub too: push its head to `check/<lane>` and read the one job of
  `.github/workflows/lane-check.yml`; `check-tests/<lane>` adds the server's library tests, only when the
  coordinator says so, and `check-crates/<lane>` checks and tests the transports, the protocol engine and
  the tools instead of the server. Delete the branch afterwards. Do not poll GitHub from every lane: the
  hourly allowance of its API is one for the whole account, and `gh run watch` asks every three seconds.
  One watcher asks once a minute for all of them and writes a file the lanes read.
- **The parity tool is the exception.** The coordinator builds it once. Builders run that binary on
  their own checkout: `<main-checkout>/target/debug/parity --root . generate`. Rebuild it when
  `crates/parity`, `crates/unastar-data` or the worldgen toolchains change.
- **BDS measurement is a lane of its own.** One BDS session at a time, before the builder starts. Its
  output is a committed fixture; the builder works from that, not from a description of it.
- **One owner per file.** Lanes are planned by file as well as by parity claim. `docs/parity/*.toml`
  rows belong to the lane that claims them. `PARITY.md` is generated: on a conflict take either side
  and regenerate.
- **Decision numbers are handed out by the coordinator.** Parallel branches that each take "highest
  plus one" collide.

## Two ways to land

Choose one per program of work and say which.

| | Direct | Staging |
|---|---|---|
| For | independent fixes, a quiet week | a wave of related or conflicting PRs |
| PRs merge into | `main` | `staging/<name>` |
| Before that merge | review and gate | review and a clean merge; the ledger lists it as "not compiled" (full CI runs only for PRs into `main`) |
| `main` gets | one PR at a time | the staging branch, by one PR with a green gate on its exact tip |

Nothing reaches `main` without a green gate on the tree that lands. After every merge of `main` or of
another lane, run `parity -- diff HEAD^1` and `parity -- diff HEAD^2`: "Weaker than before" lists the rows
the merge lost from either side.

## Models

Set by the owner; agents do not substitute. If one is unavailable, say so and wait.

| Seat | Model |
|---|---|
| Coordinator, builders, reviewers | the strongest Claude model the owner runs, at high effort or above |
| A second family for risky reviews and disputed diagnoses | only when the owner names it for that job |

Risky means: the wire format, authentication, persistence, `unsafe`, threading, the plugin contract.
Without a second family, use a second reviewer with a different brief, and say so by the verdict.

## Evidence

- A brief is a claim. Builders check every vanilla statement in it and return a table: the brief said,
  BDS does, I did.
- Separate **measured**, **estimated** and **not tested** in every report.
- Pin reviews, gates, captures and performance numbers to a SHA.
- A failed search is not proof that something does not exist.
- Compiling a branch runs its code (`build.rs`, macros). Read a fork's PR in full before building it,
  and leave its first build to GitHub's runners.

## What we did not take from the playbook

- Its evidence ledger (`gates.toml`): the parity catalog already does that per vanilla thing. We took
  its one missing idea, `provisional`.
- Its remote build host: GitHub's runners build every PR's merge result, and
  [gate.ts](../../tools/agents/gate.ts) reads from the run's log which commits it built.
- Squash merges, and any source of vanilla facts other than black-box measurement
  ([decision 0016](../decisions/0016-describe-behaviour-never-engine-internals.md)).
