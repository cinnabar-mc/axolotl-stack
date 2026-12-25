# Tasks

One section is one lane. Paths without a crate are in `crates/unastar/src/`. Types, limits and rules are in
[design.md](design.md), a lane's rows in [parity-rows.md](parity-rows.md), Q1 to Q23 in
[bds-questions.md](bds-questions.md).

```
now ──► 8 Bedrock-style generation ────────────────────────────────────────────►
now ──► 1 Worlds ──► 2 Crossing ─┬► 4 Nether portals ──────────────────────────►
                │                ├► 5 End portals ──► 10 Dragon fight ─────────►
                │                ├► 7 The Nether in play
                │                ├► 9 The End in play
                │                └► 12 Plugins
                ├► 3 Saving (needs #145, #146)
                ├► 6 Actors across (contact from 4)
                └► 11 Rules of the dimensions (respawn from 2)
```

1 and 2 are the core. 2 needs the answers to Q1 to Q3 before it is merged, not before it starts. 10 can build the
dragon and its crystals in the Overworld before 5 is done.

**Who owns shared files.** Other lanes make only the additive edit named here.

| File | Owner | Others |
|---|---|---|
| `dimension/{mod,worlds,scope,online}.rs`, `server/game/mod.rs`, `server/runtime.rs` | 1, then 2 | a new server-wide resource: one line in `scope.rs` |
| `dimension/rules.rs`, `unastar-data/data/measured/dimensions.json` | 1 creates, 11 owns | - |
| `dimension/travel/mod.rs` | 2 | 4 and 5: their `Arrival` variant and its `resolve` arm; 6: the arm for non-players |
| `dimension/portal/{records,contact}.rs` | 4 | 5: its block in the contact match |
| `command/context.rs`, `command/exec/*` | 2 | 3: `tickingarea.rs`; 10: `mobevent.rs` |
| `storage/`, `world/level_data.rs`, `server/autosave.rs` | 3 | 4: the `portals` record in `level/records.rs`; 10: the fight's record |
| `entity/spawning/*` | 7 | 9: a native check of its own in a new file |
| `world/generator/bedrock/*`, `unastar_bedrock_codegen` | 8 | - |

Every lane starts with x.1 and ends with section 13.

## 1. Worlds (core; nothing a player notices)

Files: `dimension/{mod,worlds,scope,online,rules}.rs` (new), `ecs/{app,resources}.rs`, `server/game/{mod,types,packets}.rs`,
`server/runtime.rs`, `world/ecs/{manager,generation_worker,streaming}.rs`,
`world/chunk.rs`, `world/scoreboard.rs`, `command/exec/function.rs` (its `CommandSource` only),
`server/game/appearance/skin.rs`, the "every player" places and the 27 height files of design.md. Depends on: nothing.
Rows: none.

- [x] 1.1 Add the claim `systems: world.dimensions` with `change = "dimensions"` to `docs/parity/claims.toml`; `parity check` passes
- [x] 1.2 Move `command::context::Dimension` to `dimension/mod.rs` with `wire`, `TryFrom<i32>`, `FromStr`, `Display`; every world has it as a resource; a test round-trips all three and refuses 3 and -1
- [x] 1.3 Split `GameServer::with_config` into the server-wide state and `install_dimension`, the schedule in the world's `Schedules`, once-per-tick systems only in the home world; the existing tests pass unchanged
- [x] 1.4 `ParkedWorlds` and `within` as in design.md, 2; tests: a resource and an actor of each world are where they belong after nested calls Overworld, Nether, Overworld, End; a switched-off dimension gives `None`
- [x] 1.5 The lists of server-wide and per-dimension resources; tests `every_resource_has_a_scope` and `server_wide_state_holds_no_bare_entity`, which read the sources (design.md, 3 says why not the compiler)
- [x] 1.6 `OnlinePlayers` replaces `SessionEntityMap`; the "every player" places reach all worlds; `ScoreHolder`, `CommandSource`, `SkinDeliveries` and `SkinChecks` lose their bare `Entity`; test: chat, clock, weather, difficulty and a death message reach a player placed in the Nether once
- [x] 1.7 The tick of design.md, 4: awake dimensions, one tick counter, packets routed per dimension; tests: 100 ticks with players in three dimensions advance the clock by 100, and a dimension sleeps after its last chunk unloaded
- [x] 1.8 `DimensionRules` with the build range; `MIN_Y` and `SUBCHUNK_COUNT` become `pub(in crate::world)`; tests: a block at y 200 cannot be placed in the Nether, a mob falls out of the End below its range
- [x] 1.9 Biome sections, sub-chunk limit and answers count from the dimension's lowest block; a request for another dimension is answered `WrongDimension` and waits for nothing; the existing streaming tests pass, and one repeats the flood test with a wrong dimension
- [x] 1.10 One generation pool: requests bring pipeline and bounds, in-flight positions are compared within a dimension; tests of `pick` for equal positions in two dimensions
- [x] 1.11 Isolation test `block_code_never_leaves_its_dimension`: the same scene (chest, water, fire, repeater, sand, cow) at equal coordinates in two dimensions; TNT, a splash potion and `/fill` in one leave the other and its players' packets untouched
- [ ] 1.12 `dimension/bench.rs` (ignored tests, release): 100 players and 1,000 mobs in the Overworld against the base commit; one `within`; the first build of a dimension. Accept: tick median within 2 % of the base, one `within` at most 50 µs. Put the numbers into decision 0102 in place of its estimates. (The benchmark is written; it has to be run.)

## 2. Crossing (core; the first PR that players notice)

Files: `dimension/travel/{mod,player,exchange}.rs` (new), `entity/bundles.rs`, `server/game/{mod,join,movement,packets}.rs`,
`server/connect.rs`, `entity/player_life/respawn.rs`, `command/{mod,context}.rs`, `command/exec/*`, `storage/provider.rs`
(two fields), `world/mod.rs`, `config/`, `unastar.toml`. Depends on: 1. Needs: Q1, Q2, Q3; Q10 and Q16 for the last gaps.

- [x] 2.1 Claims for the lane's rows
- [x] 2.2 `WorldGenerator::of_the_others` with the table of design.md, 10; the cut to the build range; `[world.nether]` and `[world.the_end]`; an old config file loads
- [ ] 2.2b The Java-style Nether and End chunk hashes of three seeds go into `worldgen_output_hash` (needs a run with `java-worldgen`)
- [x] 2.3 `Departing`, `Arrival::{At, Respawn}`, `begin`, `run`: loading, resolving, moving, giving up after 400 ticks; tests for each row of design.md, 7
- [x] 2.4 `leave_world`; the lists of what goes along and what stays, and a check that nothing is on neither; test `a_travelling_player_loses_nothing` with a player that has every optional component
- [x] 2.5 `exchange.rs` and `Arriving` from the Q1 capture, committed as a fixture under `dimension/travel/testdata/`, replayed packet by packet for the player and both observers
- [x] 2.6 Hostile clients: each row of design.md, 8 that names a client has a test
- [x] 2.7 Commands run in their source's dimension; targets are `ActorRef`; `/tp` across; the replays of the committed command capture pass; new tests for `/execute in nether run` with `setblock`, `summon`, `kill @e[type=cow]`, `tp`
- [x] 2.8 Records and joins: `PlayerData::dimension` honoured at the join (lane 1 saves it from the player's world), `StartGame` per join; `save_all_players`, `save_all_chunks` and the final save visit every dimension; test: leave in the Nether, restart, join there
- [x] 2.9 Death elsewhere: `Arrival::Respawn`; test: a player dies in the Nether and respawns at its Overworld bed with `ChangeDimension`
- [x] 2.10 Loopback test over the network: join, `/tp` to the Nether and the End and back, blocks of each arrive, disconnect on the loading screen, rejoin
- [x] 2.11 README sections "Dimensions", "Commands", "Persistence"
- [ ] 2.11b The memory of three Java-style sessions after a 10-minute flight in each, measured (needs a run)
- [x] 2.12 A column cut to its dimension's heights keeps what was cut: `ChunkColumn` carries those sections and block entities and both providers write them back; test: a column with blocks and a full chest at y -10 in dimension 1, saved after an actor walked on it, still has both

## 3. Saving

Files: `storage/*`, `world/level_data.rs`, `server/autosave.rs`, `world/chunk.rs` (biome records), `command/exec/tickingarea.rs`.
Depends on: 1, and #145 and #146 merged. Needs: Q19; the form of the `portals` record (Q4) is lane 4's.

- [ ] 3.1 Claims for the lane's rows
- [ ] 3.2 Biome records by the dimension's range, the old 24-section form read and rewritten; tests with BDS's Nether and End columns (`tests/fixtures/bds_1_26_51_subchunks.json` has the blocks; add their Data3D) and with a column an older unastar wrote; one log line when a stored column has blocks outside its dimension
- [ ] 3.3 (Built with the merge of #145; left is the crash test in two dimensions.) One autosave pass over all dimensions: chunks as `ActorRef`, one budget, one closing tick, the final-save order of decision 0073 over all worlds; the crash test of `server/autosave/tests.rs` runs with players in two dimensions
- [ ] 3.4 (Built with the merge of #145; left is the test.) `/save hold` pauses the unload writes of every dimension; test with a chunk unloading in the Nether
- [ ] 3.5 (An area keeps its dimension awake since the merge of #146; left are `/execute in` and the clock.) Ticking areas load in their dimension at start and through `/execute in`; test: an area in the Nether keeps a repeater clock running with everyone in the Overworld (Q19)
- [ ] 3.6 BlazeDB and LevelDB both pass `tests/persistence.rs` with one column in each dimension at the same coordinates; a world saved before this change opens and closes without a changed Overworld record

## 4. Nether portals

Files: `dimension/portal/{records,contact,frame,link}.rs` (new), `server/game/fire/` (one call), `server/game/block_update/`
(one kind), `storage/level/records.rs` (`portals`), `server/game/random_ticks.rs` (one line). Depends on: 2; 3 for saving the
record. Needs: Q4, Q5, Q6.

- [x] 4.1 Claims for the lane's rows
- [x] 4.2 Frame, lighting and breaking, from the measured frame tables; tests: 2x3, 21x21, too large, no corners, a lookalike of 1,000 obsidian blocks stays within the read limit
- [x] 4.3 `PortalRecords`: added when lit, removed when broken, saved; a record without its portal is dropped; an unreadable record stops the start
- [x] 4.4 `PortalContact` and the wait, survival and creative, leaving and re-entering, after an arrival, at a join inside a portal
- [ ] 4.5 (Built and tested but for one thing: the 81 places where BDS built over natural terrain are not replayed; the rule matches 46 of them.) `Arrival::NetherPortal`: scaling, choice among several, building in rock, over lava and under the roof, place inside the portal; tests replay Q5's cases
- [ ] 4.6 (Open: sounds and particles; BDS was not asked.) Zombified piglins from portal blocks (built with lane 6); sounds and particles of a portal; switched-off Nether: nothing lights

## 5. End portals, exit portal and gateways

Files: `dimension/portal/{end,gateway}.rs` (new), `server/game/block_use.rs` (one arm), `world/block_entity.rs` (gateway),
`entity/projectile/eye.rs`. Depends on: 2, and 4 for contact (agree on `contact.rs` first, it is small). Needs: Q20, Q22.

- [x] 5.1 Claims for the lane's rows
- [x] 5.2 Eyes and the ring, compared with the recorded last eyes of two rings
- [x] 5.3 `Arrival::EndPlatform`: the platform, built and cleared as Q20 says; test: a block placed in it is gone after the next arrival, and what a chest held is not
- [x] 5.4 `Arrival::EndExit`: exit portal to the spawn, `ShowCredits` as measured
- [ ] 5.5 (Built and tested; open is what BDS does to the exit after the first use, and the beam.) Gateways: block actor with its exit, saved and loaded; players, pearls, items; the first use finds or builds the outer end
- [x] 5.6 The thrown eye flies to the nearest stronghold of the Java-style generator's structure starts; the search is bounded and off the tick

## 6. Mobs and items across

Files: `dimension/travel/actor.rs` (new), `entity/mob/components/{mod,bodies}.rs` (`DimensionBound`),
`entity/mob/persistence/` (two functions made visible). Depends on: 1 and `travel/mod.rs` of 2; contact from 4. Needs: Q7, Q7b.

- [x] 6.1 Claims for the lane's rows
- [x] 6.2 A mob crosses by its record with the same unique id; test: a named, hurt, tamed, armed mob is the same afterwards, but for its scores (BDS forgets them)
- [x] 6.3 An item crosses with count, NBT, age and pickup delay; test: 1,000 items in a portal leave at most 64 per tick and none is lost or doubled
- [x] 6.4 Riders, leads and passengers as Q7 says; until then the ride ends first
- [x] 6.5 `dimension_bound` keeps its actors here; a test per component source in the packs
- [x] 6.6 Projectiles: throwers as ids, pearls and the other unbound ones across, a pearl that lands with its thrower elsewhere, pearls that wait in a bubble column through an unload, a rejoin and a restart, all as Q7b says

## 7. The Nether in play

Files: `entity/spawning/*`, `entity/mob/` (strider). Depends on: 2. Needs: Q11, Q18. Ask the mounts lane about the strider first.

- [x] 7.1 Claims for the lane's rows
- [x] 7.2 Native spawn checks of ghast, zombified piglin, magma cube, piglin, hoglin, strider and wither skeleton; counts per biome compared with Q18 by distribution, seeded
- [ ] 7.3 Fortress spawning from the generator's structure pieces; bastion and fortress actors the generator places arrive in the world
- [ ] 7.4 The strider: lava walking, shaking out of lava, its rows
- [ ] 7.5 A test server runs 10 simulated minutes in each Nether biome without an error log, monsters below their caps

## 8. Bedrock-style Nether and End generation

Files: `crates/unastar_bedrock_codegen/`, `world/generator/bedrock/`, `world/generator/terrain*` (the shared terrain core for
the Nether). Depends on: nothing; `Dimension` of 1 only at the end. Needs: Q23.

- [ ] 8.1 Claims for the lane's rows
- [ ] 8.2 The model keeps the Nether's and the End's biomes and rules (`OVERWORLD_TAGS` becomes a table by dimension); `run_pass` takes the dimension; the Overworld's generated code and output hash do not change
- [ ] 8.3 Nether terrain from BDS's own random and the older height shape (Q23), biomes from `multinoise_generation_rules`, the capped and forest surfaces, the Nether carver
- [ ] 8.4 The 19 feature rules and their built-ins (delta, basalt columns and pillars, huge fungi, vines, fossils); each places blocks in a generated chunk of its biome
- [ ] 8.5 What the packs do not list, from the Java-style features and structures, each one a `provisional` entry
- [ ] 8.6 The End on BDS's own random (Q23): islands, pillars, Bedrock's one biome
- [ ] 8.7 A ratchet like `tests/bedrock_worldgen.rs` against the Q23 columns: biome and surface match, heights, bedrock

## 9. The End in play

Files: `entity/mob/` (shulker, in new files), `entity/projectile/` (bullet), `server/game/block_update/` (chorus flower). Depends on: 2;
the shulker itself can start now. Needs: Q22.

- [ ] 9.1 Claims for the lane's rows
- [x] 9.2 The shulker: peek, bullets, levitation, teleport, colours, shells; its rows (`entity/mob/life/shulker.rs`, `entity/projectile/homing.rs`; Q22 is still to be compared)
- [x] 9.3 End cities from the generator arrive with their shulkers and chests, the Bedrock-style ones also with the elytra in its frame
- [ ] 9.3b The elytra in the ships of Java-style cities: their chunks are made in Java's block states, which have no item frame
- [ ] 9.4 Endermen spawn over the End (at night, by the pack's rule; by day once 11.4 is in), none on the main island during the fight if Q21 says so; a projectile breaks a chorus flower (done)

## 10. Dragon fight

Files: `entity/dragon/` (new), `entity/end_crystal.rs` (new), `server/game/boss_bar.rs` (new), `command/exec/mobevent.rs`. Depends on:
5 for the exit portal and gateways; the actors can start now. Needs: Q21.

- [ ] 10.1 Claims for the lane's rows
- [x] 10.2 End crystals: placing, exploding (`entity/end_crystal.rs`), beams and healing (`entity/dragon/crystals.rs`), the pillars' crystals (`entity/dragon/fight/`)
- [ ] 10.3 The dragon: parts, phases, flight, breath and fireball, damage by part, healing (done, `entity/dragon/`); compared with Q21's timeline: flight, perch, breath, fireball, deaths, lost crystals (done); where its parts are, and when it turns on a player or comes down (open)
- [x] 10.4 As [dragon-fight.md](dragon-fight.md) says: `DragonFight` (in the End's world): first arrival, death, experience, egg, exit portal, gateways, respawn by four crystals; survives a stop and a crash in any phase
- [ ] 10.5 The egg teleports (done, `server/game/dragon_egg.rs`); the bed kills (explosions hurt it by part; beds with 11); a player that disconnects or dies in the fight gets the bar back (done, `entity/mob/boss/bar.rs`)

## 11. Rules of the dimensions

Files: `dimension/rules.rs`, `unastar-data/data/measured/dimensions.json`, `server/game/{respawn_anchor.rs,liquids/}`,
`entity/player_life/{sleep,respawn}.rs`, `world/{clock,light,weather}/`, `server/game/item_use/` (compass, in a new file).
Depends on: 1; the anchor's respawn on 2. Needs: Q8 to Q15.

- [ ] 11.1 Claims for the lane's rows
- [x] 11.2 Every field of `DimensionRules` from the measured file, with its evidence or a `provisional` entry; an unknown field fails the start
- [x] 11.3 Water evaporates from every source of it (bucket, dispenser, ice, command as measured); wet sponges dry; `Liquids::nether` from the rules, tested by the existing Nether lava replay in a real Nether world
- [x] 11.4 No sky: no daylight, burning, rain, snow, lightning or sleeping weather there; the brightness ramp per dimension
- [x] 11.5 Beds explode; anchors set a spawn point (`spawn_dimension` and `spawn_anchor` in the player record), are used up by respawns and explode elsewhere; replay Q9 and Q10
- [ ] 11.6 Who counts for the night skip with players elsewhere (Q15); clock and weather packets elsewhere (Q12)
- [ ] 11.7 Lodestone and recovery compasses with their position-tracking packets; a client may ask only for ids its inventory holds

## 12. Plugins

Files: `crates/unastar-api/`, `crates/unastar-api-macros/`, `crates/example-plugin/`, `plugin/manager.rs`, `server/game/plugins.rs`,
`ecs/events.rs`, `docs/guides/plugins.md`. Depends on: 2.

- [ ] 12.1 The 0.4.0 WIT with the additions of design.md, 11; a 0.3.0 plugin is refused with a message naming both versions
- [ ] 12.2 Events and actions per dimension; a real component reads the Nether's block while handling a break there, and the Overworld's in `on-tick`
- [ ] 12.3 `teleport-to`, `on-player-change-dimension`, `get-block-in`, `set-block-in`; tests with a dimension that is switched off
- [ ] 12.4 The guide and the example plugin

## 13. Every PR

- [ ] 13.1 `cargo fmt --all -- --check`; `cargo clippy -p unastar --all-targets -- -D warnings` (and the lane's other crates)
- [ ] 13.2 `cargo test -p unastar --lib --tests`; for 2 and 8 with `--features java-worldgen` or `bedrock-worldgen` where the tools are installed
- [ ] 13.3 The lane's rows with tests, evidence and `provisional`; `cargo run -p parity -- generate`, `-- check`, and `-- diff` in the PR
- [ ] 13.4 Quirk rows for copied oddities; `openspec validate --all --strict`; `bun tools/agents/check-links.ts`; `bun tools/agents/check-redactions.ts` for new captures
- [ ] 13.5 `review-change`: no `World` outside `dimension/` holds another one, no `within` in a loop over packets, actors or blocks

## Workflow follow-up

- When all lanes are in: `world.dimensions` becomes `done`, decision 0102 gets its measured numbers and the owner's answer, and
  the change is archived with its claims removed.
- Decision 0034 (bounding the Java-style session) should be built before a public server runs three dimensions for days.
