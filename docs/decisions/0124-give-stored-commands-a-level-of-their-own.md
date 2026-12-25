---
status: proposed
date: 2026-12-25
decision-makers: [operator blocks lane]
supersedes:
---

# Give stored commands a level of their own, and let only operators in creative write them

## Context and Problem Statement

A command block runs a command long after somebody wrote it, for nobody who is online. It is also the shortest way to
operator rights: [0111](0111-switch-exploits-off-by-default-never-allow-force-op.md) lists "runs commands as somebody else"
among what no switch may allow. Whose rights does a stored command have, and who may store one? No BDS capture has a command
block. [The script API's documentation](https://learn.microsoft.com/en-us/minecraft/creator/scriptapi/minecraft/server/commandpermissionlevel)
says of the level `gamedirectors` "Any operator can run this command, including command blocks" and of `admin` "but NOT command
blocks"; [minecraft.wiki](https://minecraft.wiki/w/Command_Block) that the blocks "can only be placed or broken by an operator
player in Creative mode"; and the vanilla texts "Must be an opped player in creative mode".

## Considered Options

- The rights of the operator who wrote it, looked up when it runs
- The console's rights, with a list of forbidden commands
- A level of its own, `gamedirectors`, whoever wrote it

## Decision Outcome

Chosen option: "a level of its own", because it is what the public descriptions say, needs no list that a new command could
slip past, and does not stop a map's machines when their builder leaves. The writer's rights would do that, and a saved world
does not say who the writer was.

1. `CommandSource::stored_command` is the only source of command blocks, and the one for minecarts that carry one. The runner
   lowers any other source it is given to `gamedirectors`, so `/op`, `/deop`, `/permission` and `/stop` are refused.
2. Placing, opening, editing and **breaking** these blocks takes level `operator`, not a custom player with operator commands:
   that player's rights end with its session, a stored command stays. It also takes creative, being alive and not kicked, and
   it is asked for every packet.
3. A stored command comes into the world by an edit, an operator's `/clone` or `/structure`, or the saved world. Never from an
   item: a placed block starts blank, whatever its item carries.
4. The commands of one tick are bounded: all chains share `maxCommandChainLength` steps (at most BDS's default, 65535), a block
   runs once a tick, and chains are walked in a loop. At most 10,000
   blocks start in a tick; the rest go first in the next.

### Consequences

- Good, because one place decides what a stored command may do, for blocks and for minecarts.
- Good, because the world's owner decides by the operators it names, and nobody else can gain by a block.
- Bad, because an operator's command blocks keep running after a `/deop`. `commandBlocksEnabled` stops them all.
- Bad, because a custom player who may run operator commands on BDS may be allowed more there: which of the two BDS asks for is
  not measured.

### Confirmation

`crates/unastar/src/server/game/operator_blocks/tests/hostile.rs` has a test for each way in; `review-change` asks for one with
every new way to write or run a stored command.
