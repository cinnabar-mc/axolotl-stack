# Protection: which glitches and cheats work

<!-- Made from crates/unastar/src/protection/register.rs. Do not edit: change the register and run
`cargo test -p unastar --lib write_the_protection_page -- --ignored`. -->

BDS has glitches that players use, and it takes some things from modified clients. `[gameplay]` in
`unastar.toml` decides which of them work in a world:

```toml
[gameplay]
rules = "bedrock"          # BDS 1.26.51; "java" is planned
protection = "standard"    # "vanilla", "standard" or "competitive"
exceptions = []            # e.g. ["allow:fast_breaking", "block:air_breaking"]
on_violation = "correct"   # "correct", "log" or "kick"
```

| `protection` | What it means |
|---|---|
| `vanilla` | Exactly what BDS does, its confirmed glitches included |
| `standard` (default) | BDS's game without duplications and without what only a modified client can do |
| `competitive` | Also without glitches that give an edge, and judged tighter than BDS does |

`exceptions` treats single entries of the tables below otherwise than the tier does: `allow:<name>` or
`block:<name>`. An unknown name stops the start. The server logs the tier and the exceptions when it
starts, and warns about exceptions that change nothing.

A client that does something closed always gets the right result: its block back, its place corrected, its
hit ignored. `on_violation` is what follows besides that: nothing, a line in the log, or a kick for a client
that goes on. How much is borne before a kick is our choice; honest clients on bad connections were not measured.

**`"kick"` is not recommended yet.** It is only as good as the judge, and for `false_position` the judge still
corrects honest players in some movements (65 of 276 measured scenarios). Until those are gone, use `"log"` and
look at the lines yourself. A position is not counted for up to 2.5 seconds, by the measured round trip, after
the server pushed or moved the player, it mounted or got off, its effects changed, or a block beside it did. A
cheater can use that time, but is corrected in it like at any other. `fast_breaking` counts against real time, so
a server that falls behind blames nobody.

`block_breaking`, the setting before this one, is still read: `"bds"` is
`exceptions = ["allow:fast_breaking", "allow:air_breaking"]`, and `"guarded"` blocks both.

## What no setting opens

These are not in the register. They are closed in every tier, and no exception names them:

- operator rights and every other permission, and running commands as somebody else;
- the commands BDS hides, which tell what a player carries, where it is and which account it has: they are
  the console's, and operators are refused too. BDS 1.26.71 has a way around that, which this server closes:
  a client that calls its request a program's (`automationplayer`) reads the inventory of any player, as a
  visitor and with cheats off, and an operator's commands then run with cheats off and unseen by the others;
- the limits on memory, on packets and on their sizes, which keep one client from stalling or stopping the
  server;
- malformed data: an unreadable packet, a position that is not a number, an unknown item;
- duplications that need the server to crash or to save half of something, and one account playing twice.

A duplication that only this server has and BDS does not is a bug: it is fixed and gets no entry.

## Glitches of BDS

Each was recorded on BDS. A server that wants one opens it by its name: `exceptions = ["allow:bundle_dropper_duplication"]`. Where it is closed, no item is made and none is lost.

| Name | What a player does | `vanilla` | `standard` | `competitive` | BDS 1.26.51 | Record |
|---|---|---|---|---|---|---|
| `bundle_dropper_duplication` | Take the items out of a bundle a second time, in the window of the dropper that has just passed it into a container | open | closed | closed | gives each stack of the bundle once more to a player who had the dropper open, minutes later too; not when a hopper took the bundle or it fell to the ground | [player.inventory](../parity/systems.toml) |
| `border_shearing` | Shear one mob again and again with a dispenser in the last chunk that ticks, the mob in the loaded chunk beside it | open | closed | closed | gives wool, mushrooms or a pumpkin at every shot and wears the shears by 1; the mob is sheared once, when its chunk ticks again | [world.chunk_ticking](../parity/systems.toml) |
| `clone_duplication` | Move a campfire or decorated pot that holds something with `/clone ... move` (operators only) | open | closed | closed | drops what it holds and keeps it in the copy too; a pot's copy is empty with `replace` | [clone](../parity/commands.toml) |

## Checks on modified clients

Only a modified client does these. What is always closed has no switch: its entry is there for `on_violation`.

Never logged and never a reason for a kick under their own names, because honest players do the same or another entry counts them (`locked_offers` as `false_item_requests`): `air_breaking`, `locked_offers`, `early_use`.

| Name | What a player does | `vanilla` | `standard` | `competitive` | BDS 1.26.51 | Record |
|---|---|---|---|---|---|---|
| `fast_breaking` | Break blocks faster by sending inputs faster than real time | open | closed | closed | counts every input as progress, however many arrive in a tick | [player.block_breaking](../parity/systems.toml) |
| `air_breaking` | Go on breaking the air of a broken block, so that a block put there breaks at once | open | closed | closed | keeps the progress of a position while its block changes | [player.block_breaking](../parity/systems.toml) |
| `false_position` | Report a position the player cannot have reached: too fast, flying, through a wall, or on the ground while it falls | closed | closed | closed | simulates every input itself and corrects a client that is too far off | [player.movement](../parity/systems.toml) |
| `locked_offers` | Buy an offer of a level the villager has not reached, for its full price | open | closed | closed | sells every offer to a client that asks; only the client's screen locks them | [crafting.trading](../parity/systems.toml) |
| `distant_blocks` | Break, use or place blocks out of reach (over 5 blocks away, 6 in creative) | closed | closed | closed | not measured | [player.block_placing](../parity/systems.toml) |
| `distant_hits` | Hit players or mobs out of reach, or from a place the attacker is not at | closed | closed | closed | refuses hits on a player over 6.7 blocks away (12 in creative), and ones from over 6 blocks beside the attacker | [player.combat](../parity/systems.toml) |
| `false_item_requests` | Ask to move, craft or take items the player does not have or may not touch | always closed | always closed | always closed | refuses the whole request and changes nothing | [player.inventory](../parity/systems.toml) |
| `relay_flood` | Flood the players nearby with chat, emotes, arm swings and other relayed packets | always closed | always closed | always closed | not measured | [EmotePacket](../parity/protocol.toml) |
| `distant_use` | Use mobs, mounts, leads, lecterns or crafters out of reach, or pick a block or mob from afar | always closed | always closed | always closed | not measured | [player.combat](../parity/systems.toml) |
| `early_use` | Finish eating, or hit with an item, before its time is over | always closed | always closed | always closed | not measured | [player.hunger](../parity/systems.toml) |

## Checks that are not built yet

The columns say what the tiers will do. Until then the server does what BDS does in every tier, and `block:` changes nothing.

| Name | What a player does | `vanilla` | `standard` | `competitive` | BDS 1.26.51 | Record |
|---|---|---|---|---|---|---|
| `long_hits` | Hit a player from farther than an unmodified client can, but near enough for BDS | open | open | closed | takes hits from up to 6.7 blocks, whatever the attacker looks at and through walls | [player.combat](../parity/systems.toml) |
| `drifting_position` | Gain a little ground with every input by reporting positions just within what BDS takes | open | open | closed | takes a reported position within 0.1 blocks of its own on each axis | [player.movement](../parity/systems.toml) |

## Glitches that are not built yet

Questions to BDS, not facts: nobody has measured whether BDS has them. The columns say what the tiers will do with one that is confirmed. Until then no setting changes anything.

| Name | What a player does | `vanilla` | `standard` | `competitive` | BDS 1.26.51 | Record |
|---|---|---|---|---|---|---|
| `piston_duplication` | Double rails, carpets, sand, TNT or coral fans that a piston pushes in the tick they break or fall | open | closed | closed | not measured | [D1](../research/technical-behaviours-to-confirm.md) |
| `portal_duplication` | Double falling blocks in End or Nether portals | open | closed | closed | not measured | [D2](../research/technical-behaviours-to-confirm.md) |
| `leaving_duplication` | Double items by moving them in the tick a player leaves, dies or changes dimension | open | closed | closed | not measured | [D3](../research/technical-behaviours-to-confirm.md) |
| `container_duplication` | Double items in a container that goes while its window is open, or that two players use | open | closed | closed | not measured | [D4](../research/technical-behaviours-to-confirm.md) |
| `hopper_duplication` | Double a stack that hoppers, hopper minecarts or droppers move in one tick | open | closed | closed | not measured | [D5](../research/technical-behaviours-to-confirm.md) |
| `mount_duplication` | Double what donkeys, llamas or chest boats carry when they die or travel with their inventory open | open | closed | closed | not measured | [D6](../research/technical-behaviours-to-confirm.md) |
| `double_use_duplication` | Take a saddle, armour, wool, a bowl or a bucket twice with two clicks or two players | open | closed | closed | not measured | [D7](../research/technical-behaviours-to-confirm.md) |
| `copy_duplication` | Copy books, maps, bundles or shulker boxes with their contents by crafting, loom or cartography requests | open | closed | closed | not measured | [D9](../research/technical-behaviours-to-confirm.md) |
| `potion_duplication` | Keep a potion of harming, or its bottle, by dying of it | open | closed | closed | not measured | [D14](../research/technical-behaviours-to-confirm.md) |
| `mob_pickup_duplication` | Double a block two endermen take, or an item two mobs pick up, in one tick | open | closed | closed | not measured | [D19](../research/technical-behaviours-to-confirm.md) |
| `distant_containers` | Go on using the window of a container after walking away from it | open | open | closed | not measured | [D13](../research/technical-behaviours-to-confirm.md) |
| `zero_tick_farm` | Grow plants at once by moving the block under them away and back | open | open | closed | not measured | [R9](../research/technical-behaviours-to-confirm.md) |
