# What BDS 1.26.51 answered to the verification backlog

Answers to [verification-backlog.md](verification-backlog.md), session by session, measured black-box on plain BDS 1.26.51,
every session on two fresh worlds. "As ours" compares BDS's answer with our data or, where the code decides, with what the code
says when read; where a test reads the fixture, the section names it. Contraptions, vehicles, villagers' trades and rights are in
[technical-bds-1.26.51.md](technical-bds-1.26.51.md).

## B1. Stack sizes

`/give @s <item> 65` to an empty inventory for each of the 1,660 items BDS gives (`tools/bds-sweep/technical.py run stack_sizes`), and
the slots afterwards. Both runs agree on all. Fixture: `crates/unastar-data/data/measured/stack_sizes.json`, compared with our items by
`every_item_stacks_as_bds_gives_it` (`crates/unastar-data/tests/native_registries.rs`).

| | Items |
|---|---:|
| stack to 64 / 16 / 1 | 1,376 / 51 / 233 |
| as our item table (`crates/unastar-data/output/items.kdl`) | 1,660 |

36 names are those of an old group and give another item (`gives_instead`: `dye` an ink sac, `log` an oak log, `monster_egg` an infested
stone, ...). The size measured for them is that item's. Our table says 64 for the group's own entry where the item handed out stacks to 1
(`boat`, `chest_boat`, `shulker_box`, `banner_pattern`); nobody holds that entry, so it is no difference a player could see.
`/give` of 65 items that do not stack fills all 36 slots with one each; where the other 29 go was not looked at.

## Creative block picks

`tools/bds-sweep/technical.py run picks --repeat 2`, then `backlog_tables.py picks`: a creative player with an empty inventory picks every block whose own name
`/give` refuses (376 of them, two of which `/give` spells otherwise), the 15 behind the hidden items `item.<block>`, and five it knows, two blocks away, without the block's data and with it. Fixture:
`crates/unastar-data/data/measured/block_picks.json`. Both runs agree on all.

| Blocks | |
|---|---|
| give an item | 383 |
| give nothing | 8: air, water, fire, soul fire, lava, both portals, the end gateway |
| cannot be there | 5: a bubble column alone, moving blocks and chalkboards are air a tick later, flowing water and lava are still ones |

- **Of the blocks `/setblock` can place, one gives an item `/give` refuses**, all others an ordinary one: a wall sign gives its sign, a double slab its slab, a lit furnace the furnace, a crop its
  seeds, and so on. The one is `daylight_detector_inverted`, which gives itself.
- 212 of the refused blocks are unknown to `/setblock` as well (elements, hard glass, coloured torches, concrete and wool double slabs, the chemistry
  tables): only the script API places them. **Picked, 177 of them give themselves**, items `/give` refuses, the camera an
  `item.camera`, and the concrete and wool double slabs their slabs. In the table they carry `by: script`. A script can hand out any item anyway, so `parity ungiven` does not count them:
  412 of the 415 refused items are out of every player's reach. The other three are the inverted daylight detector, the NPC spawn egg (picked from an NPC) and the written book.
- With data, a block with a block actor gives its item with the lore line `(+DATA)`; for one that has none the data makes no difference.
- `minecraft:unknown` is sent to clients under the network hash `0xfffffffe`, which is not the hash of its name (147887818 in our table).

Ours (`inventory/pick.rs`) hands out only items of the creative inventory, so wall signs other than through their standing sign, double slabs, crops and lit
blocks give nothing, and a pick with data of a block with a block actor gives nothing either.

## The creative inventory

`backlog_tables.py creative` cuts it out of the logins of the pick runs: 1,980 items in 124 groups, the same both times (`creative_inventory.json`).
None of the items `/give` refuses is among them. Ours, from PMMP's data, lacks 137 of the 1,980 (everything of poplar, cinnabar and sulfur, the wool and
concrete stairs and slabs, ...) and offers 241 others.

## B2. Block items clicked on stone

`run placing --repeat 2`: 1,111 items a survival player can hold, clicked 17 ways. The two worlds agree on all but 79 of 18,887 clicks; those items were
clicked three times more, and three of the five runs always agree. Fixture: `block_clicks.json`; test:
`every_block_item_clicked_on_stone_places_what_bds_places` (`crates/unastar/src/server/game/placement_item_tests/clicked.rs`).

1,063 items come out as our code says, 48 do not: they stand in [differences-found.md](differences-found.md) and in the test's `DIFFERS`. A live coral
block out of water dies after a random time; the table has them alive.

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
