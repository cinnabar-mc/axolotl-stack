# Evokers, vexes, pillagers, ravagers, witches and raids on BDS 1.26.71

Measured on 2026-12-26 on plain BDS 1.26.71 (protocol 2259), black box: a behaviour pack of commands and the public script API reads every
entity once a tick (`tools/bds-sweep/technical.py`), a scripted client keeps what it is sent, and the saved world is read after the stop.
Every group was played at least twice on fresh worlds, but `roars` and `vex_owner` once.
Whose blow fires what and how many vexes an evoker suffers comes from the arenas of `tools/bds-gametest`. The tables unastar's tests read are made by `tools/bds-sweep/illager_fixture.py`.

| Group (`tools/bds-sweep/technical/scenarios/`) | Table |
|---|---|
| `evokers`, `wololo` | `crates/unastar/src/entity/mob/ai/testdata/bds-1.26.71-evoker.json`, `…-vex-water.json` |
| `pillagers`, `holding`, `patrols` | `…/bds-1.26.71-pillager.json` |
| `witches` | `…/bds-1.26.71-witch.json` |
| `roars` | `…/bds-1.26.71-ravager.json` |
| `hurts` (`tools/bds-gametest/scenarios/`) | `…/bds-1.26.71-hurts.json` |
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
| The vex cap | counted once before three come: seven and three are ten | each vex by itself |
| Blue sheep | any of those within 16 blocks, through walls, with `mobGriefing` off too | the nearest, never without `mobGriefing` |
| A step's sound | when the cast begins and again when the step comes | when the step comes |
| A vex in water | `v = 0.8 v - 0.02` and 0.04 up in most ticks | only the 0.04 |
| Loading a crossbow | `USINGITEM` and the share loaded, of 127, each tick; then `CHARGED`. No `CHARGING` | `CHARGING`, no share until it is full |
| Loaded to shot, shot to shot | 21 and 46 ticks | 23 and 49 |
| The shot's sound, a piglin's too (heard in `crossbow_sounds`, a run that is not committed) | `shoot` | `crossbow.shoot` |
| A follower farther than 5 blocks from its captain | walks 47 blocks toward where the captain stood, past it, and turns when it leaves the 5 blocks again or is at the end | goes to the captain and stops |
| A captain's way | sets out diagonally (nine of ten), then by turns diagonally and along an axis; what makes it turn is not known | straight at the place |
| A witch's look for a drink | every 6 ticks, counted anew from 5 ticks after each drink | every 6 ticks of its age |
| Holding ground | the target must have been farther than 10 blocks first; its kind within 8 blocks of the box hear of it, whether they have a target or not | any target within 10; only those without a target |
| A roar at a creative or spectator player | throws it like anybody, 1.2 along and 0.4 up, without damage | nothing |
| A witch's throw | starts 1.15 before and 1.415 above its feet, at 0.525 of its target's height less 0.09 (fitted to 151 throws, 0.002 off at most) | 1.0 and 1.71, at the middle |
| What `on_hurt` answers to | only a player's hit, like `on_hurt_by_player`: a blow, an arrow, a snowball, an egg, TNT the player lit, Thorns; not a golem's blow, a skeleton's arrow, a snow golem's snowball, a fall, fire, water or TNT lit by redstone (pillager and blaze, the two that have it) | any hit |
| Where a wave stands | from the middle of the village's bounds (its first bed) straight out, 6 to 26 blocks beyond their side | 52 to 72 blocks from the middle |

What agreed: the shape, number and delays of rings and lines; 6 magic damage that armour does not lower and Resistance does; a reach of 0.2 beside
the fang's box and none above or below; ground sought from one above the higher to one below the lower of evoker and target (BDS looks at both
again for each fang, but keeps the direction); ladders and webs do nothing to a vex that has not begun to fly (its flight through them was not recorded); the roar's 4 blocks from box to box, also through a wall; the
horns' reach (3.0 blocks yes, 3.05 no for a villager); 33 ticks a drink, 61 between a witch's throws; jumps every
20 to 69 ticks for thirty seconds of celebration; `Johnny` from `/summon` or a tag but not from a script, and not `johnny`.

## A place on the edge of a block

BDS reckons places in single precision. The third fang of a line begun in the middle of a block falls on 3.0 exactly and stands at 3 in most casts
and at 2 in others, by the last bit of the direction. Ours takes the higher block always, which is one of the casts recorded for every scene.

## How BDS saves a raid

`VILLAGE_<dimension>_<id>_RAID`, a compound `Raid`: `GameTick` long, `GroupNum` byte (waves that came, less one), `NumGroups` byte, `NumRaiders`
byte, `Raiders` list of long (unique ids), `SpawnFails` byte, `SpawnX`, `SpawnY`, `SpawnZ` float (the last wave's place), `State` int (3 while a
wave fights), `Status` int (0), `Ticks` long (in this state), `TotalMaxHealth` float. The raiders are also in the third list of the village's
`DWELLERS`. Other states than a fighting wave were not saved.

## How BDS saves whose vex it is

`OwnerNew`, a long with the evoker's `UniqueID`, in the vex's record; the same after a restart and another save (`vex_owner`, six vexes of two
evokers).

## An event that adds a group again

`wololo` adds a component group the red sheep keeps when a script dyes it blue again. BDS turned such a sheep red 16 times of 16, so adding a group
again sets its components again. Ours takes a repeated addition for nothing (`entity/definition/stack.rs`), for all mobs.

## A snowball at a pillager and a blaze

Thrown by a simulated player from its hand, three times each: 3 damage to the blaze, 0 to the pillager, and `on_hurt` and `on_hurt_by_player` fired once each
on both, in the tick of the hit. An egg does 0 to both and fires both. A snow golem's snowball does the same damage and fires neither. A snowball "without damage" is still
a hit; what counts is whose it is. Whether such a hit also counts for a kill or makes the mob turn on the thrower was not looked at: the pack's default
(`set_last_hurt_requires_damage`) says no, and ours follows it.

## Not answered

- How often Thorns fires `on_hurt`. Each piece of armour strikes by itself on BDS, sometimes two in one tick and both in full; ours strikes once with the
  strongest. Two ticks with one strike of Thorns brought three events, not two. The event only adds what is there already.
- **Where plants stand in their cells.** 48 poppies, dandelions, grasses and ferns were found from the west and the north by a ravager pushed up to
  them (`plants` in the ravager table). They lie within a quarter of a block of the middle, but not where Java Edition's hash of the place puts them.
- Whether those who hear of a target without having one take it: a pillager in a closed room had found the villager by itself.
- When a patrol comes by itself: with the vanilla rule's clock set to seconds and its world age to none or one minute (`patrols_come`), 175 and 75
  seconds of night brought hundreds of other monsters and no pillager on any difficulty.
- How long a raid lasts at most, and what one does that finds no place.
