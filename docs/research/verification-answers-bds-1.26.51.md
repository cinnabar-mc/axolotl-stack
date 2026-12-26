# What BDS 1.26.51 answered to the verification backlog

Answers to [verification-backlog.md](verification-backlog.md), session by session, measured black-box on plain BDS 1.26.51,
every session on two fresh worlds. "As ours" compares BDS's answer with our data or, where the code decides, with what the code
says when read; no test compares them yet, so no row is `verified` by this page. Contraptions, vehicles, villagers' trades and rights are in
[technical-bds-1.26.51.md](technical-bds-1.26.51.md).

## B1. Stack sizes

`/give @s <item> 65` to an empty inventory for each of the 1,660 items BDS gives (`tools/bds-sweep/technical.py run stack_sizes`), and
the slots afterwards. Both runs agree on all. Fixture: `crates/unastar-data/data/measured/stack_sizes.json`.

| | Items |
|---|---:|
| stack to 64 / 16 / 1 | 1,376 / 51 / 233 |
| as our item table (`crates/unastar-data/output/items.kdl`) | 1,656 |
| different | 4 |

| Item | BDS | Ours | Why |
|---|---|---|---|
| `minecraft:boat`, `minecraft:chest_boat`, `minecraft:shulker_box`, `minecraft:banner_pattern` | 1 | 64 | the name of an old group: BDS hands out `oak_boat`, `oak_chest_boat`, `white_shulker_box`, `creeper_banner_pattern`. The entry of the group itself is never in an inventory |

36 names give another item than they say (`gives_instead`: `dye` an ink sac, `log` an oak log, `monster_egg` an infested stone, ...).
`/give` of 65 items that do not stack fills all 36 slots with one each; where the other 29 go was not looked at.

## Creative block picks

`tools/bds-sweep/technical.py run picks --repeat 2`, then `backlog_tables.py picks`: a creative player with an empty inventory picks every block whose own name
`/give` refuses (376 of them, two of which `/give` spells otherwise) and five it knows, two blocks away, without the block's data and with it. Fixture:
`crates/unastar-data/data/measured/block_picks.json`. Both runs agree on all.

| Blocks | |
|---|---|
| give an item | 368 |
| give nothing | 8: air, water, fire, soul fire, lava, both portals, the end gateway |
| cannot be there | 5: a bubble column alone, moving blocks and chalkboards are air a tick later, flowing water and lava are still ones |

- **Of the blocks `/setblock` can place, one gives an item `/give` refuses**, all others an ordinary one: a wall sign gives its sign, a double slab its slab, a lit furnace the furnace, a crop its
  seeds, and so on. The one is `daylight_detector_inverted`, which gives itself.
- 212 of the refused blocks are unknown to `/setblock` as well (elements, hard glass, coloured torches, concrete and wool double slabs, the chemistry
  tables): only the script API places them. **Picked, 177 of them give themselves**, items `/give` refuses, the camera an
  `item.camera`, and the concrete and wool double slabs their slabs. In the table they carry `by: script`. A check that asks whether a player can ever hold such an item has to say whether a script counts.
- With data, a block with a block actor gives its item with the lore line `(+DATA)`; for one that has none the data makes no difference.
- `minecraft:unknown` is sent to clients under the network hash `0xfffffffe`, which is not the hash of its name (147887818 in our table).

Ours (`inventory/pick.rs`) hands out only items of the creative inventory, so wall signs other than through their standing sign, double slabs, crops and lit
blocks give nothing, and a pick with data of a block with a block actor gives nothing either.

## B2 and B3: written and tried, not played whole

For whoever plays them. The scenes run on plain BDS with `tools/bds-sweep/technical.py run GROUP --repeat 2` and eight scripted players; one pilot of each part
showed that they work. `backlog_tables.py clicks` makes one compact file of the five click runs.

| Session | Command (environment, group, label) | Length of one run |
|---|---|---|
| B2, every block item clicked 17 ways on stone | `run placing --timeout 1000` | 10 min |
| B2, scenes: rails, slabs, stacking, what gives way, water, chest and door pairs, beds, signs in 15 degree steps, spikes, torches, pots, blocks with a screen | `SITUATIONS=scenes run situations --label scenes` | 2 min |
| B2, 48 plants and small things on 52 floors; in water; under and beside 40 blocks | `SITUATIONS=holders` / `hangers`, labels `holders`, `hangers` | 4 and 2 min |
| B2, light 0 to 15 on six soils, in a closed hall | `SITUATIONS=dark`, label `dark` | 1 min |
| B3, every block by hand and with its diamond tool, ticks and wear | `run breaking --timeout 1800`; `TOOLS=all` for every tool under Haste V | up to 30 min; not tried yet |
| B3, 185 rare drops 10,000 times each through `/loot insert ... mine` | `run drops_many --timeout 900`; `SAMPLES=100` for a try | not tried yet |

What the pilots of B2 showed, one run each and with screens left open between clicks (the scenes close them now), where ours (`placement.rs`) says otherwise:

| Click | BDS | Ours |
|---|---|---|
| a block onto hanging roots, a structure void | goes on top of it | takes its place |
| a block onto leaf litter, a resin clump, a sculk vein | takes its place | goes on top of it |
| pointed dripstone, a sulfur spike on the side of a wall, between a floor and a ceiling | stands on the floor at every pitch from -60 to 60 | hangs when the player looks up |
| a torch under a block with a wall beside the cell | goes to that wall (west before east), or onto the floor | refused |
| barrier, structure void, jigsaw, end portal frame by a survival player | placed | not looked at |
| command and chain command blocks, allow, deny, border blocks by a survival player | refused | not looked at |

Fence gates, stairs, slabs, logs and doors came out as ours for four yaws; rails alone lie north to south for every yaw.

## M2. Every mob: what it is made of, how it falls, what it leaves

Fixture: `crates/unastar-data/data/measured/mobs/census.json` (`technical.py run census falling spoils`, two sessions each, then
`backlog_tables.py mobs`). Test: `crates/unastar/src/entity/mob/tests/measured_census.rs`; it reads the whole table and was not compiled yet.

- **107 kinds**, each summoned plain, as a young one and with a name: every component a script can read (health, speeds, families, what it can walk on, boxes' heads),
  kept where both sessions agree.
- **Falling**: 66 kinds fall alike (0.0784 more each tick, times 0.98). Others: fish hop up half a block as they begin, tadpoles 0.8; guardians rise first
  as well; the blaze and the chicken sink slowly; squid fall faster; minecarts by 0.04 a tick and arrows by 0.05 without that drag.
- **What a fall costs** (from 4, 8, 23 and 24 blocks, the damage BDS reports):

| Health | Mobs |
|---|---|
| 1, 5, 19, 21 | 45 kinds, the usual rule; the zombie, panda and polar bear too, but for one landing each |
| 0 | allay, armor stand, bat, bee, blaze, breeze, cat, chicken, copper golem, ghast, happy ghast, iron golem, magma cube, ocelot, parrot, phantom, shulker, snow golem, vex, wither; the enderman teleports away |
| 0, 1, 8, 9 | horse, donkey, mule, skeleton and zombie horse, llama, trader llama: 3 less than usual, then half |
| 0, 1, 15, 17 | camel, camel husk: 4 less |
| 0, 0, 14, 16 | frog: 5 less |
| 0, 0, 9, 11 | goat: 10 less |
| 3, 7, 21, 23 | cod, salmon, tropical fish, pufferfish: they hop before they fall; the tadpole 3, 6, 21, 21, the guardians 2, 6, 21, 23 |

- **What they leave**: 24 kills by the player's blow, 4 by a fall and 4 by `/kill` for 112 kinds: items with how many kills gave them, and the experience of each kill.
  Orbs of one kill can be paid with the next, so single numbers of experience are not exact, their range is.

Ours, read and not run: the seven horses and llamas, the camels, the frog and the goat have no rule of their own (`mob/native.rs`), so they would lose what
others lose. Everything else waits for the test.

## How a lead pulls (M4)

[`technical/lead_pull.json`, out of the two `leads` sessions of `parity/measure-mobs-a`: cow, wolf and camel stand, their holder is put 7 to 11.25 blocks away or up to 10 above them.] Past `hard_distance` (7 by default) BDS changes the mob's speed each tick by a
damped spring. The rule gives all 52 pulls within 0.0005:

1. The lead runs from **the middle of the front of the mob's box**, by the way its body faces, to **the middle of the holder's box**, 0.9 up. `d` is its length, `n` its direction.
2. `pull = (d - hard_distance) * n`, times 0.8 on x and z and 0.2 on y.
3. **Times 0.3 if the mob's speed already points that way** (`speed . n >= 0`). The speed of one that stands is gravity's, 0.0784 down: a cow's or wolf's middle is below the holder's, so they get all of it; **a camel's is above it, so it gets 0.3 even at rest**.
4. Drag: 0.11 of the difference between the holder's speed and the mob's is added.

A happy ghast (`hard_distance` 10) that floats still gets 0.3 of it sideways as well (one pull). The stretch was not seen to be capped, up to 4.7. The lead **breaks by another measure, from feet to feet**: at 11.9 blocks it holds and at 12.1 it breaks for 36 kinds, thin or wide (`mobs/touches.json` on `parity/measure-mobs-a`). A mob that walks when it is pulled fits to a few hundredths: its own step is in the same tick.

The scenes "7.5, 10.5 and 11.5 away" stand at 7, 10 and 11: `/tp` takes a whole number for the middle of the block.

## Tempt sounds: seconds

[`technical/tempt_sounds.json`: two striders after a player with warped fungus, two cats after one with raw cod, 95 seconds, two sessions] **`sound_interval` of `minecraft:behavior.tempt` counts seconds, for both ways of writing it.** The strider's 2 to 5 gives 115 gaps of
41 to 100 ticks, 69.9 on average: an even draw between 40 and 100. The cat's `[0, 100]` gives 4 gaps of 418 to 1,196 ticks. The first sound comes in the tick a mob begins to follow. It goes on while the player stands still and holds the food.
