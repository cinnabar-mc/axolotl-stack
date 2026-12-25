---
name: deliver-pr
description: Take one change from outcomes to a merged pull request — brief, build, independent review, fix rounds, regression proof, gate, merge, read-back. Use when opening, reviewing-and-fixing, updating or merging a PR in this repository, or resolving its conflicts.
---

# Deliver a pull request

Templates for every agent involved: [references/briefs.md](references/briefs.md).

## 1. Say what must be true

The parity rows the PR moves, with target statuses, plus 3 to 5 outcomes a stranger could check:
observable behaviour with numbers, what must not change, the edge cases (disconnect, death, unloaded
chunk, dimension change, full inventory, hostile input), and the test that would fail today.

## 2. Build

One behaviour per PR. Check vanilla claims before coding (`bedrock-research`), update rows in the same
commit (`parity-update`). Body: `.github/pull_request_template.md`.

## 3. Review

A fresh agent gets the PR number, exact SHA, base and outcomes. It does not get the author's summary,
your suspicions, or "look at lines 40 to 60". It applies `review-change` and hunts for defects.

| | Meaning | Blocks |
|---|---|---|
| P0 | does not build, data loss, security hole, common crash | yes |
| P1 | real bug or regression, certain gate failure, an outcome or row that is not true | yes |
| P2 | narrow or rare; a missing test for a real risk | no; fix if small |
| P3 | nit | no |

No realistic trigger, no finding. Zero findings is a valid review.

## 4. Fix

Record each finding as fixed, rejected with evidence, or deferred to a named follow-up. Reviewers can
be wrong: check before you patch. Fix the class of bug, not the line. New commits only. Re-review the
delta. After three rounds, simplify the design or ask.

## 5. Prove

For a bug fix or a risky change: `tools/agents/red-green.sh <commit> <base> <crate> <full::test::name> <files>`.
If the old failure cannot be shown (a race, another platform), write down why.

## 6. Merge

- [ ] Verdict CLEAN on this exact head; no hold in the PR or its comments.
- [ ] `parity -- diff`: nothing under "Weaker than before" without a reason.
- [ ] `bun tools/agents/gate.ts pr <n> <sha>` prints `GATE PASS`. If the base moved, merge it in and
      let CI run again. If the PR changes workflows, read them, then add `--ci-reviewed`. (Into a staging branch: a clean merge is enough; note "not compiled".)
- [ ] You are allowed to merge this.

```sh
gh pr merge <n> --merge --match-head-commit <sha>
bun tools/agents/gate.ts landed <n> <tree from the GATE PASS line>
```

Delete the branch and worktree only after `LANDED`. Then compound: `capture-solution`, `log-quirk`,
`record-decision`, and close the claim if the area is finished.

## Conflicts

Merge the base in, one PR at a time. Resolve by meaning and say what each side wanted. Look for what
git merged silently: a renamed function with a new caller, a new enum variant, a changed fixture.
Regenerate `PARITY.md`; never merge it by hand. Prove nothing was lost with
`git show --remerge-diff <merge>`, `parity -- diff HEAD^1` and `parity -- diff HEAD^2`. A reviewer reads only the merge commit.
