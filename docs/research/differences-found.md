# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run. "Lane" is who would have to change it.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| crafting requests (`inventory/engine.rs`, D15) | a craft whose result is taken in part or not at all is `Success`, and the rest is gone | refused, nothing changes. A loss for the player only: whether to copy it is a choice (decision 0111) | `technical/crafts.json` |
| `SwapActionData` with an empty slot | refused: `Failedtovalidatedstslot`, or `Failedtovalidatesrcslot` if the first is empty | swapped | `technical/crafts.json` |
| screens that close with something in the grid or on the cursor (`inventory/mod.rs`, `return_ui_items`) | it stays in the hidden slots until that screen is opened again; `/clear` empties the cursor, not the grids | goes back to the inventory | `technical/crafts.json` |
| random ticks of kelp, twisting and weeping vines (`growth/columns.rs`, `Climber::chance`) — lane: w6-nature | grow at 0.21 to 0.22 a tick, all three, by day and night (27,313 of 126,048); cave vines at 0.10 as ours | 0.14, 0.1 and 0.1 | `plants/growth.json` |
| sweet berry bushes at night (`growth/crops.rs`, `tick_berry_bush`) — lane: w6-nature | grow under the open sky at midnight as fast as at noon, 1 in 5 | need light 9 | `plants/growth.json` |
| mangrove propagules — lane: w6-nature | one random tick in 26 makes the tree on open grass (36 of 940), one bone meal in five (48 of 235) | tries at 1 in 7 and 0.45; how often the tree then fits is not compared | `plants/growth.json`, `plants/bone_meal.json` |
| bone meal on crops and stems (`item_use/on_block.rs`, `bone_meal_growth`) — lane: w6-nature | 2, 3 or 4 stages, evenly (1,416 clicks) | 2 to 5 | `plants/bone_meal.json` |
| bone meal on short grass and ferns — lane: w6-nature | they grow tall at every click, but only 1 click in 9 uses the meal up (52 of 465), the same in both worlds | used up every time | `plants/bone_meal.json` |
| bone meal on `short_dry_grass` — lane: w6-nature | becomes `tall_dry_grass` | nothing | `plants/bone_meal.json` |
| bone meal on a bush and a firefly bush — lane: w6-nature | one more of its kind on a side of it, every time | nothing | `plants/bone_meal.json` |
| bone meal on a dandelion and a closed eyeblossom — lane: w6-nature | 1 to 7 (rarely 11) more on the level around it, up to 3 blocks away: the eyeblossom its own kind, the dandelion also poppies | nothing | `plants/bone_meal.json` |
| bone meal on a rose bush and a sunflower — lane: w6-nature | used up; what drops was not looked at (`doTileDrops` was off) | not used | `plants/bone_meal.json` |
| bone meal on netherrack beside crimson nylium — lane: w6-nature | turns to it | nothing | `plants/bone_meal.json` |
| bone meal on a grass block — lane: w6-nature | beside short grass also ferns, tall grass, oxeye daisies, azure bluets and cornflowers, 9 to 23 blocks changed (flat world, plains) | short grass, dandelions and poppies alone | `plants/bone_meal.json` |
| bone meal on warped nylium — lane: w6-nature | no twisting vines in 235 clicks | 1 in 8 | `plants/bone_meal.json` |
| bone meal on a bamboo one block tall — lane: w6-nature | one block more, 231 of 231 | one or two | `plants/bone_meal.json` |
| bone meal on a sea pickle — lane: w6-nature | each place around it gets some 1 time in 3, 1 to 3 of them | 1 in 6, 1 to 4 | `plants/bone_meal.json` |
| four ready spruce or jungle saplings, bone meal — lane: w6-nature | the giant tree 25 times in 468 clicks, dark and pale oaks 237 in 464; why so rarely is not known | 0.45 for all | `plants/bone_meal.json` |
| `poplar_sapling` — lane: w6-nature | gets ready and grows like the other saplings under bone meal (0.46 a step) into the pack's poplar: red, orange or yellow alike, trunk 7 to 10, shelf mushrooms on 60 of 96, no vines | does not grow | `plants/poplars.json`, `plants/bone_meal.json` |
| liquids of new terrain (`world.liquids`) — lane: world systems | what the generator left running goes on when the chunk first ticks: water every 5 ticks, lava every 30, in 18 of 128 chunks; open sources stay; bubble columns rise from the magma a block a tick | not copied (the row's `gaps`) | `liquids_settling.json` |
| the own spawn point (`world/ecs`, what keeps chunks loaded) — lane: world systems (`feat/spawn-land-stays`) | 3 x 5 chunks around it are loaded, without ticking, while its player is online; whatever else is loaded within the 15 x 15 chunks around it, but for the four corners, stays | chunks have viewers, ticking areas and nothing else | `loaded_chunks.json` |
| which projectile flies first (`entity/projectile/flight.rs`, `tick_projectiles`) — lane: w10-tick-queue | the newest, whatever the chunk; after a restart chunk by chunk | in the order the storage holds them | `contraptions.json`, `order` |
| a hopper in the first column of a chunk (`server/game/containers.rs`, `hopper_pull`) — lane: w10-tick-queue | takes an item up to 9/16 of a block from its middle; in the first column of a chunk not one whose middle is over the line in the chunk before | takes an item whose middle is over the hopper, its far edges left out: up to 7/16 one way and 8/16 the other (`actors.rs`, `items_in`) | `contraptions.json`, `hopper` |
| an actor that a piston takes from a loaded chunk that does not tick — lane: world systems, with what ticks | hangs until any actor is made, it is teleported or its old chunk ticks | not compared | `contraptions.json`, `pulled out` |
| a trident in a block that a piston pushes — lane: w8-mob-facets (#319) | goes along by 1 or half a block east and south, by 1 or 1.5 west and north, without sticking anew; hangs while its box touches a block | not compared | `contraptions.json`, `a trident` |
