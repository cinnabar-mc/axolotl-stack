# What BDS 1.26.71 does differently from 1.26.51

Measured on 2026-12-26, plain BDS, black-box: what clients were sent and what the saved worlds hold. "Both" means the same scene was
played on 1.26.51 the same day with the same scripts. How to join it: [nethernet-bds-1.26.71.md](nethernet-bds-1.26.71.md).
Recordings: `crates/bds-extractor/captures/1.26.71/`.

## Actor flags: two are appended, none moved

`tools/bds-sweep/actor_flags.py` compares the flags bit by bit. Flags 0-63 are actor data 0, 64-127 are 92, from 128 on they are **139**
(also sent by 1.26.51, always 0 there).

- `AddActor` of the 112 actors both versions summon (`capture.py`): 25 different flags are set alike on both, up to number 127.
- Actors in known states (`scripts/actor-states.txt`), alike on both: on fire 0, invisible 5, powered 9, ignited 10, baby 11, tamed 28,
  crossbow loaded 27, sheared 31. Not shown: sitting (the scene's camel never set 24) and a sneaking player.
- New: **132**, worn armour is hidden (below). 131 was never set in these recordings.
- Seven actors lost flag 127 (legacy friction) between the versions; two runs of 1.26.51 have it, one of 1.26.71 does not: evoker, ocelot,
  phantom, pillager, shulker, vindicator, wither skeleton. How they move now is not measured.
- Every `AddActor` and `AddPlayer` has one actor data more, 142 (0 in all of them); a player's has 141 (2) too. We send both.

## Hidden armour

`PlayerToggleArmorVisibilityRequest` (packet 364, one bool), `scripts/armor-visibility.txt`; once.

| What happens | The player and everybody who sees it get |
|---|---|
| asks to hide while game rule `invisibleArmor` is off (the default) | nothing |
| the rule is switched on | `GameRulesChanged` alone |
| asks to hide while it is on | `SetActorData` with 139 = 16 (flag 132), 33 ms later |
| asks again | nothing |
| changes armour while hidden | `MobArmorEquipment` as ever, with every piece |
| somebody comes to see the player | `AddPlayer` with 139 = 16, and the armour as ever |
| the rule is switched off | `GameRulesChanged`, then `SetActorData` with 139 = 0 |
| the rule is switched on again | `GameRulesChanged` alone: the player's wish is forgotten |

So the server hides nothing itself: clients are told the armour and not to draw it.

## The join

| Packet | New or changed |
|---|---|
| `NetworkSettings` | the SCTP recovery profile is `Default` (0) |
| `ResourcePackStack` | the editor pack types are absent; the bool that was there is gone |
| `StartGame` | `managed_chat` and `editor_level_migration_version` are new; 125 block definitions instead of 98; `can_dampen_vibrations` and `can_occlude_vibrations` are gone from the wool slabs and stairs |
| `PlayerList` | `play_fab_id` stands in the entry, no longer in the skin; empty offline |
| `LevelChunk` | the new bool (client biome update) is false |
| `JigsawStructureData` | every jigsaw has `on_placed`, an empty string |
| `GameRulesChanged` | 40 rules, new `invisibleArmor` |
| `ItemRegistry` | 2,109 items instead of 2,076, none gone |
| `BiomeDefinitionList` | 90 biomes, new `ice_caves`; eight biomes have the tag `spawns_cold_variant_frogs` in addition |
| `AvailableActorIdentifiers` | new `frostbite` and `ice_ball` |
| `CraftingData` | shaped 1,240 (1,217), shapeless 2,099 (2,068), potion mixes 216 (210) |
| `AvailableCommands` | no new command; `/locate` 4 overloads (2), `/time` 12 (4) |

`DimensionData` was not sent. No `ClientboundDataStore` came in any of these sessions, so its values are not known.

## level.dat of a fresh world

Flat world, seed 12345, made by each version. The storage version (10, in the header and as `StorageVersion`) and `WorldVersion` (1)
are the same.

| Key | 1.26.51 | 1.26.71 |
|---|---|---|
| `NetworkVersion` (int) | 2193 | 2259 |
| `InventoryVersion` (string) | `1.26.51` | `1.26.71` |
| `lastOpenedWithVersion` (list of int) | 1, 26, 51, 1, 0 | 1, 26, 71, 1, 0 |
| `MinimumCompatibleClientVersion` (list of int) | 1, 26, 50, 0, 0 | 1, 26, 70, 0, 0 |
| `BiomeOverride` (string) | `minecraft:minecraft:` | empty |
| `editorLevelMigrationVersion` (int) | - | 0 |
| `invisiblearmor` (byte) | - | 0 |

In the database there is one record more, `poi_types`.

## Blocks that show their neighbours

`tools/bds-sweep/connections.py`, read from the saved world, two runs alike: 63 cases built with `/setblock`
(`blocks/connections-setblock.json`), 12 clicked into place by a player (`blocks/connections-clicked.json`).

Redstone dust (`redstone_north` ... `none`, `side`, `up`):

- It works out its arms when it is placed and whenever one of its six neighbours changes, and when dust one step up or down beside
  it is set or goes: the lower one then turns to `up`, or back. Another block there was not tried.
- One connection shows as a line through it: dust with dust in the east has `side` in the east and west. A connection to dust on the
  block beside it is `up` on that side.
- Without any connection it depends on the way: placed by a player, and after any neighbour's change, all four are `side`; right after
  `/setblock` all four are `none`.
- It connects to: dust, torch, lever, redstone block, target, daylight detector, pressure plate, piston, comparators from every side,
  repeaters along their axis, the output side of an observer. Not to: lamp, chest, dispenser, powered rail, trapdoor, repeaters from
  the side, the other sides of an observer, stone.
- `/setblock` of the upper of two dusts last leaves the upper with four `none`; a player's upper dust shows the way down.
- A click on a dust with an empty hand changed nothing.

Repeaters have a state for being locked, 1 while a powered repeater or comparator points into their side, 0 otherwise and again
when that loses its power. Beside each other they show nothing.

Scaffolding: `bottom` 1 where it hangs over nothing (stability 1 to 6 along a bridge), 0 on the ground and on other scaffolding; a
block put under it makes it 0 with stability 0, and taking that away 1 again.

Fire: on the ground every side is 0, also beside planks; fire that clings to wool in the east has 1 in the east.

Chorus plants: 1 towards chorus plants, flowers, and the end stone below; not towards end stone beside them. They follow when an
arm is taken away.

## For whoever builds it: the changes with their numbers

**Haste and Mining Fatigue.** Ticks from the hit to the break, three trials each, all alike (`sweep.py mining --variants effects`):

| Block, by hand | Effect | 1.26.51 | 1.26.71 | Speed now |
|---|---|---|---|---|
| stone | Haste I | 104 | 124 | 1.2 |
| stone | Haste II | 75 | 107 | 1.4 |
| stone | Haste III | 54 | 93 | 1.6 |
| dirt | Mining Fatigue I | 71 | 49 | 0.3 |
| dirt | Mining Fatigue II | 340 | 166 | 0.09 |

So Haste is 1 + 0.2 a level and Fatigue 0.3 to the power of the level. On 1.26.51 each level counted 1.2 times more for Haste
and 0.7 times for Fatigue on top. The crack a viewer sees (`LevelEvent` 3600, 3602) follows: dirt by hand with Haste II 6116, was 8807.

**Sounds of thrown things** (`LevelSoundEvent`, which names its sound): for a snowball, egg, ender pearl, bottle o' enchanting,
wind charge, splash and lingering potion.

| | 1.26.51 | 1.26.71 |
|---|---|---|
| `throw` | before the projectile's `disappeared`; actor `minecraft:player` | after its `disappeared`; actor is the projectile |
| a snowball, egg or pearl hits | `undefined`, no actor, unique id -1 | `undefined`, the projectile and its unique id |
| a splash potion or bottle o' enchanting breaks | `glass`, no actor | `land`, the projectile and its unique id |

**`/time`** (successful unless said):

| Command | 1.26.51 | 1.26.71 |
|---|---|---|
| `/time set 1000` (also `day` and the like) | `commands.time.set`, `1000` | `commands.time.clock.set`, `minecraft:overworld`, `1000` |
| `/time add 100` | `commands.time.added`, `100` | `commands.time.clock.added`, `100`, `minecraft:overworld`, `6100` (the new time) |
| `/time set -5` | `commands.time.set`, `-5` | fails: `commands.time.clock.num.tooSmall`, `0` |

**Window 124**: `InventoryContent` has 57 slots, was 54; the three new ones were empty in every scene. What they hold is not known; the
stonecutter has packets of its own since 1.26.60.

**Sound events**: the number of the heartbeat (actor data 126) is 620, was 614, so six events were put in before it. Everything else names its
sound, so no other number moved on the wire. Which six is not known: the server sent none of them.

## Ten scenes of 1.26.51, played again

Each scene ran on 1.26.51 (the eight with clients twice, to tell chance from change) and on 1.26.71 at the same time, with the same
script. What only luck explains (which mob spawned where) is left out.

| Area | Scene | Alike | What differs |
|---|---|---|---|
| Mobs | `AddActor` of 112 actors | 108; the other four are three babies and a rabbit's colour | data 126 (the heartbeat's sound) is 620, was 614: six sound events were put in before it. Flag 127 of seven mobs, see above |
| Blocks | `breaking.txt` | everything but one | **Haste II digs dirt 1.4 times as fast, no longer 2.016 times** (crack speed 6116, was 8807): 1 + 0.2 a level is left, the extra 1.2 for each level is gone |
| Items | `buckets-eggs.txt`, `containers-flint.txt` | all | fire has its new states |
| Combat | `spears.txt` | all | |
| Projectiles | `throwables.txt` | all but the sounds | the `throw` sound names the projectile, not the player; a splash potion or bottle that breaks sends `land` from the projectile, not `glass` |
| Player | `sleeping.txt`, `elytra.txt` | all but one answer | window 124 has 57 slots, was 54 (in every scene). A new actor data 141 (2) comes with a player's whole data |
| Commands | `command-script.txt`, 908 lines | 888 of the 903 that 1.26.51 answers alike twice | `/time set` and `/time add` answer `commands.time.clock.set` / `.added` with the clock's name; `/time set -5` is refused; `/gamerule` lists `invisibleArmor`; `/gametest runset` no longer names the tag |
| Dimensions | `frames`, `travel` | all blocks; the packets in the same order | |
| World, Nether and End | `terrain`, seed 12345 | 15.7 million blocks, 327 answers of `/locate` | only the new states of fire and chorus |
| World, Overworld | 58 columns of seed 12345 | away from ice caves 6,279 blocks differ; two worlds of 1.26.51 differ in 4,381 | **ice caves** (biome 196) replace deepslate and stone by packed ice and calcite in 10 columns. Whether ore and clay moved a little elsewhere is open |

The Endstone sweeps run as well, with Endstone 0.11.18 (`BDS_VENV`): `armor-slots` over 2,108 items took 17 s, and the 2,075 known items
go into the same slots as before.
