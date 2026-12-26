# From the game data of 1.26.51 to that of 1.26.70

Sources: Mojang's samples `v1.26.50.4` against `v1.26.70.3`
(`python crates/unastar-data/tools/pack_changes.py v1.26.50.4 v1.26.70.3` prints every field) and protocolgen's
native tables of both releases. What the dedicated server 1.26.71 does is in
[changes-bds-1.26.71.md](changes-bds-1.26.71.md). `crates/unastar-data/tests/recorded_join.rs` compares our items, biomes and
block definitions with its recorded join: all are the same.

## The packs

117 files are new, none is gone, 165 changed. (Meaning is what the fields say, not what was seen in play.)

| Kind | New | Changed, and what it means for play |
|---|---|---|
| Blocks | 27: calcite, polished calcite, polished calcite bricks, packed ice bricks and snow bricks with their slabs, stairs and walls, a calcite pillar, chiseled packed ice, chiseled soulshale | Slabs and stairs of wool sound like a guitar under a note block, those of concrete like a bass drum. How wool dampens vibrations moved to a component: no change |
| Items | ice ball, icicle, ice crystal | none |
| Recipes | 54: the blocks above at the crafting table and the stonecutter (snow is not cut), potions of freezing (awkward and an ice ball; redstone makes it long) | none |
| Loot | 27 block tables (every new block gives itself), 2 of frostbite | Red shrubs and shelf mushrooms can be lost to an explosion. Ancient cities can hold chiseled soulshale, igloos the disc "flurry" (3 in 10) |
| Trades | none | The wandering trader can sell 2 icicles for 1 emerald, an ice crystal for 2 |
| Biomes | ice caves | Eight cold biomes are tagged for cold frogs, which the frog reads instead of a list of its own |
| Spawn rules | frostbite: ice caves and other frozen places | Zombies, spiders, skeletons and strays have rows of their own for ice caves; polar bears stay out |
| Mobs | frostbite, ice ball | below |

Mobs whose play changes:

- Zombies and husks in powder snow turn: a zombie into a frostbite, a husk into a zombie. A drowned turns into a
  zombie. Leather armour stops it, for a skeleton too.
- A guardian hits for 6 instead of 5, an elder guardian for 8.
- 18 kinds, undead and cold ones, are immune to the new effect `freezing`; 14 of them do not freeze in powder snow any more either.
- Mobs that pick things up leave wolf, horse and nautilus armour.
- Evokers, ocelots, phantoms, pillagers, shulkers, vindicators and wither skeletons lose the old friction: their documents
  moved from before format 1.26.20, which is what gives a mob the flag. Ours goes by the same version.
- A sulfur cube that ate blue ice becomes a cold one: it lays a circle of frosted ice.
- The ghast's fireball does not light the ground where it hits (`catch_fire`, `spread_fire` are off).
- A lamb starts out white (`entity_born`); an adult horse is 1.4 by 1.6; one sits lower on a cushion; a strider's rider gets off where
  they look and the strider makes no sound of panic; an enchanted golden apple heals a horse under its new name.
- Goals changed places: foxes, llamas, ocelots and nautiluses follow food a step later than before.
- Pillagers and vindicators follow their captain by another goal (`behavior.follow_target_leader`). We run it as the old one.

The rest is another spelling: ranges as `{min, max}`, seats and sounds as lists, `attack_range` for `attack_radius`.
Mojang published the schema of 30 components whose body we had written by hand. Every default we had listed as
provisional is the published one.

## Block states

Of 1,507 blocks 30 are new, none is gone. Six blocks have other states, all since 1.26.60, found by comparing the two
palettes; for every other block both have the same states. All other states only moved to other numbers.

| Block | States | New in the state | What an old one becomes when it is loaded |
|---|---|---|---|
| `redstone_wire` | 16 → 1,296 | `redstone_<side>`: none, side, up | from the neighbours: where its power goes, as measured on 1.26.51 |
| `fire` | 16 → 512 | `minecraft:connection_<side>`, up too | from the neighbours: the fuel it hangs on |
| `chorus_plant` | 1 → 64 | `minecraft:connection_<side>`, up and down too | from the neighbours: chorus, and end stone below |
| `scaffolding` | 16 → 32 | `bottom` | from the neighbours: held from the side, no scaffolding below |
| `unpowered_repeater`, `powered_repeater` | 16 → 32 | `locked` | no; the circuit locks it in its next update |

Fences, panes and stairs had theirs in 1.26.51 already. The version number of the states did not change.
`disc_press` was in 1.26.60 only; a world with one keeps it as an unknown block.

Also different: ice and frosted ice take 1 of the light that passes, not 3, and frosted ice pushes items out.

## What there is no table for

| Missing | We use |
|---|---|
| A block's material (liquid, stops rain, blocks motion), an item's use animation: gone from the native tables since 1.26.60 | 1.26.51's for what existed then; the pack's for its new blocks; for `brittle_ice`, `ice_crystal` and `icicle` an older block's, unmeasured (`data/overrides/block_materials.json`) |
| Creative inventory, recipes and potions, actor list | the recorded join of 1.26.71 |
| Commands, game rules, `/help`, `/give` | the 1.26.51 recordings, under that name |

## Ingredients name their data value

An ingredient that fixes a data value has it in its name on the wire too (`minecraft:oak_planks:0`): every one of the 5,977 in the
recorded recipes, and none that takes any value. 1.26.51 sent the name alone.

## Still to ask the dedicated server

1. Does an observer see an arm of dust change? In which tick is a repeater locked?
2. The six blocks above in a world saved by 1.26.51: what does the server make of them when it loads it?
3. Fire under planks with nothing beside it.
4. Rain on, water into and a piston against brittle ice, an icicle and an ice crystal.
5. The number of the effect `freezing`; the particle an ice ball leaves.
6. Break times, sounds and drops of the 27 building blocks.

## Left to build

Frostbite (nearly all of its components exist) with the ways mobs turn into it, the ice ball and `freezing`, icicles (fall,
grow, hang), ice crystals, brittle ice, the ice caves with their surface (a noise gradient of calcite and packed ice) and
their spawns, the cold sulfur cube's trail, leaders that are no captains.
