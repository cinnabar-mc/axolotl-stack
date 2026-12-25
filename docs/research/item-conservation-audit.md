# Item conservation audit

Every way we know in which items, experience, the contents of blocks or what mobs carry could double or get lost in
unastar, read from the code of `join/wave-3` on 2026-12-24 together with the autosave
([decision 0073](../decisions/0073-autosave-in-budgeted-passes.md)). By
[decision 0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md), a duplication that is only ours
is a bug and gets no switch. Whether BDS 1.26.51 has one of them too is not measured for any row. "D" numbers are the
questions to it in [technical-behaviours-to-confirm.md](technical-behaviours-to-confirm.md).

**How far to trust this.** The cases were found by reading. The random test that should find the next one had not been
compiled or run when this was written, so "sound" below means "no way found by reading", nothing stronger.

## The random test

`crates/unastar/src/server/game/conservation/` has two halves. `steps.rs` turns a seed into a list of steps: plain text
that knows nothing of our types and can be a file. `driver.rs` plays a list in a room with containers, stations, a hopper
line, a dropper, a dispenser, a piston under a barrel, a frame, a lectern, a jukebox, a campfire, a flower pot, a hive and
animals, all built by commands. Up to six things happen in one tick, half of the time all at the same block: moves, splits, swaps, drops, crafts,
grinding, renaming, enchanting, clicks, breaks, eating, drinking, saddling, shearing, leading, milking, bartering, and between
them explosions, deaths, respawns, leaves, joins and a reload of what is saved of blocks, mobs, items on the ground and falling blocks. Some requests are hostile: wrong stack ids,
absurd amounts, crafts that do not pay or take their result twice.

After every tick all items are counted, those in blocks from the chunk's saved form. Items that recipes turn into each other
count as one kind of matter (a log is 8, a plank 2, a stick 1), and each kind may only change by what the rules allow in that
tick. A failure names the seed, the tick, its steps, and where the items were and are.

| Run | Command |
|---|---|
| Three seeds of 400 steps and a list as BDS gets it, with the normal tests | `cargo test -p unastar --lib conservation` |
| Long run | `cargo test -p unastar --lib nothing_is_doubled_or_lost_in_a_long_run -- --ignored --nocapture`; `CONSERVATION_SEED`, `_RUNS` and `_STEPS` change it |
| Lists for BDS, each with what it leads to here | `cargo test -p unastar --lib write_down_what_the_steps_lead_to -- --ignored --nocapture`; `CONSERVATION_OUT` is the folder, `CONSERVATION_LIST` plays a list from a file instead |

It does not play brewing, looms, smithing, endermen, creative mode, real storage or a kill of the server; the tests of
the autosave have kills. A reload leaves mobs somebody rides or leads as they are. The test holds the despawn timer back and
does not count loot, tools or experience. It breaks blocks with the event an approved break sends, and moves players by `/tp`, not by movement input. The generator does not see what its steps lead to, so part of them
do nothing; the end of a run says how many of each kind could be done.

### What the lists reach, and what not

| Path | Steps |
|---|---|
| Villager trades | A farmer; `use-on`, then `trade 0` to `2`. Lost payment alone looks like a trade's price to the count; the engine refuses it (`a_trade_that_leaves_its_output_is_refused`) |
| Mounts | A tame donkey, llama and trader llama get a chest, are ridden and opened |
| Wandering trader | It is summoned as a scheduled one and brings its llamas. They are tamed, and `use-on led:NAME`, the nearest mob on the lead of the one with that name tag, gives them a chest. It never leaves in the random play, because it only does so with every player more than 24 blocks away; `finds/trader_leaves.steps` has that |
| Vehicles | A chest boat is ridden, led and opened, a hopper minecart opened. Chest minecarts are missing |
| Mobs that take items | Piglin, allay, fox and copper golem, which has a copper chest to empty; an armor stand is given things and broken |
| Mob buckets, hives | An axolotl, a full hive. No fish: they need water in the room |
| Paintings | Hung on the west wall, at which every second trident is thrown and every second bow shot |
| Bows | An arrow that hits somebody is used up, all others are counted. No crossbows and no tipped arrows |

**Missing**, each with what it needs first:

- Crafters, composters and cauldrons use up what is put in, and what a crafter makes can be of no counted kind. The count has to
  take what lies in them as possibly lost in the tick they work.
- Brewing stands: a recipe of counted items for a bottle, and time.
- Portals: a second dimension beside the room, and a count over both.
- A chunk that unloads during the play: the room has no storage behind it. The random test of the autosave does this with mobs.
- Frames with maps, farming villagers: what grows has to be allowed to appear.
- Copies of command and structure blocks: creative operators copy on purpose, so there is nothing to conserve.

## The same steps on BDS

[Decision 0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md) wants the glitches BDS really has
found by a machine: the same lists played on both servers, and every item counted afterwards. Our half and the file are
there, BDS's half is not.

### The file

`seed-7.steps` starts with `format 1`, `seed 7` and `players Player1 Player2 Player3`. Every other line is `TICK WHO ACTION`;
empty lines and lines with `#` mean nothing. Ticks never go back, and lines of one tick are sent in their order within one
server tick. `server` is the console: its lines set the room up and have ticks to themselves. A list for both servers acts
every fourth tick, so that a client has heard of one step before the next. In it who left stays away for 20 seconds or more,
one player at a time, and does nothing for 4 seconds after its `join`.
The last line, `server settle`, comes when everything has come to rest.

A client looks up what a step names in what its server told it, and leaves the step out if it finds nothing. Our server's
half does the same, in `requests.rs`.

| Action | Meaning | In `bds-sweep-client` |
|---|---|---|
| `run /COMMAND` | The player, an operator, sends a command | A script line with the command |
| `click X Y Z FACE` | Use the held item on a block | `use-on X Y Z FACE` |
| `hit X Y Z` | Begin to break a block and stop | `action start` and `action abort` in one input |
| `break X Y Z` | The block is broken now | `mine X Y Z FACE PREDICT`, but BDS takes its time: give Haste 255, begin earlier, and measure how much |
| `use-on NAME`, `attack NAME` | Use the held item on, or hit, the mob with that name tag; `led:NAME` is the nearest one on that mob's lead | `interact-named`, `attack-named`; `led:` is **missing** |
| `use`, `finish-use`, `let-go` | Item use in the air, and the two kinds of release | `use`, `consume`, `release-item` |
| `select N` | Hold hotbar slot N | `select N` |
| `close` | Close the open screen | `close-inventory` closes any window it saw open |
| `respawn` | If dead, come back | Missing as an order: the client does it by itself at once |
| `leave` | Disconnect | `quit`, which ends the process |
| `join` | Log in again | **Missing** |
| `open` | Open the inventory, or that of the ridden mob | **Missing**; `drop`, `craft` and `equip-*` do it inside |
| `request PART ; PART` | One item stack request | **Missing** in general; `craft` (2 x 2), `enchant-*`, `equip-*` and `drop` are fixed ones |
| `trade N` | Take offer N once and pay from the inventory | **Missing**, with reading the offers |
| `swap-old A B`, `claim-old A B` | An old inventory transaction that swaps two slots, or only claims to have got B | **Missing** |

The parts of a request are `take N FROM TO`, `place N FROM TO`, `swap A B`, `drop N FROM`, `consume N FROM`,
`craft RECIPE TIMES` (from the grid), `book RECIPE TIMES` (from the recipe book, paid from anywhere), `grind SLOT` (naming the id of the stack in it), `rename NAME` `offer N` (of the enchanting table's
last three), `beacon PRIMARY SECONDARY` (the effect ids chosen at a beacon) and `destroy N FROM` (its payment). N may be `all`. A slot is `CONTAINER:SLOT`, with `!ID` behind it if the stack id is made up; `first:ITEM` is the
first of the 36 main slots with at least N of the item, `free` the first empty one. The id of a slot is the one the server
gave, 0 if it is empty, and the request's own if the request changed it before. The containers are the protocol's:

| Word | Container | Word | Container |
|---|---|---|---|
| `inv` | hotbar and inventory in one | `furnace-input`, `-fuel`, `-output` | furnace ingredient, fuel, result |
| `hotbar`, `inventory` | each alone | `anvil`, `anvil-more` | anvil input, material |
| `cursor`, `armor`, `offhand` | the same | `grindstone`, `grindstone-more` | grindstone input, additional |
| `grid` | crafting input | `enchanting`, `lapis` | enchanting input, material |
| `chest`, `barrel`, `shulker` | level entity, barrel, shulker box | `created` | created output |
| `beacon` | beacon payment | | |
| `bundle`, `bundle2`, `bundle3` | the inside of the first, second and third bundle on the screen (dynamic container with its id) | | |

### What BDS's half needs

1. **Three players from one script.** `bds-sweep-client` refuses `--script` together with `--also`, and lockstep takes its
   lines from the Endstone plugin. `order_probe` has what is wanted, three players in one process and `TICK PLAYER ACTION`
   lines whose order it keeps, but few actions. Either gives a script to the clients of the first, or the orders to the second.
2. **The missing orders above.** They need a client that remembers more than now: the slots of whatever window is open, its
   own slots after an `ItemStackResponse` (today only the enchanting table's), the recipe ids of `CraftingData` by name
   (never read today) and the offers of `UpdateTrade`.
3. **`join` after `leave`** within one process, with the same identity (`--uuid` keeps it across logins). BDS keeps a player for
   about 10 seconds after its connection went and refuses a second login from one address within about 6.
4. **The console**: `bds_runtime.Bds.command` types a line, and the client's tick has to reach the script that does. Or the first
   player sends them; it is an operator.
5. **The end state.** Stop BDS, then read its world: `leveldb_read.py` and `le_nbt.py` read every record, and
   `examples/bds_actor_records.rs` prints the actors. Items are in the players' records, the block actors and the item and mob
   actors. The result has the lines of our `seed-7.unastar.tsv`: `item`, name, count, place (`player Player1`,
   `block 3 64 3`, `blocks`, `ground`, `air`, `on minecraft:pig`), then `mob`, name, count, and `command`, how often each command
   of the console did something. An item in an item counts for the place of the outer one.

To measure first, because a wrong guess spoils every list: whether a click counts a tick after the `/tp` that brought the
player there, whether a stack request counts in the tick of the `open` before it, and whether `/tickingarea` has the room's
chunk loaded when the set-up fills it.

### Reading the result

- Compare `matter` (what recipes keep) before items, and all places together before single ones.
- The servers draw different random numbers: loot, barter, trades, where items fall and who picks them up, where mobs go. So
  one difference is a lead, not a finding. Play a list three times on BDS; what BDS's own runs differ by is noise.
- `keep` and `unless` commands give more or less depending on what happened: subtract by the `command` lines.
- An explosion, fire, lava or lightning destroys items on the ground. How near is not measured on BDS (D26), so a difference there is
  a question of its own, not a glitch.
- More of something on BDS than went in is what we look for, whatever our server says. Shorten the list by hand while it still
  shows, keep it as a file, and give it an entry in the register of
  [decision 0114](../decisions/0114-choose-rules-and-protection-not-single-switches.md). More of something on our server is a
  bug, and its list a test.

## Closed

| Case | What happened | BDS too? | Test |
|---|---|---|---|
| One account logged in twice | Both sessions got the whole inventory, armour and ender chest | Unknown, D10 | `account_lease.rs`, `an_account_belongs_to_one_session_at_a_time` |
| Reconnecting before the leave save is written | The record read was the old one: what was put away since doubled, what was picked up was lost | Unknown, D10, D3 | `a_leavers_account_stays_taken_until_its_save_is_written` |
| A request into a container window that has no slots any more (the chunk unloaded, a double chest lost its other half) | The server stopped, and everything since the last save doubled or was lost | Unlikely, D13 | `a_window_whose_block_is_gone_takes_and_gives_nothing`, `a_request_into_the_window_of_an_unloaded_chest_stops_nothing` |
| A deadly potion | It dropped with the inventory of its drinker and left a bottle as well | Possible, D14 | `a_deadly_potion_is_used_up` |
| Two endermen that choose one block in a tick | Both got it; putting two blocks in one place lost one | Unlikely, D19 | `endermen_that_chose_the_same_block_do_not_both_get_it` |
| A mob killed in the tick it picks an item up | The item went with the body | Unknown, D19 | `a_mob_killed_since_it_chose_an_item_leaves_it` |
| A mob saved with an item it is about to put on, or a piglin that owes a trade | Both were gone after loading | Unknown, D11 | `what_a_mob_has_between_its_hands_is_saved_with_it` |
| Items and experience on the ground, falling blocks, arrows and other projectiles when the server stops | Gone. While only their chunk was unloaded they stayed in memory, and items went on ageing | No: BDS saves items, orbs, arrows and pearls with their chunk (`persistence/testdata/bds-1.26.51-loose-actors.json`) | `every_kind_keeps_its_state`, `an_item_thrown_or_picked_up_during_a_pass_is_stored_once`, `items_survive_every_order_of_throws_pickups_saves_and_unloads` |
| Something thrown into a chunk, put into a chest or block there, or taken from it, and the chunk unloads before the next pass | The chunk was written alone, so a kill left it twice or not at all: now the chunk waits for the pass | Not measured | `a_chunk_with_a_thrown_item_unloads_after_the_next_pass`, `a_chest_a_leaver_used_waits_for_the_pass` |
| A player leaves, then the server is killed | The leave saved the player alone. An item it took from a chest or the ground or was handed since the last pass was there twice, one it put away or dropped was gone. Now its record is written by the next pass, with the chunks | Unknown, D12 | `what_a_leaver_put_away_or_took_is_stored_once_after_a_kill_at_once`, `items_survive_every_order_of_throws_pickups_saves_and_unloads` |
| A player leaves while the disk is full | It was despawned with the old record on disk, and its next join started from that. Now the record waits in memory until storage has it, and a join gets it from there | No | `a_leaver_the_disk_has_no_room_for_is_kept` |
| `players.save_on_disconnect = false` | The next join started from the last save, so what the player put away since was there twice. The setting is ignored now | No such setting | |
| A jukebox nobody used since the server started | Its disc was gone when it broke | Unlikely, D16 | `a_jukebox_gives_its_disc_back_after_a_restart` |
| A bundle in a bundle swapped for its like, the outer one put into a third, all in one request (never in a release: found in the review of #216) | The outer bundle's data was as before, so what the client had been shown of it was believed again. Two bundles went by one stack ID, and items put into one came out of both | Unknown: BDS may number bundles otherwise | `an_old_view_of_a_bundle_gives_no_second_stack_with_its_id`, `an_id_that_two_stacks_have_opens_neither`, `random_requests_keep_every_item`, and the driver's bundles |
| Two shulker boxes or bundles with different contents dyed in one recipe-book request (never in a release: found in the review of #191) | One's contents came out twice, the other's were gone | Unknown: BDS was not asked for two at once | `dyeing_two_at_once_never_mixes_their_contents`, `no_request_makes_or_loses_an_item`, and the driver's `book` steps |
| Any dyed bundle, harness or cushion | It lost its data; only a shulker box kept it | Unlikely | `dyeing_keeps_what_the_item_carries` |
| A flower pot that breaks | Its plant was gone | Unlikely, D16 | `a_flower_pot_gives_its_plant_back` |
| A chest that a piston moves is blown up | It was gone with all it held; now a blast leaves a block in motion, which lands | Unknown, D21 | `a_chest_in_motion_outlasts_a_blast` |
| A player that dies in a boat or minecart | Its seat has its feet inside the floor. Everything it carried, and its experience, fell from there out of the world. Found from seed 12 of batch 4. A mob sits less deep and lost things only when a piston pushed it further down (seed 3) | Unknown, D22 | `a_player_that_dies_in_a_boat_drops_everything_above_the_floor` |
| A boat on a lead that breaks | The lead was gone with it. Found from seeds 3, 4, 8, 9 and 13 of batch 4 | Unknown, D22 | `a_boat_that_breaks_leaves_its_lead` |
| A trident that hits a mob right before a wall | It kept its way and speed for the rest of the tick, up to 4 blocks, whatever was behind the mob, and fell out of the world behind the wall. Found from seeds 4 and 9 of batch 4; 8, 12 and 13 lost a trident too and were not traced. Now the tick ends where it hit, and it falls down there | Unknown, D23 | `a_trident_that_hits_a_mob_at_a_wall_stays_before_the_wall` |
| One ingot, picked up twice as two stacks | A mob that takes a part of a stack on the ground (a piglin its ingot) kept the id of the stack for it. Who picked up both parts had two stacks with one id, and a request for one could take the other. Found from seed 8 of batch 5, in one run of several. Now a stack from the ground gets a new id | Unknown | `a_stack_picked_up_gets_an_id_of_its_own`, `an_ingot_a_piglin_took_off_a_stack_does_not_keep_its_id` |
| A player sent by `/tp` to a mob in a boat | It stood where the mob's feet are, up to a block inside the floor. When it died there all it carried fell out of the world. Found from seed 8 of batch 5. Now it stands no lower than the boat | Unknown, D25 | `who_is_sent_to_somebody_in_a_boat_does_not_stand_in_the_floor` |
| A wandering trader that gets into a boat in the tick it appears | It brought its llamas from the seat, which is lower than the floor: they fell out of the world on their leads. A chicken's egg started there too | Unknown, D24 | `a_trader_in_a_boat_brings_its_llamas_above_the_floor` |
| A piston lets a block down on a mob | It pushed the mob through the floor, and the mob fell out of the world with what it carried. Found by the long runs from seeds 100, 104, 107, 109 and 110. Now the push ends at the blocks in its way | Unknown | `a_piston_pushes_no_mob_through_the_floor` |
| A mob beside a wall that was saved, summoned or teleported there | Its position is a 32-bit float, which can put it further into the wall than the collision tolerated, so it walked through. Found from seed 102 | Unlikely | `a_mob_at_a_wall_does_not_leave_through_it` |
| A connection task that panics | The player stayed in the world and its account taken until a restart; now its end is reported like any other | No | `a_connection_task_that_panics_still_says_goodbye` |
| TNT broken in the tick between the update that found it powered and the tick it is lit in | Who broke it had the item, and a lit one appeared as well: the block that goes and the TNT that comes were two acts, and only the first looked at the block. Found by the review of #247. Now it is one act | No: one of the two in every try (`technical/tnt_race.json`) | `tnt_that_went_after_the_update_is_not_lit` |
| A server that stops before the mobs of a loaded chunk were restored | Their records were deleted, with what they carry. Closed by the autosave, which writes waiting actors back | Unknown | `stored_mobs_waiting_to_be_restored_are_not_deleted` |
| A request that leaves some of what a craft, a station or a trade made | The rest was gone. For the recipe book, stations and trades the request is refused and nothing changes; for a craft in the grid BDS destroys the rest too, and so does ours: the census counts it as lost | Yes for the grid, D15; the others not measured | `a_craft_in_the_grid_loses_what_is_not_taken_like_bds`, `a_trade_that_leaves_its_output_is_refused` |

## Open

| Case | What happens | What to do |
|---|---|---|
| A kill at the end of a pass or in the final save | Chunks and players differ from the first copy of a chunk in which something changed hands until the players are written: in a pass a tick for every 4 such chunks, plus the writes | Accepted and described by decision 0073 (D8) |
| A block that a piston moves when the server stops or its chunk unloads | It stays a moving block, and a chest keeps its contents where nobody gets at them | When a chunk loads, turn each `MovingBlock` actor into its `movingBlock` state and put its `movingEntity` there; `Pistons::end_due` already leaves such a cell alone. Needs a block state from its tag, the inverse of `block_actors::block_tag` (D17) |
| A mob that turns into another one | A saddle is gone, and so is picked-up equipment where the pack does not ask to keep it (stray to skeleton) | Follows the pack as far as it says; measure D18 before changing it |
| A container window of a player that walks away | It stays open at any distance while the chunk is loaded. Nothing doubles, but items travel | Measure the distance (D13) |
| Stored smelting experience, a brewing stand's fuel | Gone when the block breaks | Measure D20 |

## Sound, by reading

| Case | Why |
|---|---|
| Two players, one stack in a container | Requests run one after the other, and each names the stack by an id (`two_players_taking_one_stack_get_it_once`) |
| A container that goes in the tick of a request | Its windows close before its contents drop (`a_chest_that_goes_in_the_tick_of_a_request_gives_its_items_once`) |
| Two clicks or players on one saddle, sheep, bowl or bucket | One authored interaction a mob and tick; a death applies pending groups before it rolls its loot (`a_pig_clicked_twice_in_a_tick_has_one_saddle`) |
| Two players and one fish, one lead, one item on the ground, one arrow | The first one takes the actor away or empties its stack at once |
| Placing or breaking twice in one tick | The block and the stack are checked again when the event is committed |
| Hoppers, droppers and dispensers on one stack | They run one after the other on the live slots |
| Dying or leaving with a window open | Cursor, grid and station slots drop or are saved with the rest (`a_player_that_leaves_with_a_window_open_keeps_what_was_in_it`) |
| Copying books, banners and shulker boxes | The original stays or is consumed on the server's count, whatever the client claims |
| Several enchantments or anvil uses in one packet | Each pays from what the one before left |
| The old inventory transaction | Outside creative it may only move what the touched slots hold |
| A mob saved with two chunks | Its unique id is restored once |
