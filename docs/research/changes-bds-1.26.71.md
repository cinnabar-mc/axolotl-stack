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
- Every `AddActor` has one actor data more, 142 (0 in all of them).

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

- It works out its arms when it is placed and whenever one of its six neighbours changes. A change at a dust one step up or down is no
  such change: that dust stays as it was.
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
