---
status: accepted
date: 2026-12-24
decision-makers: [project owner]
---

# Let a server choose its rules and its protection tier, not one switch per glitch

## Context and Problem Statement

[0111](0111-switch-exploits-off-by-default-never-allow-force-op.md) puts BDS's glitches behind switches,
[0110](0110-parity-first-then-speed-then-java-rules.md) announces Java rules as options, and block breaking has a guard of
its own ([0056](0056-guarded-block-breaking.md)). One option per glitch would grow to dozens nobody can read. The owner: "not
like 50 options that say allow_xyz_bug, should have like an AC and tiers or something like that or like server_mode =
vanilla, unastar, java, unastar+java".

## Considered Options

- One switch per glitch
- One `server_mode` with a name for every combination
- Two settings, whose rules and how much protection, and one list of exceptions

## Decision Outcome

Chosen option: the third. The four modes of the owner are two questions with two answers each, and tiers fit the second
question; a single mode would need a new name for every combination.

```toml
[gameplay]
rules = "bedrock"         # whose game it is: "bedrock" (BDS 1.26.51), later "java"
protection = "standard"   # "vanilla", "standard" or "competitive"
exceptions = []           # glitches to treat differently, e.g. ["allow:piston_duplication", "block:zero_tick_farm"]
```

| `protection` | What it means | Honest players notice |
|---|---|---|
| `vanilla` | exactly what BDS does, every confirmed glitch included | nothing: it is BDS |
| `standard` (default) | BDS's game without duplications and without what only a modified client can do | nothing |
| `competitive` | also no glitches that give an edge without cheating, and an anticheat that judges tighter than BDS does | perhaps a rare correction on a bad connection |

| The owner's name | Settings |
|---|---|
| vanilla | `bedrock` + `vanilla` |
| unastar | `bedrock` + `standard` |
| java | `java` + `vanilla` |
| unastar+java | `java` + `standard` |

**One edition at a time, with single rules borrowed.** Two complete rule sets cannot hold in one world: the same hit, piston
or crop has one outcome. So `rules` names the base, and later single Java rules can be laid over it by name in the same list
(`exceptions = ["java:attack_cooldown"]`). The setting belongs to a world, not to the program, so a server with several worlds
can run a Bedrock one and a Java one side by side.

**Rules are not the protocol.** Which game a client comes from decides how packets are translated, never what happens in the
world. If Java clients can join one day, they play by the rules of the world they are in.

**One register.** Every glitch and every check of the anticheat is one entry in one table in the code: a name, what it does,
its evidence, and the lowest tier that closes it. Code asks the register (`world.allows(Glitch::PistonDuplication)`) and never
reads the settings itself. The documentation table is generated from it. An exception with an unknown name stops the start.

**Not in the register**, and closed in every tier: whatever gives permissions, runs commands as somebody else, reaches files or
other accounts, or crashes, stalls or corrupts the server (0111, point 2), and the limits on what a client may send.

**The anticheat** is the part of the register about modified clients. The server decides everything itself, so its first
answer is always the right result, not a punishment. What it does beyond that is one setting,
`on_violation = "correct" | "log" | "kick"`, with thresholds per check; `correct` is the default.

### Consequences

- Good, because two lines describe a server, and a third covers the special case.
- Good, because a new glitch needs an entry, not an option, a document and a release note.
- `block_breaking` becomes an entry of the register: `guarded` is what `standard` does, `bds` what `vanilla` does. The old key
  is refused with a message that names the new one.
- Bad, because every entry needs a test in two tiers.

### Confirmation

A test starts a server in each tier and checks each entry of the register; `review-change` asks for an entry when a change
closes or opens a glitch.
