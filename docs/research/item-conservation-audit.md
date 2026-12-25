# Item conservation audit

Every way we know in which items, experience, the contents of blocks or what mobs carry could double or get lost in
unastar, read from the code of `join/wave-3` on 2026-12-24 together with the autosave of PR #145. By
[decision 0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md), a duplication that is only ours
is a bug and gets no switch. Whether BDS 1.26.51 has one of them too is not measured for any row. "D" numbers are the
questions to it in [technical-behaviours-to-confirm.md](technical-behaviours-to-confirm.md).

**How far to trust this.** The cases were found by reading. The random test that should find the next one had not been
compiled or run when this was written, so "sound" below means "no way found by reading", nothing stronger.

## The random test

`crates/unastar/src/server/game/conservation/` puts three survival players into a room with containers, stations, a hopper
line, a dropper, a dispenser, a frame, a lectern, a jukebox, a campfire, a flower pot and four animals. Each step sends one
to six actions into one tick, half of the time all at the same block: moves, splits, swaps, drops, crafts, grinding, renaming,
enchanting, clicks, breaks, eating, drinking, saddling, shearing, leading, milking, bartering, and between them explosions,
deaths, respawns, leaves, joins and a reload of the saved chunk. Some requests are hostile: wrong stack ids, absurd amounts,
crafts that do not pay or take their result twice.

After every tick all items are counted, those in blocks from the chunk's saved form. Items that recipes turn into each other
count as one kind of matter (a log is 8, a plank 2, a stick 1), and each kind may only change by what the rules allow in that
tick. A failure names the seed, the step, its actions, and where the items were and are.

| Run | Command |
|---|---|
| Four seeds of 400 steps, with the normal tests | `cargo test -p unastar --lib conservation` |
| Long run | `cargo test -p unastar --lib nothing_is_doubled_or_lost_in_a_long_run -- --ignored --nocapture`; `CONSERVATION_SEED`, `_RUNS` and `_STEPS` change it |

It does not play brewing, looms, smithing, bows, fish buckets, pistons, endermen, riding, creative mode, commands, real
storage or a kill of the server. It holds the despawn timer back and does not count loot, tools or experience. It breaks
blocks with the event an approved break sends, and moves players by teleport, not by movement input.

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
| A jukebox nobody used since the server started | Its disc was gone when it broke | Unlikely, D16 | `a_jukebox_gives_its_disc_back_after_a_restart` |
| A flower pot that breaks | Its plant was gone | Unlikely, D16 | `a_flower_pot_gives_its_plant_back` |
| A craft request that leaves some of what it made | The rest was gone; now the request is refused and nothing changes | Possible, D15 | `a_craft_that_leaves_some_of_its_output_changes_nothing` |

## Open

| Case | What happens | What to do |
|---|---|---|
| Items and experience on the ground, falling blocks, arrows and other projectiles when the server stops | Lost. While only their chunk is unloaded they stay in memory, and items go on ageing | After #145: `snapshot_chunks` in `entity/mob/persistence` picks actors with `MobKind` or `LeashKnot`. Let it pick these too, each with its own encoder, despawn them with their chunk as mobs are, and restore them by identifier in `restore_actors_of_chunk`, which keeps them as foreign records today. Measure BDS's records first (D11) |
| A player leaves, then the server is killed | The leave save writes the player alone. An item it took from a chest or was handed since the last pass is there twice, one it put away is gone. #145 shortens the time to its interval and says so in its decision | On top of #145: a leave copies the changed chunks and the other players in its own tick, as the closing tick of a pass does, at most once every few seconds so that joining and leaving is no load. The account's lease is given back when those writes ended (D12) |
| A kill during a pass or the final save | A few ticks in which chunks and players differ | Accepted and described by #145 (D8) |
| The leave save fails (full disk) | The player is despawned with the old record on disk, so its next join starts from that | Keep the record in memory by account, try again with every autosave pass, and give it to the next join before the stored one |
| `players.save_on_disconnect = false` | The next join starts from the last autosave or shutdown | Drop the setting, or name the consequence beside it |
| A server that stops before the mobs of a loaded chunk were restored | `snapshot_chunks` lists them as gone and their records are deleted, with what they carry | Closed by #145, which writes waiting actors back |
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
