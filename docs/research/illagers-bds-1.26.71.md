# Evokers, vexes, pillagers, ravagers, witches and raids on BDS 1.26.71

Measured on 2026-12-26 on plain BDS 1.26.71 (protocol 2259), black box: a behaviour pack of commands and the public script API reads every
entity once a tick (`tools/bds-sweep/technical.py`), a scripted client keeps what it is sent, and the saved world is read after the stop.
Every group was played at least twice on fresh worlds. The tables unastar's tests read are made by `tools/bds-sweep/illager_fixture.py`.

| Group (`tools/bds-sweep/technical/scenarios/`) | Table |
|---|---|
| `evokers`, `wololo` | `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.71-evoker.json`, `…-vex-water.json` |
| `pillagers`, `holding`, `patrols` | `…/bds-1.26.71-pillager.json` |
| `witches` | `…/bds-1.26.71-witch.json` |
| `roars` | `…/bds-1.26.71-ravager.json` |
| `raid_rings` | `crates/unastar/src/entity/mob/raid/testdata/bds-1.26.71-waves.json` |

## What differed from what we assumed

| Question | BDS 1.26.71 | We had (mostly Java Edition's) |
|---|---|---|
| When a fang bites | 2 ticks after it rose, once | 8 ticks |
| How long a fang stands | 10 ticks, though its viewers are told the authored 22 | 22 ticks |
| Where fangs and vexes stand | at the **corner** of the block their place falls in, turned south | at the exact place, turned along the line |
| Whom a fang spares | the illager family; it bites another's or its own evoker's vex, a witch, a ravager. A fang of nobody's bites illagers too | its evoker, illagers, its evoker's vexes |
| Sounds of a fang | `throw` and `fang` with the bite | `fang` as it rises |
| Where vexes stand | on the ground, found as for fangs | at the evoker's feet |
| Cooldown of a spell | one for all spells of the goal, from the end of a cast or from when it was broken off: 140 ticks from fangs to fangs, 220 to vexes, 361 from vexes to fangs | each spell its own, from the start |
| The vex cap | counted once before three come: six and three are nine | each vex by itself |
| Blue sheep | any of those within 16 blocks, through walls, with `mobGriefing` off too | the nearest, never without `mobGriefing` |
| A step's sound | when the cast begins and again when the step comes | when the step comes |
| A vex in water | `v = 0.8 v - 0.02` and 0.04 up in most ticks | only the 0.04 |
| Loading a crossbow | `USINGITEM` and the share loaded, of 127, each tick; then `CHARGED`. No `CHARGING` | `CHARGING`, no share until it is full |
| Loaded to shot, shot to shot | 21 and 46 ticks | 23 and 49 |
| The shot's sound | `shoot` | `crossbow.shoot` |
| A follower farther than 5 blocks from its captain | walks 47 blocks toward where the captain stood, past it, and turns when it leaves the 5 blocks again or is at the end | goes to the captain and stops |
| A captain's way | diagonal while its place lies off on both axes | straight at the place |
| Holding ground | the target must have been farther than 10 blocks first; its kind within 8 blocks of the box hear of it, whether they have a target or not | any target within 10; only those without a target |
| A roar at a creative or spectator player | throws it like anybody, 1.2 along and 0.4 up, without damage | nothing |
| A witch's throw | starts 1.15 before and 1.415 above its feet | 1.0 and 1.71 |
| Where a wave stands | from the middle of the village's bounds (its first bed) straight out, 6 to 26 blocks beyond their side | 52 to 72 blocks from the middle |

What agreed: the shape, number and delays of rings and lines; 6 magic damage that armour does not lower and Resistance does; a reach of 0.2 beside
the fang's box and none above or below; ground sought from one above the higher to one below the lower of evoker and target (BDS looks at both
again for each fang, but keeps the direction); ladders and webs do nothing to a vex; the roar's 4 blocks from box to box, also through a wall; the
horns' reach (3.0 blocks yes, 3.05 no for a villager); a witch's look for a drink every 6 ticks, 33 ticks a drink, 61 between throws; jumps every
20 to 69 ticks for thirty seconds of celebration; `Johnny` from `/summon` or a tag but not from a script, and not `johnny`.

## A place on the edge of a block

BDS reckons places in single precision. The third fang of a line begun in the middle of a block falls on 3.0 exactly and stands at 3 in most casts
and at 2 in others, by the last bit of the direction. Ours takes the higher block always, which is one of the casts recorded for every scene.

## How BDS saves a raid

`VILLAGE_<dimension>_<id>_RAID`, a compound `Raid`: `GameTick` long, `GroupNum` byte (waves that came, less one), `NumGroups` byte, `NumRaiders`
byte, `Raiders` list of long (unique ids), `SpawnFails` byte, `SpawnX`, `SpawnY`, `SpawnZ` float (the last wave's place), `State` int (3 while a
wave fights), `Status` int (0), `Ticks` long (in this state), `TotalMaxHealth` float. The raiders are also in the third list of the village's
`DWELLERS`. Other states than a fighting wave were not saved.

## Not answered

- **Where plants stand in their cells.** 48 poppies, dandelions, grasses and ferns were found from the west and the north by a ravager pushed up to
  them (`plants` in the ravager table). They lie within a quarter of a block of the middle, but not where Java Edition's hash of the place puts them.
- **Hits that do no damage or have no attacker.** A calm follower took its weapon up after a player's blow, not after a snowball of a player's, of a
  villager's or of nobody's, nor after a point of damage by a villager or by nobody. What fires `on_hurt` at all was not found.
- Whether seven vexes keep an evoker from summoning (six casts, none of vexes; one in six by chance).
- Whether those who hear of a target without having one take it.
- How long a raid lasts at most, and what one does that finds no place.
