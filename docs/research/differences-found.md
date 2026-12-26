# Where ours differs from BDS 1.26.51

What the measuring sessions found that our code or data says otherwise, one line a fact, for the lanes that mend it. A line goes when the row's own test
reads the fixture and passes. "Ours" is the code on `join/wave-3` or the pull request named, read, not run.

| Row | BDS | Ours | Fixture (`crates/unastar-data/data/measured/`) |
|---|---|---|---|
| `mobs.raids` (systems) | the first wave comes 300 ticks after the raid began | 600 (#204) | `technical/raid_normal.json` |
| `mobs.raids` | the raid itself rings the village's bell as it begins and every 60 to 110 ticks while a wave is awaited; every villager runs to its bed and stays there until the raid is won | nobody rings it (#204) | `technical/raid_normal.json` |
| villagers and bells (`minecraft:villager_v2`, `behavior.hide`) | a bell a player rings sends every villager of the village to its bed for about 600 ticks; an illager in sight does not | nobody hides | `technical/raid_bell.json` |
| `mobs.raids`, `minecraft:can_join_raid` | raiders summoned beside a raid can be counted in: the next wave then waits for them, and the bar holds their health; what triggers it is not known | nothing lets others join (#204, read in the code) | `technical/raid_join.json` |
| `mobs.raids` | a raid goes on after a restart, in the same wave with the same raiders | not saved (#204) | `technical/raid_restart.json` |
| `mobs.raids` | `raid.horn` again every 600 ticks while a wave lives, from a raider's place | once a wave (#204) | `technical/raid_restart.json` |
| `mobs.raids` | the victory bar is sent for 600 ticks | 200 (#204) | `technical/raid_normal.json` |
| `minecraft:ravager/break_blocks` | breaks what has its own shape less than 0.1 beside its box, standing still too; stems, saplings and flowers only when it stands in their cells | every listed block whose cell is within 0.2 (#214, `life/trample.rs`); the list itself is right | `technical/trample.json` |
| `minecraft:ravager/behavior.delayed_attack` | `attack.strong` sounds as the swing begins; the hit, 6 ticks later, has the actor event `StartAttacking` and the sound `attack` | no actor event, one sound, with the hit (#214) | `technical/ravager.json` |
| `minecraft:ravager/ravager_blocked` | a block that stuns the ravager pushes the player 0.6, any other 1.2 | always 1.2 (#214) | `technical/ravager.json` |
| minecarts of every kind (#172, `vehicle/damage.rs`) | a blow takes 8 a point of damage; mends 1 a tick only under 20 of 40 | 10 a point, mends up to 40, like boats | `technical/vehicle_sums.json` |
| `minecraft:tnt_minecart/explode` (#172) | a fall sets it off from 4 blocks on, a crash never | from 3 blocks | `technical/tnt_carts.json` |
| boats (#172, decision 0101) | moved by the server from the keys, by the step in `tools/bds-sweep/boat_model.py`; a reported place counts only within 0.1 | the client's report is taken within a speed bound; 0.04 a tick, 0.9 kept; the client's yaw | `technical/boats.json`, `technical/boat_reports.json` |
| `minecraft:boat`, `chest_boat`, `shulker_box`, `banner_pattern` (items, stack size) | 1 | 64 | `stack_sizes.json` |
| `minecraft:unknown` (blocks, network hash) | sent as `0xfffffffe` | 147887818 | seen by the pick session |
| creative block picks (`inventory/pick.rs`) | wall signs, double slabs, crops, lit blocks and the like give their ordinary item; with data, a block with a block actor gives its item with the lore `(+DATA)` | nothing in both cases | `block_picks.json` |
| `minecraft:beacon` (#211, `power/beacon.rs`) | reaches 21 blocks (51 on four layers) from its corner to all four sides; an illegal second power is taken as paid and never given | 20 (50) to the north and west; refused | `technical/beacons.json` |
| Frost Walker (#211, `boots.rs`) | freezes a square, 2 blocks and one a level to each side | a circle of that radius | `technical/frost.json` |
| a walk reported short of its inputs, with a false `pos_delta` (`player_life/authority.rs`, `slowed` and `trusted`) | pulls its own copy to the reported place, 0.005 an input, and ignores the `pos_delta`: its speed stays 0.2159, no correction | takes both at once: the copy's speed becomes the claimed one, up to 4 blocks a tick on each axis, and the next input may then be reported anywhere up to that far ahead and still counts as slower (read in the code, not run) | `technical/claims.json` |
| `minecraft:conduit` (#211, `power/conduit.rs`) | takes one monster by chance and stays with it until it is dead; the next one 80 ticks after the last blow | the nearest one at every look, 40 ticks after | `technical/conduits.json` |
| `ItemStackRequestPacket` (`inventory/engine.rs`) | a take, place or drop of 0 or more than 64 ends the connection (`PacketViolationWarning`, terminating) | the request is refused, the player stays | seen by the random lists (`technical/scenarios/conservation.js`), three times |
| crafting requests (`inventory/engine.rs`, D15) | a craft whose result is taken in part or not at all is `Success`, and the rest is gone | refused, nothing changes. A loss for the player only: whether to copy it is a choice (decision 0111) | `technical/crafts.json` |
| `SwapActionData` with an empty slot | refused: `Failedtovalidatedstslot`, or `Failedtovalidatesrcslot` if the first is empty | swapped | `technical/crafts.json` |
| screens that close with something in the grid, in a trade's slots or on the cursor (`inventory/mod.rs`, `return_ui_items`) | it stays in the hidden slots until that screen is opened again; `/clear` empties the cursor, not the grids | goes back to the inventory | `technical/crafts.json`, `trade_left.json` |
| `world.fire` (`fire/mod.rs`, `TICK_DELAY`) | the first turn in the tick it is lit, then every (30 to 39) / `randomTickSpeed` ticks, rounded up; at speed 0 never | first after 30 to 39 ticks, whatever the speed | `technical/fire_ages_3.json`, `order_fire.json` |
| frosted ice (#211, `block_update/frosted_ice.rs`) | the first step after 20 to 40 ticks like the others; every wait divided by `randomTickSpeed`, at 0 it never melts | first after 60 to 120 ticks, whatever the speed | `technical/melting_1.json`, `melting_20.json` |
| fall damage of horses, donkeys, mules, llamas, camels, frogs and goats (`mob/native.rs`, `combat/fall.rs`) | from 8 and 24 blocks a horse or llama loses 1 and 9, a camel 1 and 17, a frog 0 and 16, a goat 0 and 11 | 5 and 21 like every other mob (read in the code) | `mobs/census.json` |
| villagers' trades (#175, `inventory/engine/trade.rs`) | an offer of a tier the villager has not reached is sold to a client that asks for it | refused. A glitch of BDS: whether to copy it is a choice (decision 0111) | `technical/locked_offers.json` |
| the jump key of camels and horses (#169, `mob/mounts/steer.rs`, `jump_share`) | held `n + 1` inputs: charge `10 n`, from 10 on `80 + 20 / (n - 9)`; share `0.4 + 0.4 × charge / 90`, all of it from 90. Held 2, 14 and 40 inputs: 0.44, 0.78, 0.76. During the rest after a dash it does not charge | `0.4 + 0.5 × charge / 90` with `n + 1` for `n` (0.51 for 2 inputs), full however long it is held; charges during the rest too | `technical/camel.json` |
| a llama's screen (#169, `mob/mounts/screen.rs`, `contents`) | `InventoryContent` has 2 slots without a chest and 2 + 3 × strength with one | all of the llama's slots | `technical/llama_chest.json` (the packets are in the note, "A llama's slots") |
| an input whose pitch is no number | thrown away, the player stands still for it | the simulation glides as at a pitch of 90 (`movement-diff simulate`; whether the server lets such an input reach it was not looked up) | `tools/movement-diff/corpus-nan.json` |
| `mobs.raids`, the bar (`mob/raid/mod.rs`) | reaches 42 blocks up from the village's middle, not 43 (64 to the sides, as ours) | 44 | `technical/raid_watchers.json` |
| `mobs.villages`, standings (`mob/village/standing.rs`, `KILLED_CHILD`) | killing a child costs 2, as a grown villager | 5 | `technical/village_standings.json` |
| `mobs.villages`, bounds (`mob/village/settlement.rs`, `JOIN`) | a bed up to 64 blocks outside the bounds joins, 96 from the only bed; at 97 it belongs to none, at 98 it begins its own village | 32 at most | `technical/village_bounds.json` |
| a block set into a player (`unastar-rules/src/movement`, `push_out`) | pushes it out at 0.1 an input, away from the mean middle of the blocks it is in, round a closed side; fills the speed up to 0.1 and never lowers it; the keys still move the player, so a sprint gets through | nothing on `join/wave-6`; the unfinished `feat/movement-pushed` takes the nearest block alone, knows no closed side, and sets the speed, also a higher one, before and after the keys | `testdata/bds-1.26.51-movement-closing.json` (`crates/bds-sweep`), the rule in the movement note |
| a player that a piston, its blocks or a shulker box moves (`redstone/live.rs`, `push_actors`; `blocks.shulker_box`) | BDS moves its own copy of the player, on its own tick, as any other actor; slime gives it a speed of 1.0, honey carries it 0.5 | players are left out: their client is trusted to move itself | `testdata/bds-1.26.51-movement-moved.json` (`crates/bds-sweep`) |
| what a player can stand on (`player_life/authority.rs`) | boats and chest boats (0.455), shulkers (with their lid), a happy ghast (4.0); not minecarts | no actor (read; #131 works on it) | the same |
| `minecraft:villager_v2/behavior.make_love` (`mob/village/love.rs`, `COOLDOWN_TICKS`) | two villagers with bread and two free beds have the second child 330 to 400 ticks after the first. 3 loaves a parent and child, as ours | both rest 6,000 ticks after a birth | `technical/village_children.json` |
| the hurt time after a hit (`player_life/pvp.rs`, `at_tick: Some(arrived)`; decision 0046) | counts from the tick in which an attack is carried out: arriving 9 apart and carried out 14 apart, both hit; 12 and 6, only the first | from the tick the attack's packet arrived in | `pvp-race-silent.jsonl` (`crates/unastar/src/server/game/testdata`) |
| what wears armour (`server/game/durability.rs`, `armour_wears_from`, on `join/wave-8`) | `fire` and `lava` do as well: one on every worn piece for each hurt that lands | neither is in the list | `technical/armour_hurts.json` |
| how long Fire Protection lets its wearer burn (`mob/combat/enchant_armour.rs`, `left_by`, on `join/wave-8`) | 15 % less a level, the levels of all worn pieces added up: IV and I burn for 40 of 160 ticks, IV and II for 16 | by the highest level alone: 64. #313 adds them up now | `technical/armour_hurts.json` |
| a touch of fire while the player burns (#313, `player_life/environment.rs`, `touch_fire`) | sets the burning to its full length | added a tick to it; #313 sets it now | `technical/armour_hurts.json` |
| **actors of a world BDS saved** (`item/nbt.rs`, `DiskNbt::string`, read by `mob/persistence/load.rs`; still so on `join/wave-8`) | puts the 8 bytes of the key an actor is stored under into its record, as a string that is no text | refuses the whole actor as soon as those bytes are no UTF-8 ("Keeping a stored actor this server cannot run"): it stays in the world file and is not in the game. The first 127 actors of a session can be read, after them about every second one cannot (2,440 of the first 4,999). Of a world of ours that BDS had open for ten seconds, all 11 villagers and the golem were gone for us | seen in the two-way village test (`tools/bds-sweep/village_world.py`) |
| the key an actor is stored under (`storage/keys.rs`, `entity_data_key`) | `actorprefix` and the id's upper half with its sign turned, then its lower half, both with the high byte first: -8589934536 is `00000002 00000038`, 1721553966012522895 is `e81bcfcb fdd7618f` | the id with the low byte first. Each server finds the other's actors by the chunk's list, but saves them under its own key and leaves the old record where it is: 42 orphans after ten seconds of BDS, 37 more after ours | the same test |
| villagers, golems and cats of a village (`mob/village/record.rs`, `saved.rs`) | each one's record names its village: `DwellingUniqueID`, the id as text. **BDS believes a village record only with it** | not written, so BDS deals all beds out anew, forgets every job site and deletes a village of one villager. With this one field added to our world, BDS kept everything | `tools/bds-sweep/village_world.py`, `--patch dwelling` |
| what a village thinks of a player (`mob/village/standing.rs`) | fades by 1 towards 0: a bad standing every 12,000 ticks (`BDTime`), a good one every 120,000 (`GDTime`) | does not fade; `BDTime` and `GDTime` are written once and never moved on | the same, `--patch players ...` |
| the same | 10 is the most | 30 (`LIMIT`) | the same |
| the same | a villager a village takes in for the first time, a newborn child too, gives 5 to every player the village knows (`first_founding_reward`) | nothing | the same |
| the same | a trader's second tier, reached by a player's trades, gives that player 1 (eight trades: 0 before, 1 after) | 2 (`NEW_TIER`); its further steps 3, 4 and 4 are not measured | `native-steps-...` of the same test |
| the weight of a job site in `POI` (`mob/village/saved.rs`) | by the job: cleric 8, cartographer 6, armorer, butcher, fletcher, toolsmith 5, fisherman, mason, shepherd 3, farmer 1 (librarian, leatherworker, weaponsmith to come). What it does is not known | 5 for all | the same |
| `last_worked` in `DWELLERS` (`mob/village/saved.rs`) | the tick a villager last worked | neither written nor read | the same |
| the flat world (`world/generator/flat.rs`, `FlatGenerator`) | four layers at the floor of the world: bedrock at y -64, dirt at -63 and -62, grass at -61, air above; plains (biome 1) in every section; nothing decorated. Everybody's first spawn is the middle of block 0, -60, 0, without a scatter (418 joins, many seeds). `level.dat`: `Generator` 2, `SpawnX` and `SpawnZ` 0, `SpawnY` 32767, `BiomeOverride` `minecraft:`, `FlatWorldLayers` as in the fixture; only the one sub-chunk -4 of a chunk is saved | the same four layers from y 0 to 3, `SURFACE_Y` 4, so one stands at 4 and spawns at 0, 4, 0. A flat world of BDS opened in ours goes on 64 blocks higher where it was not generated, ours in BDS 64 lower | `flat_world.json` |
| the hotbar switch (`MobEquipment`) | waits for the player's next input like an attack, in the order sent; an attack that names another slot or item than the one held when its turn comes does not hit | applied by kind of packet (batch 8) | `pvp-race-switch-attack.jsonl` (`crates/unastar/src/server/game/testdata`) |
| the pull of a lead (`mob/leash/mod.rs`, `pull`) | measured from the middle of the front of the mob's box to the middle of the holder's; whether it counts 0.3 is asked of a speed that has gravity in it, also at rest | the same spring and numbers, but from feet to feet (`holder_feet`); whether a standing mob's speed holds gravity there was not looked up: without it a standing cow would get 0.3 too | `technical/lead_pull.json` |

## What BDS needs in the villages we save

Our server (batch 7) saved two villages: ten villagers with beds, job sites and a bell, a golem and a cat; and one villager with one bed. BDS 1.26.51 opened copies of that world for 200 ticks (`copy6000`: 6,000). The `p_` copies were changed first:
in all four each of the 13 actors got `DwellingUniqueID`, a string with the id its village has in the keys `VILLAGE_Overworld_<id>_...`; the last three also got eleven players in `PLAYERS` and other times in `INFO`. Everything else is as ours
wrote it. Fixture: `technical/village_takeover.json`; made by `tools/bds-sweep/village_world.py` (`make`, `bds --patch`).

| Copy | Changed first | Villages left | Beds as ours had them | Job sites as ours had them | Bell claimed | Standings afterwards |
|---|---|---|---|---|---|---|
| `copy200` | nothing | 1 of 2 | 0 of 10, all dealt out anew | 0 of 10, none at all | by all ten | -1 became 10 |
| `copy200again` | nothing; BDS's second start | 1 | those of the first start kept | all ten taken again, 4 of them by the villager that had it | kept | 10 |
| `copy6000` | nothing | 1 of 2 | 0 of 10 | 0 of 10, none at all | by all ten | 10 |
| `p_dwelling` | `DwellingUniqueID` | 2 | 10 of 10 | 10 of 10 | by all ten | -1 became 0 |
| `p_bad` | the same; `BDTime` 10 ticks past, `GDTime` to come | 2 | 10 of 10 | 10 of 10 | by all, and the child born meanwhile | -30 -20 -15 -10 -5 -1 1 5 10 20 30 became -24 -14 -9 -4 1 5 6 10 10 10 10 (1 for the time, 5 for the child, 10 at most) |
| `p_future` | the same; both times to come | 2 | 10 of 10 | 10 of 10 | by all ten | all eleven unchanged, 20 and 30 too |
| `p_good` | the same; `GDTime` 10 ticks past, `BDTime` to come | 2 | 10 of 10 | 10 of 10 | by all ten | the bad ones unchanged, 1 5 10 20 30 became 0 4 9 10 10 |

- **Needed: `DwellingUniqueID` in the actor's record**, for villagers, golems and cats alike. Nothing else was, not even `last_worked`, `PreferredProfession` or the bell in `POI`, which ours leaves out: BDS puts them in itself.
- `RewardPlayersOnFirstFounding` (byte), which ours leaves out, was 1 afterwards in all villagers that named their village (they brought no 5), and 0 in the ten that were taken in anew, in the one whose village was deleted and in the newborn child (they had brought their 5). So 1 seems to
  say that the 5 is still to be given.
- `BDTime` and `GDTime` are moved on by BDS, 12,000 and 120,000 ticks from the look at which they were past. Ours writes them once, so in an older world of ours both are long past: every bad and good standing loses 1 at BDS's first look, no more than that.
- The ids, of villages and actors, may be ours. The keys the actors are stored under are another matter, above.

## Which actors come back whole in the other server

A menagerie, everything in it twice, with 130 actors made and killed in between, so that on BDS the second set's ids lie past the 127th; made by our server (batch 7) and by BDS 1.26.51, then opened by the other one for 20 seconds and by ours as a control. `tools/bds-sweep/actors_world.py`. In the control everything came back but
an experience orb and an arrow, whose time was up, and what is said of effects below. BDS had no complaint about anything of ours.

| What | Ours opened by BDS | BDS's opened by ours |
|---|---|---|
| anything whose id is past the 127th of its session | | **not in the game**: 16 of 16 named mobs of the second set, all 16 of the first set are (the key's bytes, above) |
| tamed wolf and cat: collar, sitting | whole | whole |
| their owner | **lost**: ours writes `OwnerNew` (long) -1 and keeps the owner in `OwnerUUID`, a tag of ours that BDS drops with its first save, so the owner is gone for ours as well then. BDS writes the player's unique id into `OwnerNew` (-4294967295 here), and the pet stays tame without an owner when it is -1 | kept |
| horse, donkey, llama: tame, saddle, armour, carpet, chest and what is in it, health and speed | whole | whole |
| pig with a saddle, calf and its age, cow tied to a fence, the knot, allay with a diamond, fox with an emerald, axolotl's colour | whole | whole |
| sheep's colour | whole | whole |
| a shorn sheep | (none was shorn by then) | `Sheared` 1 is not read or written; BDS keeps it there, not in the groups alone |
| slime | a medium one (`Variant` 2) **becomes small**: BDS goes by `Size` (byte), which ours does not write; in BDS's own it is 1, 2 or 4, as `Variant` | whole for a small one, but ours drops `Size` |
| zombie: name, helmet, sword, health, tag | whole | whole |
| its Speed effect | not in our record | **lost**: ours neither reads nor writes `ActiveEffects` of a mob, so our own restart loses it too |
| a mob's `CustomNameVisible` | 0 | BDS has 1 in every mob `/summon` named; ours makes it 0 |
| armor stand with armour, sword, pose | whole | whole |
| chest and hopper minecart with items | what is in them is whole, but see the next row | whole |
| how high a vehicle stands | **every minecart sinks a block into the ground**: BDS saves a vehicle's origin, 0.35 above the feet of a minecart of any kind and 0.375 of a boat, ours the feet. A pig in such a cart was gone after 20 seconds, twice of two; it probably suffocated. A boat BDS pushes up by itself | a cart starts 0.35 too high and drops; ours then saves it at its feet |
| pig in a boat | still in it. Ours writes `LinkID`, BDS `linkID` | **the boat is not in the game**, the pig stands there alone: ours reads `LinkID` only (`riding/persist.rs`, `PLACE`) and refuses an actor whose links have none ("LinksTag is not a short list of links"). So it goes with every boat, minecart and mount that has a rider |
| copper golem | its time to the next stage is lost (`TimerRemaining`, `TimerSpan` are names of ours) | whole but for that time |
| end crystal, arrow, dropped stack | whole | whole |
| item frame and glow item frame with an item | whole | whole |
| painting | whole | **falls off the wall and lies there as an item** when it looks north or south: ours reads `Dir` first (`mob/persistence/load.rs`). BDS's `Direction` is 0 south, 1 west, 2 north, 3 east, and its `Dir` the same with 0 and 2 changed over (ten paintings on all four sides; ours writes `Direction` into both) |

Seen on the way: `/summon KIND NAME PLACE` gives a minecart, a boat and an end crystal no name on BDS; ours names them.

## The two-way test again, with #334 and fix/village-records

Server program `w8a`: #334 at ac7364aa7 and fix/village-records at 47a4e2a0a, without fix/mob-records. Each world went back and forth; the numbers are read from the saved world and asked for in the game after every step (`actors_world.py open`, `count`; `village_world.py bds`, `ours`).

| Chain | Expected | Came |
|---|---|---|
| menagerie of BDS, in ours | all 38 named mobs, 19 on either side of the 127th id; 6 riders, 2 leads | 38 of 38, 6 of 6, 2 of 2 |
| ... in BDS again, in ours again | the same | 36, then 35: who sat in the two minecarts (the carts sink, below), a pig and a tamed wolf that had got in before the other pig; and the other wolf, which ran over the edge of BDS's ground: ours had made 754 chunks around it with the ground 64 blocks higher, and it was seen falling at y -65.7 |
| menagerie of ours, in BDS, in ours again | 38 | 36 and 36: the two pigs in minecarts |
| menagerie of the older program (`w7`), in ours, in BDS, in ours again | its 32 | 32, 32, 32 |
| records: every actor once, under BDS's key | none left behind, none twice | all listed ones under BDS's key, no id twice, no list entry without a record; left behind: 0, but for actors of chunks without ground (below) |
| villages of ours, in BDS, in ours | 11 beds, 8 job sites, the village of one villager, standing 7 | all of it, in both steps |
| villages of BDS, in ours, in BDS, in ours | the same | all of it, in all three |
| villages of the older program, in ours, in BDS, in ours | 11 beds, 10 job sites, the village of one; standing -1 fades to 0 | all of it, 0 |
| the fletcher's tier, experience, ten offers | tier 1, 16, 10 | the same in all eleven worlds, and on the screen in seven of eight visits; in the eighth, on BDS, it was night and no screen came |

What is left:

- **A chunk of BDS that has a list of actors and no ground**: BDS saves the list of a chunk it has not saved itself. Ours finds no chunk, makes a new one with an empty list, and its actors are gone from the game, their records left behind: all 8 that stood in such chunks (7 in one world, 1 in the other), and no others.
- **Vehicles are saved at their feet**, 0.35 (minecarts) or 0.375 (boats) too low, as the table above says.
- **A villager that sleeps opens no trade screen on BDS, and the click wakes it** [`trade_asleep`: 6 of 6 asleep, 76 of 76 awake got a screen, at any hour]. That is why BDS opened none at night (22,000 on the clock); ours opened one at that hour in the step before.

## The two-way test, round two: with fix/mob-records

Server program `w8b`: fix/mob-records at 8871a9301 and fix/village-records at 0e2d720cf. New menageries (`actors_world.py make`), now inside a glass wall so that nobody runs over the edge of BDS's ground; `actors_world.py state` reads each point below out of every saved world, and on the worlds of round one it finds every fault listed above.

| Point | Expected | Came |
|---|---|---|
| menagerie of BDS, in ours, in BDS, in ours | 38 named mobs, 6 riders, 2 leads | 38 in every step; riders 6 of 6, leads 2 of 2 |
| menagerie of ours, in BDS, in ours, in BDS | the same | the same |
| menagerie of the oldest program (`w7`), in ours, in BDS, in ours | its 32 | 32 in every step, and its carts and boats at BDS's height from the first step on |
| carts 0.35 and boats 0.375 above the ground, the pigs in the minecarts alive on BDS | all | all |
| paintings on all four walls | 10 | 10, none fell; `Direction` and `Dir` as BDS has them |
| the zombie's Speed | what is left of it | 18,080 ticks, then 17,073, 16,051, 15,036 |
| shorn sheep, medium slimes, the copper golem's `TimeStamp` | kept | kept |
| ids | the same | all 62 actors of BDS's menagerie that were still there after two steps |
| pets of BDS, clicked by their owner, on BDS after a visit in ours | obey | 4 of 4 |
| pets of ours, in ours after BDS dropped `OwnerUUID` | obey | 4 of 4 |
| pets of BDS, in ours; pets of ours, on BDS, also after BDS had met the player | (decision 0082: not before the players are taken over) | 0 of 4; 0 of 4: `OwnerNew` keeps our id, which BDS does not know |
| villages of BDS, in ours, in BDS, in ours; villages of `w7`, the same | 11 beds, 8 and 10 job sites, the village of one, standings | all of it in every step |
| villages of ours, in BDS, in ours | 11 beds, 9 job sites, the village of one, standing 7, the fletcher's tier, experience and ten offers | all of it, in both steps |

What is left:

- **Every mob that was in ours moves at speed 0.7 on BDS.** Ours saves `health` alone of the attributes (with a horse's speed and jump strength, a zombie's `follow_range` and `knockback_resistance`), and BDS does not fill the others in from its own files but takes bare defaults, tells its players so
  in `AddActor`, and saves them: `movement` 0.7 (a sheep's own is 0.25, a villager's 0.5, an iron golem's 0.25), 0.98 for a zombie with Speed II; `follow_range` 16 (villager 128, golem 64, llama 40, allay 1024); `knockback_resistance` 0 (golem and armor stand 1); `underwater_movement` 0.02
  (axolotl 0.2); a donkey has no `horse.jump_strength`, a tamed cat no `attack_damage`. It was so in round one as well, where the comparison left the attributes out. What BDS saves for 18 kinds: [`saved_attributes`].
- Fields ours leaves out come back from BDS as 0: `OwnerNew` of a mob nobody owns (-1 on BDS), `LoveCause`, `NaturalSpawn` and `Surface` of an animal that spawned by itself (1).
- **The 8 animals of chunks without ground are in the game now.** Some still fall out of the world: BDS's ground is missing there, ours makes its own 64 blocks higher, and a sheep that stood at y -60 was at -78.8 a second later. That is the height of the flat world (#332).
- The rest of the 18 animals of that world go by a rule both servers share: one that spawned by itself is gone at once when the player is more than 128 blocks away. BDS showed it too (0 of 18 left after a player went from x = 0 to 201 in five steps). In a short visit some stay on BDS, because it gets to
  far chunks only after ten seconds or more; ours has them at once.
- **Ours saves a villager with work without offers** until a player has opened its screen; BDS rolls them when it takes its work, and rolls them for ours when it opens the world. Players see no difference, but whoever reads our record does.

## The trader a world sends

BDS: [technical-bds-1.26.51.md](technical-bds-1.26.51.md), last section. Ours: `entity/spawning/wanderer.rs` on `main` at b0af1bec5, read, not run.

| | BDS | Ours |
|---|---|---|
| the chance at a look, by days without one | 25 % a day, 75 % at most (152 looks at 0, 1, 2, 3, 4 and 100 days) | the same, and then one in ten of those: at 3 days 7.5 % |
| where it needs to be | a village with villagers and a bell; it waits for one | anywhere within 48 blocks of a player, a bell only if there is one |
| where it appears | 1 to 4 blocks from the bell | up to 48 blocks from the bell or the player on both axes |
| announced and arrived | two steps: the announcement stays (`isSpawningWT`) until a village is near; looks wait meanwhile | one step; one that finds no place is forgotten |
| the days | back to 0 with the announcement | back to 0 with the arrival |
| the record | a fourth field `existingWT` once one came | `from_record` takes exactly three fields and leaves the record of such a world unread, so the count starts anew |

## How far a villager looks

BDS [`village_reach`]: for work, a bed and a bell 16 blocks to the west and north and 15 to the east and south, 4 down and 3 up. Ours (`PLACE_REACH` in `entity/mob/village/mod.rs`, fix/village-records at 0e2d720cf, read, not run): 16 and 4 on every side, so a place 16 east or south or 4 up is taken where BDS leaves it. For a bell ours looks 32 and 12 (`BELL_REACH`), twice and three times as far as BDS.

That is how a place is found that the village does not know. **What it knows BDS gives to any of its villagers, 60 blocks away too** [`village_pool`]; in ours each villager has only what lies within its own reach.

## Golems and cats that come to a village

BDS [`village_newcomers`]; ours: `entity/mob/village/census.rs`, fix/village-records at 0e2d720cf, read, not run.

| | BDS | Ours |
|---|---|---|
| who has to have worked for a golem | 7 of ten villagers were too few where one of the ten was a nitwit (two sessions, no golem in 8,000 ticks), 8 of ten were enough | three in four of those **who can work**: nitwits and children are left out, so 7 of 9 are enough there |
| how often a cat is tried | on a beat: every 1,200 ticks to the tick | at random, one tick in 700 |
| the same in both | no cat for three villagers with beds, one for four; within 8 blocks of the middle; a golem about every 600 ticks when one is missing (ours 700) | |

## A piston whose head is broken

BDS [`piston_heads`]; ours: `server/game/redstone/pistons.rs`, fix/piston-front-taken at 9a974cbec, read, not run.

| | BDS | Ours |
|---|---|---|
| the head broken while extended | the piston breaks one tick later and drops | the piston stays, extended |
| something put in the head's place, then power off | never happens: a piston without a head breaks as soon as anything is set there | `retract` spares what stands there and pulls nothing |
| the head broken in the first tick of the way out | the piston stays without a head and works on, until something is set in its place | |
| the place broken into which a sticky piston is pulling a block | that block is lost without a drop | not looked at |
