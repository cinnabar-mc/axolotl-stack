# Briefs

Fill in every `<placeholder>`. The child sees nothing else.

## Common block

```text
Repo cinnabar-mc/axolotl-stack, a Rust Minecraft Bedrock server and toolkit. Reference behaviour is
BDS 1.26.51. Read AGENTS.md and the nested AGENTS.md of each crate you touch first.
Never write BDS internal names, addresses or offsets anywhere. No subagents. No force-push.
```

## Builder, no-build

```text
<Common block>
<One sentence: the change and why it matters.>
Base: origin/<base> at <sha>. Create branch <branch> from it.

NO-BUILD: do not run cargo or rustc, here or anywhere. Run `rustfmt --edition 2024 --check` on touched
files, `git diff --check`, and `<main-checkout>/target/debug/parity --root . generate` then `check`.
Because nothing compiles, read every caller, cfg branch, test and bench of what you change, and check
types, borrows, visibility, feature gates and `-D warnings` lints by hand.

SCOPE  Owns: <files>. Must not touch: <files, and the lane that owns them>.
If an outcome cannot be met inside this, send options with a default and carry on with the rest.
Decision numbers reserved for you: <NNNN, NNNN>.

ROWS   <domain: ids or facet> -> <target status>. These rows are the spec.
OUTCOMES
1. <observable behaviour, with numbers>
2. <what must not change>
3. <edge cases and hostile input>
4. A test that fails on the old code for the right reason and drives the real path. Give the command and
   the files to revert, for red-green.sh.

VANILLA: every statement here about vanilla is unproven. Check it against committed captures, measured
tables and pack data. If they differ, follow them and list "brief said / BDS does / I did". No evidence:
do not guess. Leave the row `partial` with a gap that says what to measure, or, if a value is needed to
work at all, use one and list it under `provisional`.

Push the branch and open a PR against <base> with the repository's template.
Report: what changed, departures from this brief, what is unverified.
Last line: PR <url>, head <sha>, checks and reviews <state>.
```

## Reviewer

```text
<Common block>
Independent, read-only review of PR #<n>, head <sha>, base <base>. Do not edit, push, comment or compile.
Read files at that SHA (`git show <sha>:<path>`) and the diff from the merge base (three dots). Form your
findings before you read the PR's description.

SPEC, which the PR may not meet:
1. Every parity row it moves is true at its new status: `done` names a test of the real path, `verified`
   compares with committed evidence, `partial` has honest gaps, our own values are `provisional`.
2. <outcomes>
3. Tests would fail on the old code for the right reason, and nothing was weakened to pass.
Apply .agents/skills/review-change. Then hunt without limits: panics on hostile input, trust in client
claims, order within the tick, stale caches, teardown, persistence, per-tick cost, other platforms and
features, files outside the diff, duplicates of work already on <base>.

Only findings with a realistic trigger and a material effect. P0 does not build, data loss, security,
common crash. P1 real bug, certain gate failure, spec point not met. P2 narrow. P3 nit. None is valid.
Return: CLEAN or NEEDS FIX with the SHA | findings: ID, severity, file:line, trigger and effect, smallest
fix | spec points met, partly or not, with evidence | what you did not verify.
```

## Re-review

```text
<Common block>
Read-only re-review of PR #<n> at <new sha>, last reviewed at <old sha>. Do not edit or compile.
Findings then: <ID, severity, one line each>.
1. Is each one fixed, or rejected correctly? Evidence.
2. Is anything in <old sha>..<new sha> new or wrong? Can a new test pass for the wrong reason?
3. Does it merge with origin/<base> in meaning as well as in text?
Return the verdict, a table (finding | status | was it right?) and new findings.
```

## Fixer

```text
<Common block, and the builder's NO-BUILD, SCOPE and VANILLA blocks>
Fix these findings on PR #<n>, branch <branch>, head <sha>, as new commits. The PR must still do: <rows,
outcomes>. Findings: <ID severity file:line: trigger and effect. Suggested fix.>
The suggestion may be wrong; do better and explain. Fix the class of bug in the files this PR touches. Add
no state, timers or flags unless a P0 or P1 needs them. Each P0 and P1 gets a test that fails without the
fix. If a finding is wrong, show why and leave the code alone. Keep the PR body true.
Report: finding | what changed | test | proven or by reading. Last line: PR <url>, head <sha>.
```

## Vanilla research or measurement

```text
<Common block>
What exactly does BDS 1.26.51 do when <situation>? Follow .agents/skills/bedrock-research. <Read-only: use
committed captures and data. | You hold the one BDS session: measure it with tools/bds-sweep.>
Return every clause and branch, including ones not asked about; where in the tick it happens; constants
with units, rounding and type; packets, their order and recipients; edge cases (game modes, riding,
sneaking, dead, unloaded chunk, dimension limits, full inventory); a table of input, state, packets; the
source of each statement; and what you could not verify.
```

## Independent design, sent to two agents

```text
<Common block>
You are designer <A|B>. Someone else is designing the same thing; do not look for their file.
Problem: <...>. Outcomes: <...>. Check these premises first; they may be out of date.
Write <path outside the repo>, 1,500 words at most: recommendation in three sentences; ownership, lifetime,
threading, failure; files and types, lines added and deleted; the first PR that can ship alone; the three
traps most likely to break an implementer and the test for the worst; rejected options in a line each.
Prefer the smallest design that meets every outcome.
```

The coordinator takes the smaller design that meets every outcome and adds the traps only the other found.
