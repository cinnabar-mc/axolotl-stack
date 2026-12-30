# Unastar

**Unastar** is the planned high-performance Minecraft: Bedrock Edition server implementation built on top of the Axolotl Stack.

> **Status:** Active implementation; compatibility gates still in progress.

## ðŸŽ¯ Goals

Unastar aims to be more than just "another server software." It is designed to be the reference implementation for `Jolyne` and `Valentine`.

### ðŸš€ High Performance
- **ECS Architecture**: Leverage Entity Component System (ECS) patterns (likely via `bevy` or `hecs`) for cache-efficient entity ticking.
- **Parallel Execution**: Offload heavy tasks (chunk generation, compression, encryption) to worker threads while keeping the main logic loop fast and predictable.

### ðŸ§© Modularity
- **Plugin System**: Design a robust plugin API (possibly Wasm-based or dynamic loading) to allow community extensions without recompiling the server.
- **Behavior Packs**: Native support for vanilla Behavior Packs for entity and block definitions.

### ðŸ›¡ï¸ Reliability
- **Crash Resilience**: Isolate subsystems so a scripting error doesn't take down the whole server.
- **Strict Compliance**: Follow the pinned Bedrock protocol version and publish compatibility only after the roadmap smoke gates pass. Broad all-client-version compatibility is a goal, not current evidence.

## ðŸ”® Roadmap

1.  **Core Loop**: Implement a stable 50ms tick loop with `Jolyne` networking integration.
2.  **World Management**: Chunk storage, loading, and serialization (LevelDB/Anvil).
3.  **Entity System**: Basic entity spawning, movement, and tracking.
4.  **Interaction**: Block breaking/placing and inventory management.

## Configuration

`unastar --capabilities` prints one JSON line and exits before reading
`UNASTAR_CONFIG` or opening a world. It reports `protocol`, `game_version`,
`generators` (the available `world.generator.kind` values) and `transports`
(the accepted `server.transport` values). Default builds advertise `bedrock` and
`runtime_overworld` even before their local inputs are installed.
For worlds that need no worldgen data at startup, the default choices are `super_flat`
and `void_spawn_platform`. The `java-worldgen` feature adds `java`, while
`bedrock-worldgen` bakes in the default packs for `bedrock`.
The boolean `runtime_data` reports support
for loading packs independently of generator selection.

For benchmarks, `--bench-out <file.jsonl>` writes a line per tick (time by stage, actors, chunks,
bytes sent, drops, skipped ticks), `--bench-seed <number>` makes the ticks' random rolls repeat, and
`--bench-summary <file.jsonl>` sums such a file up instead of starting a server
([tools/perf](../../tools/perf/README.md#measuring-a-running-server)).

Set `server.data_dir` or `UNASTAR_DATA_DIR` to a BDS install, a bedrock-samples
checkout, or a behavior pack. A nonempty environment value takes precedence.
Relative paths start at the working directory. The process loads the base once,
before worlds and listeners. Restart to change it.

With no directory, a missing path or an empty pack, flat and void worlds use
native registries and minimal join packets. Pack-dependent mechanics, including
mob definitions, recipe documents, trades and localized text, need the pack.
See [base data](../unastar-data/README.md) and [optional join packet bodies](data/bds-1.26.71/README.md).

A start keeps what is small but slow to derive for the next one, in `worlds/.unastar-cache`:
the terrain resources of a verified Java JAR and the world spawn found in generated terrain.
`UNASTAR_CACHE_DIR` names another folder, and an empty value turns this off. Every file is made
again when an input or the server binary changes. A damaged file or a folder that cannot be
written never stops a start, and the folder can be deleted at any time. It holds data of the
operator's own game files, so do not publish it.

The server loads `unastar.toml` from its working directory and creates it when
missing. [`unastar.toml`](unastar.toml) in this crate is the canonical commented
template embedded in the binary; the workspace-root sample is an exact copy of it
(a test compares the two byte for byte). Regression tests also load both samples
and a newly generated file and compare their effective settings with the Rust
defaults.

All defaults, including both samples, enable Xbox Live authentication with
`server.online_mode = true`. Offline mode requires an explicit `false`.
Unknown keys in the root, server, world (including bounds and generator variants),
gameplay, autosave, players, spawn-rule, and spawn-location tables are rejected rather than silently
ignored. Enumerated values parse strictly: `server.default_gamemode` must be one of
`survival`, `creative`, `adventure` or `spectator` (lower case), like `difficulty`
and `block_network_ids`, so a typo is a load error instead of silent survival.
After parsing, a `rect` world bound with `min_x > max_x` or `min_z > max_z` is
refused, since it would leave every chunk outside the world.

`world.bounds` (`infinite`, `radius` or `rect`, inclusive chunk coordinates) limits
terrain generation on every path, the inline generators and the generation pool
alike: a chunk outside the bounds is generated as all air (it still exists, so the
client can mesh the border). Chunks already in storage load as stored. The generator's
spawn search is centred inside the bounds and treats chunks outside them as air, so a
generated spawn is always in a bounded chunk. A spawn rule `location` outside the
bounds fails config load, and startup fails if the resolved world spawn (for example a
flat world's template spawn) is outside them.

World storage is selected with `world.storage_provider = "level_db"` (default)
or `"blaze_db"`; `world.blazedb_cache_chunks` defaults to `4096` and applies only
to BlazeDB. World data is in `worlds/<server.level_name>/db` (`worlds/default/db` by default) relative to
the working directory. The old sample's `[world.storage]` table and its `data_dir`,
`leveldb_enabled`, and `save_on_shutdown` keys were never supported and now cause
a configuration error: remove that table and use the supported `[world]` keys.
Player storage remains configured separately under `[players]`.

A `server.properties` of BDS in the working directory sets what `unastar.toml` does not
([docs/guides/server-properties.md](../../docs/guides/server-properties.md)). The resource packs a world lists in its
`world_resource_packs.json` are read once at the start and offered at the join
([docs/guides/packs.md](../../docs/guides/packs.md), `src/server/packs.rs`). Its behaviour packs are laid over the vanilla data
before the registries freeze (`src/registry/addons`). What follows from the data alone is compiled in
`src/server/game/content.rs`: once per process for servers without packs, for each server with packs on its own.

### Rules and protection

`[gameplay]` says whose game a world plays and how much of what players can get away with is closed
([decision 0114](../../docs/decisions/0114-choose-rules-and-protection-not-single-switches.md)):

| Key | Values |
|---|---|
| `rules` | `"bedrock"` (BDS 1.26.51); `"java"` is planned |
| `protection` | `"vanilla"`: BDS with its confirmed glitches. `"standard"` (default): without duplications and what only a modified client can do. `"competitive"`: also without glitches that give an edge, and judged tighter |
| `exceptions` | single entries otherwise than the tier: `["allow:fast_breaking", "block:air_breaking"]`. An unknown name stops the start and lists the nearest ones |
| `on_violation` | besides the right result, which a client always gets: `"correct"` nothing, `"log"` a line, `"kick"` also a kick for a client that goes on |

[docs/guides/protection.md](../../docs/guides/protection.md) lists every glitch and check with its tier and its
evidence. It is made from the register in `src/protection/register.rs`, the only place that knows them; code asks
`Protection::of(world).allows(Exploit::…)`, or a `Guard` in a system. Today `competitive` closes nothing more than
`standard`, because what only it closes is not built yet. The server logs the tier and the exceptions when it starts.
`block_breaking`, the setting before this one, still works and logs what to write instead.

No setting gives anybody rights or lifts the limits below.

## Client input limits

Each session queues up to 2,048 decoded packets. The tick rotates the first session and
routes each session's batches in order. Once it has routed 256 packets for that session,
it finishes the batch and leaves the next one for the next tick. A batch can contain
1,600 packets. A session waiting for decoded bytes or holding shared bytes across a stalled
write can release a partial batch so the tick can free those bytes.
A leaving player gets the same turn before the server saves and despawns them.
The server drops any remaining backlog and logs its size at debug.

An account plays in one session at a time. A join leases the account before it reads the player's record, and the
tick loop gives it back once the leaving player is despawned and its record kept for the next save. Until then another login with that account
is refused with a `Disconnect` (reason `Loggedinotherlocation`), also right after a lost connection
([decision 0113](../../docs/decisions/0113-lease-an-account-to-one-session.md)).

Queued packets are also bounded in bytes (`network/inbound.rs`,
[decision 0078](../../docs/decisions/0078-bound-inbound-memory-by-decoded-size.md)). Before a
packet is decoded, its session is charged the most memory it can decode to (48 bytes per
wire byte), and the charge is held until the game tick that applied it is over. A session
has 4 MiB of its own and may take up to 96 MiB of the 256 MiB all sessions share. NetherNet holds up to
3.25 MiB of received messages per session, including the receive window.

A session whose queue is full or that has no room stops reading; it keeps sending and stays
connected, so a slow tick delays players instead of disconnecting them. Two things no honest
client does end the connection with a `Disconnect`: sending more than 3,200 packets ahead of 1,280 per second
of real time (reason `Kicked`, "Too many packets."), and a packet over 2 MiB (reason `Badpacket`,
"Packet too large."; a split-screen guest's login may be 3.5 MiB, like any batch). NetherNet's receive window
applies backpressure while a session waits.

The server takes players over NetherNet: HTTP at the TCP port of `server.bind_address`, then WebRTC at
`server.udp_ports`, and discovery on the local network at UDP port 7551. Remove old
`transport = "raknet"` settings or change them to `"nethernet"` before starting
([which ports](../../docs/guides/server-properties.md#which-ports-are-open),
[decision 0157](../../docs/decisions/0157-every-listener-is-a-door-to-one-server.md)). All
listeners share the limits above.

`PlayerAuthInput` is rejected whole (the player stays where it was) when its
position, rotation, head yaw or move vector is not finite.

### Movement authority

Player movement is server-authoritative, as in BDS 1.26.51
(`entity/player_life/authority.rs`). The server keeps its own copy of each
player and simulates every `PlayerAuthInput` on it with `unastar_rules::movement`,
the `f32` simulation the sweep client runs on BDS. It then judges the reported
position with BDS's rules (`unastar_rules::movement::authority`; the measured
rules are in `docs/quirks/bds.md`, Entities / player movement authority, pull,
teleport):

- positions within a tenth of a block are taken;
- other positions pull the copy towards the client;
- positions out of reach, or ones the copy could not reach (too fast, through a
  wall, hovering, claiming the ground while falling), are answered with
  `CorrectPlayerMovePrediction` carrying the copy's state.

The copy is what the player's viewers see, and what its falls, `MOVING` and
exhaustion follow. A teleport (command, plugin, ender pearl, chorus fruit) leaves
the copy at rest at the destination for the next input, so no input sent before
the client saw it can undo it. A respawn places the copy at the spawn point, and
a knockback becomes its velocity. Every other server-side move of a player must
update the copy too (`PlayerMotion::teleported`), or the client's next input is
corrected back.

The simulation does not reproduce everything yet. Inputs it does not cover
are trusted (`Trust`, decided in `unastar_rules::movement::server`).

The server grants one trust itself: flying in a game mode that can fly, and
spectators (a survival client's `StartFlying` is ignored). The copy takes the
client's position and velocity (capped at 4 blocks a tick per axis); an input
more than 64 blocks from the copy is rejected whole.

Effects are judged: speed, slowness, jump boost, slow falling and levitation
are simulated as BDS moves them, and the movement attribute carries BDS's
speed and slowness modifiers.

A client can seek out all the other trusts, so one rule holds for them
([decision 0135](../../docs/decisions/0135-bound-every-trust-by-the-copys-own-simulation.md)).
The copy simulates the input all the same and then follows the client as far as
it could have come itself:
- no farther sideways than its own move, or than the thing it is trusted for can
  add; level with it, or within what the block in question can do to its height;
- along a way the player's box fits through, not only to a free place;
- with a velocity no faster than its own after such a move, and ground contact
  only where it has it itself or the player stands on something.

What is left between the two is judged like any other input. What each trust adds:

| Trust | What it adds to the copy's own move | Source |
|---|---|---|
| Falling water, flowing lava | 0.014 an input sideways and down | measured (`falling_water_*`, `lava_current_*`; lava pushes 0.0035) |
| Powder snow at or under the feet, in leather boots | standing on it, 0.2 an input up with the jump key | ours |
| A crawl space at the copy's feet | nothing | |
| Only slower than the copy (an item in use) | nothing | |
| The first input after joining or respawning, within 2 blocks of the spawn point | a walk, a jump or a fall from there | ours |

"Ours" is a limit of this server, not a BDS measurement. Depth strider, soul speed,
swift sneak and weaving are simulated, by the rules of the recordings
(`tools/movement-diff/corpus-gear.json`), and trusted for nothing. Near a trust the copy also allows for what a client has not
heard of yet: a knockback or a change of effects up to 20 inputs ago. A knockback
it does not show by then is played on the copy and judged, with nothing trusted for
20 inputs, and each knockback of the ten seconds after counts at once. While a
knockback plays out nobody is "slower": the client's position, and the velocity it
reports, must be as near to the copy's as its keys (other ones, or none) and the thing
it is trusted for can bring them in one input.

What the server does to a player is no trust. It works the velocity out itself and
gives it to the copy (`PlayerMotion::give`: a knockback, a burst, a lunge, a rocket, the
push of a riptide trident), at most 4 blocks a tick on each axis; what the client says of
it is judged. A trident drawn long enough in water or rain gives one push along the look
(`entity::projectile::riptide`), in the input that starts the spin; that input is the
trident's release and wears it. One that starts a spin with nothing drawn goes nowhere.
A knockback that is played on the copy late does not end the fall it finds the player in.

A glide is the copy's: a press of the jump key in the air starts it, with an elytra that
has 2 durability left, and the next press ends it, as on BDS 1.26.51, which does not go
by `StartGliding` or `StopGliding`; the ground, water and the server, with the elytra, end
it too. The player is shown gliding while the copy glides, whatever its client
says, and a fall is spared by how fast the copy came into a tick of its glide, not by
how far that took it.

A client can send any number as its pitch, yaw and head yaw. Before anything reads them
(the copy, throws, shots, clicks, viewers) `server/game/movement.rs` brings the pitch into
-90 to 90, keeping its sine, by which BDS 1.26.51 steers a swimmer that sends 120, and
wraps a yaw more than a turn off. No speed makes an input slow: one moves a body at most
32 blocks along an axis, and reads at most about a thousand blocks for a move.

Each player may send as many inputs as the time that went by has ticks
(`unastar_rules::movement::pace`, `server/game/movement.rs` `InputPace`): 20 a second of
real time (`RealTime`), whatever the server's ticks do. It keeps its time when it changes
dimension or gets on a mount, and a mount hears only of inputs that are played. One that was silent for a
while (a lag spike) catches up on up to 100 inputs, plus all it played while the server itself stood still: that time
counts for the ticks it takes to read it at 16 inputs a tick, a quarter of the packets
read, and is gone then, whatever the client sends. An input past that is not played: the copy stays, the
client is corrected, never disconnected, and only what it sends once counts (rotation,
sneak, sprint, swim and glide toggles, block actions). It moves nobody, begins no fall
anew, costs no food, advances no break and is not relayed. BDS 1.26.51 answers a burst
of 15 inputs at once; the limit is ours.

`unastar_rules::movement::server` has a search for the inputs that carry a
hostile client the farthest or highest (`attack.rs`), with hits, teleports,
rockets, riptide throws and any lie: `cargo test -p unastar-rules --release -- --ignored --nocapture
the_best_hostile_sequences` prints its table. No trust gives it more than judging
alone, which takes a position within a tenth of a block as BDS does.

Where the simulation does not know or not yet follow BDS's rule for a height
(`Changes::unconfirmed`), the input is judged all the same, but the copy first
follows the client's height and vertical speed as far as the rules in question
can take them (`movement::authority::follow`). A client gains nothing by
repeating a false one: `a_dishonest_swimmer_gains_nothing_by_repeating` and its
neighbours in `unastar-rules` try 400 inputs each. The cases:
- a swimmer holding the jump key;
- a swimmer that has come up to the surface, until it stops swimming there, and
  again once its eyes are under: BDS goes by the look two inputs earlier, which
  the simulation does not know.

Whatever the blocks around it, the copy's position and velocity stay numbers: a
tick that works out anything else is a bug, logged as an error, and the copy
keeps its last ones (`movement::step`, `Changes::not_finite`). A player's saved
record never holds a number that is not finite either, and one that does (saved
by an older server) loads with a new player's number there, or without a
position, which puts the player at the spawn point (`PlayerData::mend`).

A situation leaves the trusted list only with a BDS run of the sweep client that
covers it without corrections. The movement replays in `entity/player_life/tests/` assert
that the server sends exactly BDS's corrections and none that BDS did not send.

## Joining

Players join through jolyne's streamed spawn (`start_game_streamed`, BDS order):
the player enters the ECS at its `RequestChunkRadius` with the view distance it
requested, capped at `server.max_chunk_radius` (default 16, like BDS caps
requests at `view-distance`; the old `server.default_chunk_radius` key is
accepted but ignored with a startup warning), and the chunk systems send the view
(`NetworkChunkPublisherUpdate`) and then `PlayStatus(PlayerSpawn)` once, never
waiting for storage or generation. The rest of the
view streams through the same `ChunkLoader` while the client loads, so nothing
is resent after it initializes; jolyne's receive path enforces
`SetLocalPlayerAsInitialized` and the 60 s spawn timeout. Clients that withhold
initialization until their announced view has loaded (BDS-style, Cinnabar)
therefore never wait on terrain that is not coming.

After joining, a new view distance uses the same server cap. The server publishes
the changed view in the request tick, even if the player stands still.

Chunk streaming (`world::ecs::streaming`) reads, generates and encodes full
columns in the background. Ticking areas, game requests and prefetches skip
network encoding until a player needs the column. Viewers share one encoding
per revision. Each player can wait on up to 16 snapshots, within the remaining
send window. A full transport or session queue stops new snapshots. Sent columns
stay loaded until viewer registration. The last viewer releases the bytes when
no send is pending. A worker rebuilds only the edited sections. If another edit
makes its result stale, the tick patches the changed sections and refreshes
affected heights so the view can advance. The send window counts uncompressed
bytes with room for framing.

Each player's view covers the columns up to `r` along each axis with the corners
cut off, as BDS streams them, sent nearest first. Columns a moving player
reaches within two seconds are loaded before they enter it. The loader indexes
unscheduled columns, storage misses and resident columns in the same view order.
A stationary view updates only changed entries. Sending is not capped
per tick: a send window of unacknowledged columns and a 512 KiB budget on what the
transport still holds bound it. That is an intended deviation from BDS's
bursts of 20 `LevelChunk`s (see `docs/quirks/bds.md`). Unloaded chunks are written
in the background; a column whose write fails comes back loaded and is retried.
Up to 256 columns per dimension are queued, generating or generated and not spawned
yet, so a generation worker takes the next one as soon as it finished the last. Every
tick admits game requests first, then views, prefetches and kept terrain. Reads
and generations each take the nearest candidates and rotate among tied players
across ticks. Stored and inline-generated columns keep a read slot until spawn.
The tick stops starting columns after 4 ms of applying loads and resumes in order.
The pool reorders queued work and drops unwanted columns. Java terrain is
generated in parallel (one lock per chunk; see `world::generator::pipeline`).
Load timings, method and history are in
[`tools/perf/README.md`](../../tools/perf/README.md).

The `StartGame` batch opens with the sleeping-player count, the player's own
`PlayerList` entry and the clock state, as BDS 1.26.51 sends them: the
connection task reserves the player's place and colour in the shared
`OnlineRoster` first (decision 0044). After `StartGame` the player gets the rest
of the BDS 1.26.51 join in BDS order
(`server/game/join.rs`): the fixed packets byte-identical to the member join
capture, then `SetHealth` right before `PlayStatus(PlayerSpawn)`. The game mode
travels in `StartGame` only. Each player's `PlayerList` entry (skin, platform,
colour) is built from its validated login (`server/game/roster.rs`); online
players get the sleeping-player count, the newcomer's entry and the adventure
settings before its `AddPlayer`, and the count and a removal when a player
leaves, as measured with `tools/bds-sweep/capture.py --pair`.

A player's actor data follows BDS 1.26.51 (`entity/player_life/actor_data.rs`):
its own join `SetActorData` and the `AddPlayer` other players get carry every
row BDS sends (72 and 79), from the state the player's viewers last received;
`AddPlayer` names game type `default` until the player's mode is set and carries
the feet position (the eyes are 1.62 higher). Changes (breath, game mode, sneak,
sprint, swim, glide, crawl pose, `MOVING`, burning, effects, death) reach the
player and its viewers as BDS groups them, and so do its attribute updates. The
viewers are the players in BDS's send range (`entity/send_range.rs`:
Δx² + Δz² ≤ 17 chunks). A player sprints and glides as the server's copy of it does,
whatever toggles its client sends, and swims as it asks for and BDS allows; a toggle that
asks for something else is refused as BDS refuses it, and each move's food exhaustion is
charged as BDS charges it (`entity/player_life/motion.rs`); falls (landing
blocks, powder snow, a slowed glide, Feather Falling) and burning follow the
BDS movement capture. The evidence and tests are in `entity/player_life/testdata/`
and `entity/player_life/tests/`.

Skins are forwarded the way BDS forwards them (`server/game/roster/skin.rs`:
geometry rewritten, persona pieces and tints mapped, empty PlayFab id), and
abilities follow BDS for every game mode and permission: each listed
player's `UpdateAbilities` after the full list, the newcomer's to online
players, none on a game mode change. Emotes and emote lists are relayed to
nearby players and the client packets BDS ignores are ignored
(`server/game/client_packets.rs`); evidence in
`crates/bds-extractor/captures/1.26.51/protocol/`.

Other players see what the server says a player holds and wears (`server/game/appearance/`,
decision 0096): the held item in `AddPlayer`, off hand and armour right after it. A change of the held
item is shown when its client reports it, as on BDS, off hand and armour when they change, each at most
once a tick. A skin changed during play (`PlayerSkin`) passes the same check as a login's
(`roster::checked`: 2 MiB, 65,536 values in its geometry), on a thread of its own, once every ten seconds
for each 64 KiB of it, and stays for later joiners. Skins go out one receiver after the other, 1 MiB a tick;
one over 128 KiB is plain in the player lists of a join and follows. What one client can have relayed to
others (chat, `/me`, `/say`, `/tell`, swings, emotes, bites) comes out of a budget of 40 packets that refills
by 2 a tick and also pays for every 512 bytes (`client_packets/limits.rs`). A client's own `LevelSoundEvent`
is dropped.

Permission levels are visitor, member, operator and custom (`client_packets/permissions.rs`), given by
the console's `/op`, `/deop` and `/permission set`; an operator can make others visitors, members or custom
players in the pause screen's player list, never operators. Who has no level of its own joins as
`server.default_player_permission_level` says, a member or a visitor (BDS's setting also takes operator; this one does
not). A level belongs to the XUID the login proved, in
all its sessions; without one, operator rights end when the player leaves ([decision
0112](../../docs/decisions/0112-give-operator-rights-to-proven-accounts-only.md), every way in and what
closes it: [privilege-audit.md](../../docs/research/privilege-audit.md)). The server refuses
breaking, placing, using blocks, opening containers and hurting that a player's abilities do not
include, and ends what a player was doing with one it loses. Difficulty and game mode can be changed from
the settings screen by players who may run `/difficulty` and `/gamemode`.

## Dimensions

A server that runs the Overworld (`world.dimension = 0`, the default) can run the Nether and the End beside it. Each is an
ECS world of its own (`src/dimension/`, decision 0102): its blocks, block timers and actors, while the clock, the weather,
the rules, the scoreboard, permissions and the player list are the server's. A dimension is made when something first
enters it and sleeps while it has no player, no chunk and no ticking area. With `world.dimension = 1` or `2` the server
runs that one dimension, as before; any other number is refused.

`[world.nether]` and `[world.the_end]` switch a dimension off (`enabled = false`) or give it a `generator` and `bounds` of
its own. Without them the two match the Overworld: Java-style terrain has the Java-style Nether and End of its seed,
Bedrock-style terrain the Bedrock-style ones, and the
Nether's bounds are an eighth of the Overworld's.

Players change dimension with `/tp` to an actor there or `/execute in nether run tp`, and come back to the Overworld when they
die elsewhere (`src/dimension/travel/`). A player stays where it is until the column it goes to is loaded, then moves between two
ticks with everything it has: open windows close and give back what they held, first. Its client is told in the order of
BDS 1.26.51 and answers with `ChangeDimensionAck`; until then its inputs do not count, and nothing hurts it before the
acknowledgement or the end of its loading screen. A player that disconnects on the way is saved on the side it is on, and
joins there again as long as the server runs that dimension and a spawn rule asks for the previous position.

Nether portals (`src/dimension/portal/`) follow BDS 1.26.51: a fire lights an obsidian frame of 2 x 3 to 21 x 21, a survival
player waits 80 ticks in it and a creative one none, and it comes out of the nearest lit portal within 128 blocks of its place
divided or multiplied by 8. Without one, a portal is built within 16 blocks. The world database keeps the lit portals under
BDS's key `portals`. A server without the Nether lights none.

End portals open with the twelfth eye of ender, in a ring whose frames all face its middle, and lead at once to a platform
at (100, 50, 0) in the End that every arrival makes new. The exit portal leads home, to where the player would respawn, with
its health and everything it has. The first time the client shows the credits, and the player waits for it (`ShowCredits`).
An End gateway is a block with an actor that names its exit, as in BDS's worlds. One without an exit looks for the outer
islands when somebody first goes in, 1,024 blocks out and at most 32 chunks, and builds the gateway back; until the exit is
loaded the traveller stands in the gateway. A thrown eye of ender flies towards the nearest stronghold of a Java-style
Overworld, which is looked for on a thread of its own.

Mobs, items, experience orbs, primed TNT and thrown things go through at once when the other side has a portal within reach;
only players have one built. A mob goes as its saved record plus its effects, fuse and the like, at most 64 actors a tick, and
does not go back before it has been outside. A zombified piglin comes out of an Overworld portal now and then.

An ender pearl knows its thrower by the player's unique id: it pulls whoever threw it, after a death, a rejoin or a trip to
the Nether and back, but nobody in another dimension and nobody after a restart. It keeps its chunk in memory, and bubbles
over soul sand hold it up, so stasis chambers work.

## World Generation

The `unastar_generators` record stores the generator, version and seed of each dimension.
It takes precedence over the config (decision 0154). Non-flat worlds made by BDS require
`bedrock-worldgen` and keep the seed from `level.dat`.

New worlds default to `super_flat`. New flat worlds have a flat Nether and End unless
the build has `java-data`, which gives them Java terrain with seed 0.
Flat worlds from before generator records keep their Java Nether and End.
Both legacy and recorded Java secondary dimensions require `java-data` to reopen.

Legacy Java terrain requires `java-worldgen` and keeps the seed from `level.dat`.
If saved chunks have no recognizable flat floor and no generator record, restore
a missing `level.dat` or configure the original generator and seed before starting.

For either ahead-of-time (AOT) terrain build, prepare [the local inputs](../unastar_noise/java_data/README.md)
and export `UNASTAR_JAVA_DATA_DIR`. A Java world also needs `--features java-worldgen`
and `UNASTAR_JAVA_SERVER_JAR` pointing to the Java 1.21.11 server jar at build time.

| `kind` | Terrain | Spawn without a configured location |
|---|---|---|
| `java` (`seed = 12345`) | Java Edition 1.21.11-style: noise router, aquifers, ore veins, 3D biomes, surface rules, cave and canyon carvers | Java's world-spawn search (climate target, 11x11 chunk spiral, first standable column), computed once per server process |
| `runtime_overworld` | Java 1.21.11 density and biome tables, without decoration | Standable column near the origin |
| `bedrock` | [Bedrock-style generator](#bedrock-style-generator) | Generator spawn |
| `super_flat` | BDS's flat world: bedrock at y -64, two dirt, grass at -61, plains, nothing built | on the ground at 0, -60, 0 |
| `void_spawn_platform` | stone platform of `platform_radius_chunks` | template spawn |

A flat world from when unastar had its bedrock at y 0 goes on at that height: the world's record of its
generators has it as version 1 of the flat one (`world/made_by.rs`). A flat Nether or End has its bedrock
at 0, their lowest block.

The default spawn rule keeps returning players at their saved position and otherwise
uses the generator's spawn; set `location` (with `always_at_location = true`) to pin it.
Java-style chunks are generated on a bounded pool of `world.generation_threads`
workers (0 = all cores but one, 1..=32), off the ECS tick thread. Chunk biomes are 3D
(4x4x4 quarts) on the wire and in storage (`Data3D`).

Generation runs through `world::generator::ChunkPipeline`: per-chunk terrain stages
write a flat block buffer that is packed into paletted sub-chunks once; a 3x3
decoration stage (features and structures) runs only for generators that decorate.
Decoration overlays over shared (cached) protos clone only modified sub-chunks,
not whole neighbouring chunks or biome storage. Sparse block actors have an
independent lazy overlay; ordered block/actor journals preserve the same
invalidation and replay semantics. Independent generators release a journal
after all nine targets use it and a proto after all nine origins and its own
target use it. Each independent replay cache holds at most 16,384 idle entries
by default. Each dimension budgets 256 MiB for idle protos and 64 MiB for idle
journals, measured by estimated payload size. Active readers and cache metadata
use additional memory. Native in-order sessions mutate their chunks directly.
Legacy projection gates run through `cargo test -p unastar --features java-worldgen --test worldgen_parity`.
They cover terrain/surface metrics, projected proto voxels, biomes and spawn, not
literal canonical Java-state equality. `worldgen_parity_report` prints those
metrics; `worldgen_bench` reports performance separately (edition benchmarks
require their complete edition feature). The optional `worldgen-profile` feature
adds exclusive stage counters. See
[`tools/worldgen-perf`](../../tools/worldgen-perf/README.md) for allocation ceilings,
exact-output hashes, real-pool throughput, cold spawn timing and profiling.

### Canonical Java-state captures

Legacy parity ratchets project Java states into Bedrock block types. They do not
measure literal Java state equality: air variants, fluid levels, waterlogging and
other properties can collapse in that projection. Their existing floors remain
unchanged.

Use the canonical exporter on a stopped Java 1.21.11 reference world:

```text
cargo run -p unastar --example java_worldgen_reference -- --canonical <world> <capture.json> minecraft:overworld minecraft:full "<actual tick and datapack controls>" -4:-4:3:3
cargo run -p unastar --features java-worldgen --example java_canonical_compare -- <expected.json> <actual.json>
```

The exporter retains every property and every requested voxel, quart biome, saved
heightmap and typed block-entity payload. Missing chunks and unequal requested
saved statuses are errors, not skipped coverage. Dimension identifiers also accept
`minecraft:the_nether` and `minecraft:the_end`. Extraction support and the presence
of a runtime dimension branch are not evidence of exact native conformance.

The comparator validates complete pinned Java registry states before comparison,
rejects legacy name-only fixtures and mismatched coverage/settings/stages, reports
integer mismatch counts and the first absolute block coordinate, and exits with
`1` for differences or `2` for invalid/incomparable inputs. Capture descriptions
must declare modifications and tick controls; a full chunk produced with an empty
feature datapack is not an ordinary unmodified vanilla reference. Matching a
capture against itself only exercises the comparator, not generator parity.

An exercised smoke exported all 96 existing seed-12345 undecorated reference
chunks (9,437,184 voxels); changing one native water voxel from `level=0` to
`level=1` was reported as exactly one state difference at `(-2036,-42,520)`.
Raw captures remain outside the repository.

`java_canonical_compare --generate <reference.json> <actual.json>` selects the
captured vanilla Overworld, Nether or End preset and checks its complete logical
storage volume before generation. It validates captured world settings and the
datapack recipe; unknown/custom generation inputs fail closed. The actor path
retains native save recipes instead of reconstructing Java actors from Bedrock.
Whole-runtime conformance still requires the native comparisons below; source
dispatch alone is not a passing result.

The runtime capture path also implements EMPTY, STRUCTURE_STARTS and
STRUCTURE_REFERENCES. Before BIOMES, native section palettes contain plains in
all three dimensions; querying climate noise to fill them would incorrectly
advance nearest-candidate history. Eighteen native early-stage snapshots across
seed zero and the negative dungeon holdout matched every stored voxel/quart.
Heightmap container presence is derived from native stage semantics, not copied
from reference keys: a synthetic extra EMPTY heightmap is rejected rather than
manufactured by the producer.

A native BIOMES-stage comparison of 174 saved seed-12345 chunks initially differed
at three quart cells. A pinned native section-fill probe established equal climate
fitness and previous-candidate tie retention as the cause. Generated R-tree
per-thread history plus native section X/Y/Z traversal reduced those differences
to zero across all 267,264 quart cells. All 17,104,896 BIOMES-stage block states
also match, but these are still air: this is not terrain or finished-world parity.
The cave-boundary regression fails before the fix and passes after it.

Native biome ties are history-dependent, including across chunk calls on a worker.
Request-order and parallel checks must match the reference's worker/query context
or report that dependency; resetting tie history to force seed-only determinism
would change native behavior. A fill whose every search found a unique nearest
leaf is the same from any history, so `JavaGenerator` computes it once per chunk
and replays it for the other eight surfaces that read it (sharing its biomes and
restoring the history its last search leaves); fills that met a tie run every time.
Bedrock keeps its current independent-nearest policy until a BDS reference
establishes a different rule.

`JavaGenerationOptions::dimension` selects the native preset. Java states, native
biome identities and actor recipes remain intact through
`ChunkPipeline::generate_native`; the ordinary output path converts to Bedrock
only at its explicit final boundary. `BedrockGenerator` selects
`JavaGenerator::for_bedrock_shared_terrain` to retain its calibrated arithmetic
and independent-nearest biome policy, rather than inheriting the native cutover.

Native decoration retains a mutable source world: later feature origins read
earlier neighbor writes, and each origin completes once. `decorate_origin`
advances one FEATURES origin; `native_snapshot` observes the current boundary
without advancing others. `generate_native` completes the target's decoration
halo before returning it. WG heightmaps freeze at CARVERS; subsequent decoration
updates only the final heightmaps. Repeated observations retain their recorded
request indices rather than overwriting an earlier snapshot of the same chunk.

Native INITIALIZE_LIGHT, LIGHT, SPAWN and FULL write no blocks (write radius -1).
LIGHT depends on INITIALIZE_LIGHT, and therefore FEATURES, at radius one, so
LIGHT, SPAWN and FULL captures must record their neighbor FEATURES order; the
comparator rejects captures that do not. At FULL, Java promotes each pending
ProtoChunk actor from the block currently at its position (`moving_piston`'s
null constructor and out-of-height markers drop it), saves actors with
`keepPacked`, and keeps only the four final heightmaps. `native_full_snapshot`
and `generate_native` apply this promotion. All 78 native extended frames (two
seed contexts, three dimensions, EMPTY through FULL) compare exactly.

A native parallel batch submits every target's status future before pumping
generation, and snapshots each target only after the whole batch completes. A
FEATURES observation therefore includes later batch origins' neighbor writes.
The comparator replays batch origins in the recorded native task order; it never
substitutes coordinate order. Captures record task start and completion events.
Two FEATURES tasks within Chebyshev distance two that overlap in time are
rejected, because their interleaving is a race that no sequential replay
describes. Overlapping tasks further apart touch disjoint chunks and replay in
start order.

Measured coverage: two native captures with two generation workers, all three
dimensions, and SURFACE, CARVERS and FEATURES batches. Capture B used seed
-7046029254386353131 with three origins (27 frames). Capture C used seed
5181726354443210987 with a 4x4 block of adjacent origins plus two origins three
chunks apart (162 frames). In both captures, native ran every FEATURES task to
completion before starting the next, even for origins with no shared chunk;
BIOMES and NOISE tasks did overlap. Replay matches all 189 frames exactly. No
native capture has yet shown overlapping FEATURES tasks, so the
overlap-acceptance rule is covered by a unit test, not by native evidence.
Replaying each target at its own request boundary instead of after the whole
batch differed by 303 states in capture B.

The widened corpus adds five random signed seeds and two holdout seeds. Capture
coordinates came from native locators run in separate contexts that capture
nothing: the start chunk of every listed structure (strongholds, ancient cities,
trial chambers, mansions, monuments, bastions, end cities, fortresses, villages
and more) and the nearest chunk of every biome each dimension's biome source can
produce (54 Overworld, 5 Nether, 5 End across the seeds). Far coordinates at
chunk ±62500 and ±1875000 cover the world-border edge. Each seed is captured
at SURFACE, CARVERS, FEATURES and the FEATURES halo closure. Together with
the earlier corpus, extended frames and parallel captures, the definitive run
compares 2,171 frames (3,707 chunk observations, 301,301,760 voxels). Two Nether
chunks of seed -55506848734215641, at (10, 6) and (62500, -62500), first differed
in 294 voxels: native carving had removed the last netherrack of a section, and a
Java chunk section holding only air states reads as plain `air` everywhere (and
ignores plain-air writes) until a non-air block enters it. `SubChunk` keeps the
same non-air count, so the stored `cave_air` is observed as `air` in that case;
with that change all 2,171 frames match exactly. Neither holdout seed stayed
untouched: each exposed one pale moss carpet voxel that led to a fix.

Exact frames say nothing about code no capture reached, so the
`worldgen-coverage` feature (unastar and unastar_noise; compiled out otherwise)
records which registry entries wrote a block into a compared chunk: placed and
configured features, structures, templates, named processor lists, carvers,
surface-rule leaves and biomes. `java_canonical_compare --generate` writes the
hits next to each actual capture, and
`unastar_noise/tools/coverage_report.py` totals them against the entries each
dimension's world generation can reach in the pinned 1.21.11 registries
(bonemeal, sapling, bonus chest and spawn platform features are listed as
excluded, not counted). An entry that runs but writes nothing in a compared
chunk counts as not exercised.

Captures aimed at the unexercised entries of the first count
(1,236 frames over the eight seeds) exposed 46 differing frames. Their causes:
beached shipwrecks waterlog; ruined portal vines also attach to full
cubes such as leaves; mirroring keeps a chest's left/right half; template data
markers act only inside the placement box; bee nests store their bees; end
gateways save their exit; desert well suspicious sand gets its archaeology
loot; nether fossils may carry a dried ghast; the aquifer's deep-dark test
reads erosion and depth through the chunk's flat cache (the quart corner at
y 0) for centers over the chunk; and iceberg ellipses with a zero axis give NaN,
which Java's `d < 0` test treats as outside. Three fresh holdout seeds followed
in turn. 5823730942511315655 differed in one cave-edge voxel: 1.21.11 `Mth.sin`
and `Mth.cos` scale the angle as a double, and the carvers' float product picked
a neighbouring table entry. -3412945871029348671 differed in one stronghold
room-crossing torch (a wall torch, not a standing torch). The third,
8890523146617004213, matched all 408 frames before any change. With every fix,
all 4,619 frames match exactly (529,629,184 voxels; Overworld 3,341 frames and
378,765,312 voxels, Nether 769 and 83,951,616, End 509 and 66,912,256). That is
evidence for these coordinates and seeds, not a proof for every seed.

| Exercised / reachable | Overworld | Nether | End |
|---|---|---|---|
| Placed features | 207/213 | 36/37 | 5/5 |
| Configured features | 170/173 | 30/31 | 5/5 |
| Structures | 29/29 | 4/4 | 1/1 |
| Templates | 793/996 | 187/194 | 19/20 |
| Named processor lists | 22/24 | 12/12 | 0/0 |
| Carvers | 3/3 | 1/1 | 0/0 |
| Surface-rule leaves | 89/102 | 20/22 | 1/1 |
| Biomes | 54/54 | 5/5 | 5/5 |

Never exercised:
- Overworld features: `brown_mushroom_normal`, `red_mushroom_normal`,
  `red_mushroom_swamp`, `fallen_super_birch_tree`, `fancy_oak_bees` and
  `spring_lava_frozen`; no capture reached a placement.
- Overworld processor lists: `zombie_desert` and `zombie_snowy` (zombie villages).
- Overworld templates: 152 village pieces (five biome sets), 23 trail ruins,
  12 fossils, 9 trial chamber pieces and 7 others.
- Overworld surface leaves: 13, including badlands terracotta bands and frozen
  ocean ice and water.
- Nether: `spring_lava` (its configuration replaces only overworld rock and
  dirt, none of which generate in the Nether), 7 bastion and giant ruined portal templates,
  and the warped and crimson wart-block surface leaves.
- End: the `end_city/tower_floor` template.

At the Bedrock boundary, waterlogged states and fluid-bearing aquatic plants
produce a secondary source-water storage without changing their primary block.
Ordinary water remains primary-only. Sections allocate secondary storage lazily;
ordinary primary writes clear stale secondary liquid, including same-primary
replacements. Disk and network sub-chunks share the version-8/9 two-storage codec,
and decoding commits both layers only after both have validated.
`ChunkPipeline::generate` returns an error if a native actor cannot be represented,
before partially converting the source chunk.

An actual native-generation boundary smoke exercised mixed wet/dry/aquatic states
across negative and zero sections, then reopened disk bytes and decoded network
payloads, checking both layers at every voxel. This is projection/codec evidence,
not proof of native feature-placement or BDS template parity.


### Independent native measurement profiles

`unastar_noise/tools/NativeWorldgenOracle.java` verifies the pinned official assets
and invokes real native generation APIs. The full-stage mode constructs genuine
world resources, server/level objects and chunk-generation contexts without
`initServer`, `runServer`, listeners or ticks. Optional `--extended-stages` requests
actual EMPTY through FULL statuses, including native LevelChunk promotion; it
does not relabel FEATURES as FULL. Two completed extended captures produced
39 snapshots each across all dimensions with zero network attempts and ticks.
Rust's later LIGHT/SPAWN/FULL capture path remains explicitly unsupported until
its native container/save transitions are implemented and exercised.

| Native reference profile | Seeds | Complete snapshots | Canonical voxels |
|---|---:|---:|---:|
| Unblended NOISE, structures disabled | 8 | 180 | 13,762,560 |
| Tagged-runtime SURFACE, structures disabled | 8 | 180 | 13,762,560 |
| SURFACE/CARVERS/FEATURES/FEATURES halo closure, structures disabled plus order controls | 8 | 480 | 36,700,160 |
| Structure-heavy SURFACE/CARVERS/FEATURES/FEATURES halo closure | 8 | 1,272 | 97,255,424 |

These are independent reference coverage, **not Rust/native agreement counts**.
The full-stage corpus separates immediate FEATURES completion from completed
neighbor-decoration closure: neighboring feature origins make additional writes
into a target chunk. Finished static comparisons must select the halo-closure
profile. Typed actors, entities and scheduled ticks remain separate evidence.

The final residual scenarios were regenerated and compared independently against
unchanged native full-volume FEATURES and halo observations:

| Native scenario | State differences before | State differences after | Compared voxels |
|---|---:|---:|---:|
| Dripstone holdout, seed 987654321 | 300 | 0 | 1,966,080 |
| Vegetation, minimum signed seed | 20 | 0 | 2,949,120 |
| Nether fortress, maximum signed seed | 8 | 0 | 1,966,080 |

WorldgenRandom preserves its inherited Gaussian across feature reseeds, unlike a
bare LegacyRandomSource. DualNoise candidates use slow noise and float coordinate
multiplication. Mushroom survival reads native virgin visible-light storage and
solid-render support, not a guessed heightmap shadow. MonsterThrone's apex authors
three fences rather than overwriting its neighboring shoulders.
The consumer regressions include native Gaussian IEEE bits and continuation,
native light reads, original cornflower witnesses and fortress placement.
These observations do not establish every seed, initialized-light history or
post-generation entity behavior; remaining status/order coverage is tracked
separately rather than inferred from a rounded percentage.

A seed-zero NOISE comparison previously found native stone replaced by source
water or air at two positions in chunk `(0,0)`. The actual Rust native material
kernel now reproduces both measured native density bit patterns exactly:

| Absolute position | Previous consumed density bits | Native and corrected material bits |
|---|---|---|
| `(0,62,13)` | `bf10fd744ca3c800` | `3f426065381826f9` |
| `(7,63,14)` | `bf3799ee0553d600` | `3f200bd1dded487e` |

The correction preserves marked-source interpolation, native bulk XYZ rounding,
and nonlinear post-interpolation evaluation. This is a material-kernel smoke,
not a post-cutover whole-generator voxel or finished-world parity result.



### Historical projected column-cache measurements

These historical projected scores do not establish canonical state equality or
authorize weakening current floors.

The scalar column-cache correction in `6d8a9649` replaces the SIMD initializer's
zero-valued noise/nested-input branches, not the decoration algorithms. Isolating
the old emitter on the merged generator reproduces main's decoration scores;
restoring the correction improves every Java terrain/surface metric and the overall
block histogram. Measurements use the unchanged Java 1.21.11 seed-12345 fixtures:
96 finished chunks (24,576 columns), plus 18 proto chunks (1,769,472 voxels).

| Metric | Old column initializer | Corrected column initializer |
|---|---:|---:|
| Terrain height exact | 0.8956706 | 0.9484456 |
| Terrain height within 2 | 0.9780273 | 0.9847412 |
| Terrain mean absolute error | 0.3578695 | 0.2550863 |
| Surface height exact | 0.9007975 | 0.9223633 |
| Surface block match | 0.9113770 | 0.9138997 |
| Surface biome match | 0.9999593 | 1.0000000 |
| Histogram L1 (lower is better) | 0.0127831 | 0.0123699 |
| Proto block exact | 0.9944995 | 0.9948420 |
| Proto class exact | 0.9953156 | 0.9954314 |
| Ore count score | 0.9730356 | 0.9678604 |
| Blob count score | 0.9677920 | 0.9705872 |
| Vegetation count score | 0.8536218 | 0.8512088 |

The histogram's total absolute count error falls from 37,524 to 36,311 blocks
(3.23% improvement). For example, Java/old/corrected counts are
stone 670449/674068/673077, dirt 29869/28764/28840, sand 1061/979/999,
short grass 3145/3358/3321, coal ore 5024/4759/4735, and oak leaves
989/1010/1066. Individual decoration counts do not all improve when their
supporting terrain changes; these aggregate scores are not placement accuracy.
That historical run recorded ore/vegetation floors of 0.9678/0.8512 and a blob
floor of 0.9705; it does not authorize changing current floors for the canonical
cutover. `column_grid_matches_scalar_density` guards the older cache correction
directly; the old initializer fails it at seed 0, column (0, 0), y=64.

Print finished-chunk metrics with `cargo run -p unastar --all-features --example
worldgen_parity_report -- crates/unastar/tests/fixtures/java_1_21_11_seed_12345.json`
and all tracked decoration counts with `cargo test -p unastar --all-features
--test decoration_parity -- --nocapture`.

## Compatibility Evidence

Run `unastar --capabilities` for this build's Bedrock version and protocol. Game packet handlers use the
canonical protocolgen enum names and required transaction/input collections.
Subchunk heightmaps use `[SignedBytes; 16]` with 16 signed samples stored inline per row.
Item-stack responses omit the optional redacted name when unused.

Unastar's tactical compatibility gates live in [`ROADMAP.md`](ROADMAP.md). Current development should prioritize:

1. Jolyne login/resource-pack/start-game smoke coverage.
2. A one-client Unastar boot/join/chunk smoke test.
3. Server-authoritative inventory, movement, and block interaction validation.
4. Data provenance checks for blocks, items, biomes, entities, creative content, and worldgen.

Until those gates pass, describe Unastar as a Bedrock server implementation in progress rather than a fully vanilla-compatible server.

The game server compiles the embedded pack recipes once at startup and shares
one frozen `server::game::types::RecipeRegistryResource`. Furnace consumers call
`registry.0.furnace_result(identifier, aux)` to borrow the canonical result;
source loot count is preserved by the caller. The lookup parses no JSON and
does not use a hardcoded raw/cooked mob table.

`ItemRegistry::resolve_identity` compiles item fields into
`ResolvedItemIdentity { id, data }` against that server's frozen item snapshot.
Exact registered identifiers, including numeric addon paths, win over legacy
suffix parsing. Vanilla short names are qualified at compilation; measured
aliases such as `bucket:1` resolve to milk bucket aux 0 through the shared
`unastar_data::item_identity` source. Gameplay consumers use the compiled ID/aux,
not strings or JSON. Unknown items and unmeasured legacy variants return `None`;
ordinary canonical metadata, such as tool wear, is retained.

`CraftingCatalogResource` caches the complete `CraftingDataPacket` and a
recipe-id/source index for inventory consumers. A player join advertises it
after the initial inventory synchronization. Pack recipes include shaped,
shapeless, furnace/station-tag rows, smithing, brewing and stonecutter recipes;
typed measured facts supply native recipes absent from pack JSON. Every station
tag gets its own recipe net id and UUID; native variant groups share UUIDs as BDS
does. The catalog is compiled once, not rebuilt from JSON for each player.

`crafting::unlocks` derives from it what each item unlocks (`RecipeUnlocks`, an
index by item). At the end of a tick `unlock_recipes` visits the players whose
inventory changed, looks up the items the main inventory has more of, and sends
one `UnlockedRecipes` with what is new; an item that only moves, over the cursor
or the off hand too, is not. A tick after the player got into water
`unlock_in_water` sends the boats. The book is saved in
`PlayerData::unlocked_recipes`. The `doLimitedCrafting` game rule turns
unlocking off; `recipesUnlock` changes nothing, and no craft is refused for a
locked recipe, as on BDS. The rules and their BDS evidence are in the module's
documentation.

The full 1.26.51 capture acceptance test exercises a real `GameServer` player
spawn and encodes/decodes the actual outbound advertisement. It compares every
field after unordered-row matching, arbitrary recipe-id/UUID value normalization,
and conversion of captured block hashes to negotiated canonical ordinals. UUID
equivalence classes and nonzero unique recipe ids are checked before
normalization. The capture stays in the untracked extractor cache, pinned by
SHA-256; without the environment variable this external-oracle test skips.

```powershell
$env:UNASTAR_CRAFTING_DATA_CAPTURE = 'C:/Users/jvigu/orca/bds-runtime/captures/1.26.51/20261025T172246Z/member/join/00054-CraftingDataPacket.bin'
cargo test -p unastar --test crafting_data_parity -- --nocapture
```

This packet-content gate does not claim whole join-sequence or crafting-execution
parity.

## Actor registries and data

`registry::entity::ActorDefinitionRegistryBuilder` accepts vanilla/addon rows
by identifier, replacing the whole definition rather than merging components.
`freeze()` consumes the builder and shares immutable definitions through `Arc`.
Startup retains `ActorDefinitionRegistry` and `EntityRegistryResource` as ECS
resources instead of discarding definitions after packet construction.

The identifier registry joins pack metadata to the measured BDS 1.26.51
identifier capture (137 entries, including item/falling-block/painting/leash-knot
actors without pack JSON). Its cached `AvailableActorIdentifiers` includes all
five captured NBT fields and preserves BDS row/member order. The independent
fixture is `../bds-extractor/captures/1.26.51/member/join/00041-AvailableActorIdentifiersPacket.bin`, captured by
TOOLING (`bds-extractor` capture commit `cbeabd2`).

Actor definitions, biomes and loot are build-generated from pinned submodules
and decoded once at startup; see `../unastar-data/README.md` for prerequisites.
Runtime rules/loot evaluation is in the bevy-free `unastar-rules` crate.
These data/registry checks do not establish mob gameplay or crafted-pack parity.

### Status effects

`entity::effects` gives, takes and steps the effects of mobs and players
alike (one implementation; `/effect`, food, milk, mob attacks and
`spell_effects` all go through it). `sweep.py effects --client-capture`
(`src/entity/effects/testdata/bds-1.26.51-effects.json`, 45 scenarios on a
cow, a zombie and the sweep player) is replayed tick by tick by
`src/entity/effects/tests.rs`: pulses of poison, regeneration and wither,
instant effects, resistance, fire resistance, health boost, absorption,
speed and slowness modifiers, invisibility, hidden particles, stacking,
clearing, expiry, levitation and slow falling, with every `MobEffect`,
visible-effects actor data, effect flag, `UpdateAttributes` entry and hurt
event on BDS's tick (a player's within the tick its input moves it).

### Measured mob behaviour

Mob AddActor packets are compared field by field with the retained native
summons (`../bds-extractor/captures/1.26.51/operator/summons/*.bin`). Behaviour
measured with scripted command captures (`tools/bds-sweep/capture.py
--commands`) is kept as small fixtures in `src/entity/mob/testdata/`, each
naming its source capture by hash: which damage causes a `minecraft:fire_immune`
mob ignores (`bds-1.26.51-fire-immune-causes.json`), the effect a husk or wither
skeleton hit applies per difficulty (`bds-1.26.51-attack-effects.json`), how a
zombie pigman's anger spreads and ends (`bds-1.26.51-pigman-anger.json`, and
with pigmen pinned in barrier cells `bds-1.26.51-anger-chain.json`, which also
holds the retaliation distances and a zoglin's anger sounds), how often its
spawn event draws a branch that names an undeclared event
(`bds-1.26.51-pigman-spawn-branches.json`), and what 30 bottles o' enchanting
send from their AddActor to their orbs (`bds-1.26.51-xp-bottles.json`). The
tests in `src/entity/mob/tests/hostile.rs`, `src/entity/mob/tests/anger.rs`
and `src/entity/mob/tests/projectiles.rs` replay each fixture;
`src/entity/mob/tests/facets.rs` runs every shared behaviour
check (physics, strolling, loot, targeting, gear, ...) for each spawnable mob
that uses it.

Hoglins, piglins and piglin brutes spawn from commands and eggs. In the
overworld each turns undead 15 seconds after it spawns, as the pack has it; a
world with `dimension = 1` keeps them alive. Their own behaviour
(barter, guarded gold, fears, the crossbow, going home) is tested in
`src/entity/mob/tests/nether.rs`; only their summons are compared with BDS, and
the parity rows list what is still provisional.

Mooshroom interactions (`sweep.py mooshroom --client-capture`, distilled by
`tools/bds-sweep/mooshroom_fixture.py` into
`src/entity/mob/interaction/testdata/bds-1.26.51-mooshroom.json`) are replayed
by `src/entity/mob/interaction/bds_mooshroom.rs`: stew and suspicious stew
into the hand (`add_items`, `has_mark_variant` loot), flowers eaten with
`particle_on_start` smoke, shearing with largeexplode particles, five
mushrooms and the cow it turns into (`minecraft:transformation`), the particle positions for an
adult, a baby and a raised player, and the sounds at the middle of its box.

The skeleton family's ranged attack (`sweep.py ranged --client-capture` on
easy, normal and hard plus the `geometry`, `aim`, `spread`, `damage`,
`damage-long`, `weapon`, `filters`, `avoid`, `avoid-many` and `pickup` sets,
distilled by `tools/bds-sweep/ranged_fixture.py` into
`src/entity/mob/combat/testdata/bds-1.26.51-ranged.json`) is replayed by
`src/entity/mob/combat/bds_ranged.rs`: the shot ticks after the target, where
each arrow starts, its owner, aux value, rotation and sounds, the aim (the
drag-free parabola to the centre of the target's box) and spread per
difficulty as distributions, arrow damage by difficulty, tipped-arrow
effects, the bow as the only ranged weapon, the `is_underground` and
`in_block` filters, the skeleton's trap sensor, fleeing a wolf
(`behavior.avoid_mob_type`) and the arrow pickup after its shake.

The silverfish (`sweep.py silverfish --client-capture`: 1 × 1 pits of 14 kinds
of block, interleaved stone and cobblestone pits, mobGriefing off, and
infested stone around a hurt silverfish, distilled by
`tools/bds-sweep/silverfish_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-silverfish.json`) is replayed by
`src/entity/mob/tests/silverfish.rs`: which blocks it merges into and what
they become (the measured table `unastar-data/data/measured/infested_blocks.json`,
decision 0059), which faces and how soon by distribution over seeded runs,
and the wake-up scan's order, range, cadence and stopping coin, the released
silverfish's position and mobGriefing turning woken blocks back into stone.
A survival player who breaks an infested block, an explosion and a command's
`destroy` let a silverfish out too, but not with Silk Touch, with doTileDrops off
or on peaceful (`server/game/blocks/infested_tests.rs` and `destroyed_tests.rs`
replay `unastar-data/data/measured/infested/`).
The creeper (`sweep.py creeper`, distilled by
`tools/bds-sweep/creeper_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-creeper.json`) is replayed by
`src/entity/mob/tests/creeper.rs`: its walk in (`behavior.melee_attack`, which
chases and never hits), the sensor lighting and putting out its fuse (ranges
between the collision boxes; the sensor reads before the AI), the stop on the
tick it lights, the hiss two ticks later, flint and steel, and the explosion
30 ticks after the light at its feet (power 3, charged 6, no blocks without
mobGriefing). What it deals is measured from 1.62 above its feet and replayed by
`server/game/explosion/tests/round2/live/creeper.rs`. A fuse burns in each of the actor's ticks and a new actor has
none in the tick it spawned, so primed TNT keeps its 81 ticks.

The slime and the magma cube (`sweep.py slime --client-capture`: calm hops of
each size, attacks on a survival player, splits and floats, and
`sweep.py slime-spawn`, distilled by `tools/bds-sweep/slime_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-slime.json`) are replayed by
`src/entity/mob/tests/slime.rs`: their summons, a hop tick by tick (the magma
cube jumping 0.42 + 0.1 × its size), the hop delays and random turns by
distribution over seeded runs, contact damage (`minecraft:area_attack`),
splitting into 2 to 4 children at the body's block centre, and slime chunks
(every slime BDS spawned stood in one). They move through the hop control
`mob::ai::hop` instead of the path follower (decision 0062).

The drowned (`sweep.py drowned --client-capture`: sinking, hunting a player on
a pool floor, at the surface and on land, trident throws, daytime targeting,
200 spawn equipments and underwater conversions, distilled by
`tools/bds-sweep/drowned_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-drowned.json`) is replayed by
`src/entity/mob/tests/drowned.rs`: its summon, sinking tick by tick, the floor
walk and the straight swim at its underwater speed, trident throws by
distribution, daytime targeting, equipment by distribution and the zombie's
and husk's conversions on BDS's tick. A navigation that can swim paths over
water cells while the mob is in water (`entity::navigation::swim`), and the
swimmer has no gravity (decision 0065). Transformations run with a delay, a
sound, a spawn event (`ActorReference`) and kept equipment.

The world acts on every mob through `src/entity/mob/environment/` and
`src/entity/systems/physics/contact.rs`, driven by its definition: `breathable` (air,
drowning, suffocating inside solid blocks, the `BREATHING` flag), `can_climb` and
`block_climber` (ladders, vines, scaffolding), `block_movement_slowdown_immunity`
(cobwebs, berry bushes, powder snow, honey, slime, soul sand), `freezing_immune` /
`freezing_vulnerable` and `can_stand_on_powder_snow`. No capture has a mob in these
blocks or out of air, so the rules are the ones measured on the player, whose
definition has the same components (`src/entity/systems/physics/contact/tests.rs`
moves both side by side); what else is provisional is listed in the parity rows and
in `docs/research/mob-runtime-constants.md`. `src/entity/mob/tests/environment.rs`
runs each rule on every spawnable mob that has the component.

The polar bear (`sweep.py polar-bear --client-capture`: hostile bears chasing the
player, a baby's anger reaching an adult, bears knocked across a pool, distilled
by `tools/bds-sweep/mob_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-polar_bear.json`) is replayed by
`src/entity/mob/tests/polar_bear.rs`: its summon, the stomp goal's rear-ups,
stand-downs and hits on BDS's ticks, and its horizontal drag in water.
`behavior.stomp_attack` is a reach of the one melee goal (`MeleeAttackGoal`),
judged after the physics step (decision 0068). `water_movement` sets the
horizontal drag in water.

The rabbit, the goat and the armadillo (`src/entity/mob/tests/{rabbit,goat,armadillo,wild_facets}.rs`)
equal their native summons. The goat's ram, falls and long jump follow the numbers of
`docs/research/tadpole-and-vex-bds-1.26.51.md`; how the rabbit uses its two hops and what it does to a
carrot are provisional. Their parts are shared: the skip control (`mob::ai::skip`), `raid_garden`,
`ram_attack`, `jump_to_block`, the three timer flags, `mob::life::{entity_sensor, attack_cooldown, genetics}`.
Horns, alleles, coats and a full rabbit's appetite are saved in the tags of BDS's records
(`mob::life::wild_records`).

The fox, the panda and the sniffer (`src/entity/mob/tests/{fox,panda,sniffer,wild_facets}.rs`) equal
their native summons; nothing else of them is captured, so the parity rows list much of what they do
as provisional. A fox carries one item in its main hand and trusts the players who fed its parents,
saved by UUID (`mob::life::trust`); a panda's food is in its hand too. A sniffer lays its egg as an
item, and the placed egg keeps its cracks in the block and its time in memory
(`server::game::growth::sniffer_egg`): after a restart it waits its current crack out again.
Shared parts for later mobs: `giveable`, `scheduler`, `is_pregnant` with `breedable`'s
`causes_pregnancy` and `environment_requirements`, `raid_garden` on plants with berries, and filters
that ask about a block (`components::block_filter`).

The sulfur cube and the copper golem (`src/entity/mob/tests/{sulfur_cube,copper_golem}.rs`) equal
their native summons; no other capture has them, so most numbers are provisional in the parity rows.
What a cube holds decides what it is: `on_equipment_changed` swaps its component groups
(`mob::life::equipment_events`), and a cube with a block has no AI but a body that players kick
(`mob::ai::ball`) and launch (`mob::combat::launch`, the player's own `apply_knockback_rules`), with
its own friction, air drag, bounciness (`MotionModifiers`) and buoyancy (`mob::mounts::buoyancy`). A
golem carries items between chests (`mob::ai::transport`): the items move at the end of a look into
the chest, in one step on the slots as they are then (`server::game::containers::golem`). Its statue
keeps the golem in the block's actor (`server::game::golem_statue`). Shared parts for later mobs:
event actions and events on a block (`mob::event_actions`), interaction rows that fill or empty an
equipment slot, filters about equipment tags, slots, yaw and redstone (`mob::gear_facts`).

The wolf, the cat and the ocelot follow their definitions; only their summons are
compared with BDS (`src/entity/mob/tests/{pets,cats}.rs`), as no capture has a
tamed mob. A tamed mob carries `PetOwner` (`mob::life::pets`), which names the
player by UUID and is saved as `OwnerUUID` (decision 0082). Its goals (sitting,
following, teleporting, the owner's fights, begging) are in `mob::ai::{owner, beg}`,
the interactions (taming, trust, healing, sit and stand) in
`mob::interaction::pets`. The rules that come from Java Edition or the Minecraft
Wiki are listed in `docs/research/mob-runtime-constants.md` (Pets).

Horses, donkeys, mules and the undead horses share one engine, `mob::mounts`, that
other mounts can use, as it only follows their definitions: taming by riding and
feeding (`temper`), saddle, armour and chest (`storage`), the screen (`screen`), the
driver's keys, charged jump and corrections (`steer`, with the goals in
`mob::ai::ride_tamed`; decision 0104), the stats a mob draws, saves and hands on
(`stats`), floating (`buoyancy`) and the skeleton trap (`trap`). A mount's items are
in its `MobInventory` and nowhere else; every change goes through
`storage::change`. Their summons equal the native ones
(`src/entity/mob/tests/horses.rs`); what a client is told of the seat and the screen
follows public BDS captures, and the riding values come from Java Edition
(`docs/research/mob-runtime-constants.md`, Horses).

The bat (`sweep.py bat --client-capture`: bats under the open sky, resting in
one-block rooms, hurt, unroofed and approached, distilled by
`tools/bds-sweep/mob_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-bat.json`) is replayed by
`src/entity/mob/tests/bat.rs`: its summon, its pushes tick by tick, its wander
lengths and idle draws by distribution, and its resting (born resting,
settling about once in 100 ticks under a roof, waking by roof, player and
hurt). A float-navigating mob flies straight at the point its goal wants, with
no path search and no gravity (`mob::ai::fly`, decision 0069); the bat's
resting is native (`mob::ai::roost`).

The vex (`sweep.py vex --client-capture`: wandering, charging a survival player,
beside a cow, and decaying, distilled into
`src/entity/mob/ai/testdata/bds-1.26.51-vex.json`) is replayed by
`src/entity/mob/tests/vex.rs`: its summon, its wanders and charges tick by tick,
its waits by distribution, its hits and its decay. The vex class flies through
one held course, steered before its goals: no gravity, no block collision, a
push of 0.05 × speed a tick at the point and half its velocity on arrival
(`mob::ai::vex`, decision 0070). `behavior.charge_attack` hits after the move
(`tick_charge_hits`), and `damage_over_time` hurts with no cause.

The witch and the illagers: the witch throws and drinks its potions as the witch
sweep measured (`docs/research/witch-bds-1.26.51.md`, `src/entity/mob/tests/witch.rs`).
The vindicator, the pillager (`mob::ai::crossbow`) and the evoker (`mob::ai::spell`,
its fangs in `entity::evocation_fang`) follow their vanilla definitions; their summons
match BDS, but how they fight was never swept: the provisional values are in their
parity rows. A player with Bad Omen in a village brings a raid on it (`mob::raid`,
decision 0131), ravagers with it.
Pillager patrols follow their vanilla spawn rule (`spawning::delayed`): a captain
walks across the land and its followers with it (`mob::ai::patrol`).

Villagers trade, claim beds, job sites and bells (`mob::village`,
`mob::trade`), and the places they claim make their village, with golems,
children and a memory of players (decisions 0103 and 0129). The wandering
trader visits the players of the overworld (`spawning::wanderer`), unless
`/mobevent` or `doMobSpawning` turns it off, and leaves with the llamas it
leads. No village and no visit of BDS is captured.

The fish, the tadpole and the squids live in water. A mob with
`minecraft:movement.sway` swims with the control of `mob::ai::swim` (turning and
pushing as BDS's tadpole was measured to), along the swim paths of
`entity::navigation::swim`; `random_swim`, `swim_wander` and `swim_idle` give it
its goals, and `minecraft:flocking` (`mob::ai::swim_flock`) bends its course to
its school. Kelp, seagrass and waterlogged blocks count as water for it. The
squid classes swim in strokes instead (`mob::ai::swim_squid`). The pufferfish
puffs up through `minecraft:entity_sensor` (`mob::life::entity_sensor`) and
poisons through `minecraft:mob_effect` (`mob::ai::effect_aura`). A water bucket
used on a fish keeps its saved record in the item and gives the same fish back
(`item_use::fish_bucket`). How swimmers hop and fall out of the water is BDS's
(`measured/mobs/census.json`); schools and how squids swim are not measured;
`docs/research/mob-runtime-constants.md` lists the provisional values.

The dolphin, axolotl, turtle and frog live on both sides of the shore. With
`minecraft:movement.amphibious` a mob's paths lead over land and through water;
the goals that look for water, land or a nest (`mob::ai::shore`) read a bounded
number of blocks a tick. Out of water and rain `minecraft:drying_out_timer`
(`mob::life::drying`) runs down. A turtle or frog that mates gets pregnant and
lays eggs or spawn; `server::game::eggs` cracks, hatches and tramples them, and
zombies seek turtle eggs out. The axolotl plays dead (`mob::ai::play_dead`), the
frog eats small slimes and magma cubes (`mob::ai::frog`), the dolphin comes up
for air, leaps and swims with players (`mob::ai::dolphin`). Their summons match
BDS; none of what they do was swept, so their parity rows list it as provisional.

Guardians swim with the control of the fish, which `sway_amplitude` swings about,
and stay within the restriction of their `minecraft:home`. `mob::ai::guardian`
runs their beam: the server looks along it on every tick and `mob::combat::beam`
deals its damage. A guardian that does not swim has its spikes out. The elder
curses the players around it. Only their summons are compared with BDS; ocean
monuments spawn neither of them yet.

Nautiluses are mounts like the horses, with the control of the fish. Under water
`minecraft:free_camera_controlled` lets a ridden one go where its rider looks
(`mob::ai::ride_tamed`), at the speed and with the dash the server works out from
the keys; a position the client sends moves neither. The air of its rider pauses
(`player_life::breath`). A wild one that is hurt dashes at its attacker
(`mob::ai::aquatic_charge`, `mob::combat::charge`), and a drowned that touches a
wild zombie nautilus gets on it (`mob::ai::pull_in`). Only their summons are
compared with BDS.

Flyers with a path carry `minecraft:navigation.hover` (they stay up) or
`minecraft:navigation.fly` (they come down when they have nowhere to go). Every
goal that asks for a path then gets one through the air (`mob::ai::flight`): a
straight line where nothing is in the way, else the swim search with the air as
its water, bounded per search and per tick. A mob needs only the components:
`behavior.random_hover` and `behavior.random_fly` give it places to go,
`minecraft:home` keeps it near one (`mob::ai::go_home`), and
`behavior.move_to_block` sends it to a block (`mob::ai::move_to_block`).

The bee lives in its hive between flights. `server::game::utility::beehive` keeps
the bees indoors in the block's actor, lets them out by day, takes the honey they
bring and angers them at an unsmoked harvest or break; with silk touch they move
with the block's item. The phantom glides instead of pathing (`mob::ai::glide`);
`entity::spawning::insomnia` sends it to players who have not slept for the days
the player definition gives `minecraft:insomnia`. No capture shows either of them
flying: only their summons are compared with BDS.

The allay holds one item a player gave it (`mob::interaction::handover`), collects
the same kind into its one-slot inventory (`mob::ai::pickup`) and throws it to that
player or to the note block it last heard (`mob::ai::deliver`,
`mob::life::hearing`). An item is always in exactly one place: the ground, a hand
or an inventory, and it changes places in the exclusive step after the AI tick, one
mob after the other. `mob::life::dancing` serves every class with a `DanceClass`.

The parrot flies with `navigation.fly`, which comes down where a hovering mob would
stay up. Every player carries the `minecraft:rideable` of its definition as a
component, so `behavior.find_mount` and `mount` treat its shoulders like any mount;
`entity::riding::shoulders` says whose they are, pulls a pet up when its owner walks
into it and shakes it off. `mob::life::imitation` finds the sounds a parrot makes in
the game's own list.

The happy ghast floats like the ghast (`navigation.float`, `mob::ai::fly`) and is
ridden like a horse (`mob::mounts::steer`): `mob::ai::soar` turns the driver's keys
and view into one push a tick, so its speed and height are the server's. Its harness
is on its body (`mob::gear::body`), which is a slot of its own beside the armour. The
entity sensor of its definition makes it stand still, solid and squared up under
players; the server's copy of a player does not know that ground yet
(`minecraft:happy_ghast/is_collidable` in the catalog). Its young come of a dried
ghast in water (`server::game::dried_ghast`).

What actors and blocks do can be heard (`server::game::vibration`). A call site says
so in one line (`by_actor`, `at_block`, `to_block`); the pass after the tick's
movement gives each vibration to the listeners in the chunks around it, so nobody is
searched for, and at most 4096 are kept of a tick. A listener takes one at a time, and
it arrives a tick a block later (BDS redstone sweeps). Wool on the way or underfoot and
sneaking keep quiet. A new listener adds a line to `mob::life::hearing::{wants, hears}`
for a mob or to `Ear` for a block.

The sculk blocks are in `server::game::sculk`: sensors and calibrated sensors power
redstone and comparators, shriekers warn and in the end call a warden, catalysts take
the experience of what dies near them and grow sculk with it. A death that feeds a
catalyst pays no orbs. The warden (`mob::ai::warden`, `mob::life::suspicion`) sees
nobody: it is angry at whom it hears, smells or is hurt by, per suspect, and hunts the
one it is angriest at. Its anger at players is saved. No capture shows a shrieker, a
catalyst or a warden at work, only the warden's summon; their parity rows list the
values taken from Java Edition and the Minecraft Wiki.

The shulker sits in its shell on the side of a block (`mob::life::shulker`). Its
summon matches BDS and its health, goals, colours and shot are the pack's; what the
shell does (which side holds it, looking around, armour while shut, teleporting,
multiplying) follows Java Edition and is provisional, as is the flight of its bullet
(`entity::projectile::homing`), which finds its target one axis at a time. An end
crystal (`entity::end_crystal`) goes off by its definition's `on_hurt`. One hit marks
it and a system sets off the marked ones, at most eight a tick, so a field of them
goes one after the other without recursion. The same hit tells the dragon it heals
(`entity::dragon::crystal_destroyed`).

The ender dragon (`entity::dragon`) has phases and a flight of its own, not goals over a
path. The fight around it (`entity::dragon::fight`) is a resource of the End's world: the
first arrival (towers, crystals, closed exit portal, dragon), a death (open portal,
gateway, one egg, 12,000 experience once), and the respawn by four crystals. Towers,
gateways, the portal, a respawn, a perch and three deaths are compared with BDS 1.26.51
(`testdata/`, made by `tools/bds-sweep/dragon_fixture.py`). It is saved as BDS's `TheEnd`
record, so a fight goes on in either server. After a crash the exit portal that is built
decides ([decision 0132](../../docs/decisions/0132-the-built-exit-portal-decides-after-a-crash.md)).

The enderman (`sweep.py enderman --client-capture`, three rounds, distilled
by `tools/bds-sweep/mob_fixture.py` into
`src/entity/mob/ai/testdata/bds-1.26.51-enderman.json`;
`docs/research/enderman-bds-1.26.51.md`) is replayed by
`src/entity/mob/tests/enderman.rs`: its summon, the stare cone, aim point,
timing and exemptions (`minecraft:looked_at`), teleports by distribution
over seeded runs (the spawn-tick attempt, landings, the random rate in light,
dark and shade, two attempts per hurt, arrow dodges, far targets, water and
rain) and on the wire, which blocks it takes and how often, the carried block
as its main-hand item (decision 0066) and putting it down, and its
1.0625-block step.

### Measured item and falling-block motion

Grounded item drag applies default block friction (0.6) even when the
`floor(feet.y)-1` sample is air, such as on a bottom slab. The regression
`grounded_item_uses_default_friction_when_sample_below_is_air` covers this
boundary. Falling blocks stop all velocity on landing, including horizontal
motion. `PhysicsBody` requires `Age`; `step_body` receives the actor's age
before the lifecycle phase increments it. Dry grounded items below the measured
speed threshold advance only on their own four-tick phase, including after
their support is removed; zero-speed airborne items still advance each tick.
Water contact bypasses this throttle even when the water is too shallow to
float the item. Liquid current and flotation run before the throttle: a
throttled lava tick changes velocity without moving or applying final drag.

Water/lava material identity and `liquid_depth` are cached from the native block
registry at startup. Actor motion performs no string-based liquid resolution.
Currents are applied before flotation; source/depth sampling, falling-liquid
suppression, neighbouring currents and ground friction use the captured cases.

ECS tests that insert `ChunkData` themselves use
`WorldConfig::void_spawn_platform(1)`. `WorldConfig::default()` creates a
background generation pool and therefore requires a Tokio runtime, even when
the test never requests generated chunks.

The synthetic Endstone probe in `src/entity/tools/motion-probe` records
per-tick item air/water/lava/slab motion, falling sand and pickup boundaries.
Reserve the shared BDS slot first, install its package in the shared Endstone
venv (`python -m pip install -e src/entity/tools/motion-probe`), then run
`python src/entity/tools/motion-probe/run.py --harness PATH/TO/tools/bds-sweep
--client PATH/TO/bds-sweep-client.exe --output NEW_DIR`. Uninstall
`endstone-entity-motion-probe` afterwards. It is inert without its explicit
environment gate and uses TOOLING's lifecycle helper and scripted client,
never Minecraft. Actor wrappers are reacquired by runtime ID each tick because
Endstone wrappers do not keep destroyed actors alive.

For shallow-fluid contact/vertical-response bounds (all 16 liquid depths),
grounded-item tick throttling/support removal, merge boundaries and a falling-block
post-impulse trace, use `--probe fluid-contact`. Add `--wire-capture` and supply
the existing `bds-extractor.exe` as `--client` to retain the corresponding
packet capture under `OUTPUT/wire`; the runner waits for the recorder to flush.
`--capture-seconds` overrides its 25-second fluid-probe or 60-second motion-probe
window. `--probe kinematics` measures stacked fluids, directional currents and
staggered actor-age phases; `--probe flow-corners` measures combined currents
and stationary vertical pickup boundaries. `--probe ground-liquid` compares
settled off-phase air/water/lava items, recording terrain before and after each
step because native liquid updates can change the requested depth. These are
measurement tools, not runtime parity assertions.

The versioned `src/entity/systems/testdata/bds-1.26.51-*.json` fixtures retain
native snapshots, terrain observations and raw-capture hashes. The dedicated
`entity/systems/physics/bds_tests.rs` regressions compare each valid consecutive
native snapshot pair against one update: position tolerance 0.00002 blocks,
velocity tolerance 0.000001 blocks/tick, and exact grounded state. They also
cover all 16 liquid depths, stacked/cross-cell currents, actor-age phases,
support removal, wet-ground cadence/force ordering and post-impulse falling-block
landing. An actual ECS smoke run exercises chunk-backed water movement,
automatic `Age` insertion, the three captured off-phase ground cases and the
delayed support-removal transition; mob gameplay and real-client parity remain
separate gates.

`entity::spawn_item_drop(world, position, stack, thrower)` accepts feet positions
for popped items and the source player's eye position for throws. Hotbar Q,
open-inventory Q and whole-stack ctrl-drop controls in
`bds-1.26.51-player-drop.json` establish a half-block eye offset, zero vertical
velocity for a level throw, and ordinary pickup delay 10 plus an independent
global 40-update throw gate. All twelve thrower/other/zero-delay controls in the
49-case native matrix retain that gate, for either player. The owner identity
remains set after 60 updates even though the ordinary delay has expired.
`PickupDelay::new` creates an ordinary delay; `PickupDelay::player_throw` sets
both native gates. Their ticking and merge transfer stay together.

The fixture also retains 16 fractional/wrapped-angle controls. An executable
ECS constructor smoke and the permanent regression cover 19 distinct source
orientations with vertical-velocity tolerance below `1e-7` blocks/tick.
`unastar_rules::math::player_throw_direction` uses an immutable build-time
f32 lookup table: sample indices divide by the rounded lookup scale, rather
than multiplying by `TAU / 65536`. Captures calibrate stationary sources;
moving-source inheritance and native RNG seed matching are not claimed.

A source must carry `Rotation` and `RuntimeId`; otherwise spawning returns
`None` without consuming its stack. `ItemOwner` snapshots that source's unique
network identity (`-1` for popped items), and the viewer system sends it as
int64 actor data key 5 even after the source ECS entity leaves. An actual ECS
smoke exercises the viewer packet and the independent throw gate.

`--probe player-drop --sweep-capture` uses the built `bds-sweep-client.exe`,
starts `BDSSweep` and `BDSOther`, and records hotbar/inventory/whole-stack Drop
controls. It uses `/replaceitem` to synchronize authoritative source stacks:
direct Endstone inventory mutation did not send the required client update.
Raw client captures are under `wire`/`observer-wire`; an installed ClientDiff
plugin is given a fresh `CLIENT_DIFF_CAPTURE_DIR` under the same output.
The first three native motion frames remain unmodified before timing-control
teleports. Source eyes and angles come from the preceding `PlayerAuthInput`.
Add `--drop-angle-controls` to select fractional/wrapped angle controls instead
of the complete timing/motion matrix.



### Boats and minecarts

`src/entity/vehicle/` runs the boats and minecarts, with a chest or hopper and without; the command block
minecart runs no command yet. They come from their definitions as mobs do, but have no health, AI or living
physics.

- A boat floats, sinks over a downward bubble column by its definition's own events, carries two, and is
  steered by the first player in it, who takes the first seat from a mob. The server rows it from that player's keys by BDS's own step
  (`unastar_rules::boat`) and takes the place its client reports only within 0.1 of that
  ([decision 0148](../../docs/decisions/0148-row-a-boat-on-the-server-from-its-drivers-keys.md)).
- Minecarts are moved by the server alone, on every rail shape. Powered rails drive and brake them, activator
  rails throw riders out and light TNT, detector rails feel them.
- A vehicle has structural integrity instead of health and breaks into its item and what it holds. A minecart bears
  a little more than a boat and mends only half way.
- The chest of a minecart or boat is the inventory of a mount (`src/entity/mob/mounts/{storage,screen}.rs`),
  opened as a plain container. Hoppers, droppers and comparators reach it, and a hopper minecart fills itself
  (`src/server/game/containers/actors.rs`).

BDS 1.26.51 was measured for their spawn packets, how they fall and how a minecart runs on straight rails
(`src/entity/mob/tests/vehicles.rs`). The other numbers are provisional and listed in the parity rows.

### Armor stands

`src/entity/mob/armor_stand/` is what an armor stand's definition does not say. It spawns, falls and is saved
as a mob, but has no AI. A player gives it one item at a time and takes one back, by where it looks; sneaking,
or a redstone signal, changes its pose. Two quick hits break it into its item, an explosion, `/kill` or fire
leave only what it wore. Every item is in one place at any time: a use moves it in one step.

### Mob movement replication

**Who sees what.** Every actor, players included, is sent to the players in its
send range (`src/entity/send_range.rs`): the viewer's chunk within Δx² + Δz² ≤ 17
chunks of the actor's, whatever the view or simulation distance. An actor is
added in the tick a viewer comes into range and removed one tick after it
leaves. `src/entity/bds_send_range.rs` replays BDS's add and remove steps for
the sweep player, a cow, an item, an arrow and an orb along every walk of
`tools/bds-sweep/sweep.py range` (three view / simulation distances).

**Mobs, projectiles and experience orbs** replicate like BDS 1.26.51
(`src/entity/mob/net/network.rs`): a `MoveActorDelta` is measured against one
shared "last sent" movement state, and each viewer gets it only as often as the
actor's `minecraft:conditional_bandwidth_optimization` allows for that viewer's
distance (every ⌊min(d, D) / D × M⌋ ticks, `ticks` set to that number; the empty
component is 10 ticks over 80 blocks, so every tick within 8 blocks). Conditional
values apply while their filter holds: the vehicles' `is_moving` (0 / 0) is
answered by whether the actor moved in the tick before. A viewer's first update
and a change of ground contact go at once with `ticks` 0, and the shared state
moves on only when some viewer got the update, so far viewers can keep a stale
axis, as on BDS. A newly spawned actor's `AddActor` shows it as it spawned, its
rotation cut to whole rotation bytes; actors that are not living have head and
body yaw 0. A projectile that sticks in a block stops where its flight entered
it. `src/entity/mob/net/bds_replication.rs` replays two-client BDS captures
(`testdata/bds-1.26.51-replication.json`, from `tools/bds-sweep/sweep.py knockback
--items cadence|cadence2|cadence3 --observer`) packet for packet; `docs/quirks/bds.md`
lists the copied oddities.

**Other players** (`src/server/player_view.rs`): every input a player sends is
relayed to its viewers as one `MovePlayer` with the position, ground contact and
head yaw after the input, the input's tick, and the pitch and yaw before it, as
BDS does; `src/server/bds_player_relay.rs` replays 411 inputs of
`tools/bds-sweep/sweep.py walk`.

## Commands

Commands follow BDS 1.26.51 (`src/command/`):

- **Syntax is data.** `unastar-data`'s `available_commands.json` is a lossless
  projection of the `AvailableCommands` packet BDS sends at join (identical for
  members and operators). Unastar rebuilds the packet from it and sends it after
  `CraftingData`; tests prove it byte-identical to the member and operator
  captures. Game-rule defaults (`game_rules.json`, the join `GameRulesChanged`)
  and BDS's `/help` listing (`help_usage.json`) are measured the same way.
- **`/speed [multiplier]` and `/speed reset` are ours**, no commands of BDS
  (`src/command/exec/speed.rs`): an operator walks and flies that many times as fast
  (0.001 to 1000), to test how fast chunks load, until it leaves. Flying takes a game
  mode that can. The server takes its word for up to 64 blocks an input times the speed,
  and at least 64.
  A server lists it behind BDS's commands; `/help` does not know it
  ([decision 0163](../../docs/decisions/0163-offer-speed-which-bds-does-not-have.md)).
- **One parser** matches a command line against the captured overloads (every
  parameter type, selectors with all arguments, `~`/`^` coordinates, postfixes)
  and reports BDS's `commands.generic.syntax` position.
- **Executors are typed.** Each command declares one Rust enum with one variant
  per captured overload (`overloads!`, `arg_enum!`); registration checks the
  declaration against the captured syntax, and the executor matches over it.
  Feedback is BDS's `CommandOutputPacket`: the same translation keys,
  parameters, success flags and counts, plus the side packets BDS sends
  (rawtext target messages, `UpdatePlayerGameType`, `MovePlayer`, …).
- **Command and structure blocks** (`src/server/game/operator_blocks/`) can be
  placed, opened, edited and broken by operators in creative only. A stored
  command runs from a source of its own at the level `gamedirectors`, never as
  the console or as a player; `commandBlocksEnabled`, `commandBlockOutput` and
  `maxCommandChainLength` are read
  ([decision 0124](../../docs/decisions/0124-give-stored-commands-a-level-of-their-own.md)).
- **Evidence is a replayed capture.** `tools/bds-sweep/command-script.txt`
  (908 steps in segments, including server-console lines and a second player
  who joins, watches and leaves) was run on BDS 1.26.51 and its answers
  committed (`crates/bds-extractor/captures/1.26.51/operator-commands/feedback.json`);
  each executor's `bds_capture` tests replay their segment on the test harness
  (`src/command/exec/evidence.rs`) and compare every answer, the feedback
  packets, the console lines and what the second player received with BDS's.
- **`/execute`** runs its subcommands as a list of execution contexts (actor
  sources, positions, rotations, the eye anchor) and nests other commands
  through the same registry; chains are validated with the whole line when it
  is parsed. Selectors read entity tags (`tag=`), the scoreboard (`scores=`) and
  input locks (`haspermission=`).
- **Permissions:** players have BDS command level `any`; operators
  (XUIDs in `server.operators` of the config or in `permissions.json`, or `/op`
  and `/permission` from the console) get `gamedirectors`, BDS's operator
  abilities and permission level. Unknown commands answer
  `commands.generic.unknown`, commands above the source's level
  `commands.generic.error.permissions`. Client-supplied origins never grant
  permissions, and a scheduled function has the rights its player still has when
  it is due. Other operators see a player's successful commands as BDS's grey
  admin line.
- **Server console:** lines typed on stdin run as commands with owner level
  (so `/stop`, `/op`, `/deop`, `/allowlist`, `/permission`, `/save` work there);
  like BDS, each answer is one log record (messages one per line, `ERROR` when
  the command failed), printed in English from the vanilla `en_US.lang`.
- **Order:** a player's command runs on arrival, before everything the players
  did that waits for an input, so a `/setblock` is in place for that player's
  inputs of the tick, also for one sent just before it, as on BDS
  (`src/server/game/command_order_tests.rs`). The console's lines run after the
  players' inputs.

Every command BDS advertises is implemented except `/packstack` and `/ride`
(and the Editor's `/editor-allowlist`); these stay advertised exactly as BDS
sends them and answer a literal "/<name> is not implemented in unastar yet"
failure. As on BDS, a line is parsed before its permission is checked. Each command's status is in
[`docs/parity/commands.toml`](../../docs/parity/commands.toml); odd BDS answers
copied on purpose are in `docs/quirks/bds.md`. Known differences from BDS:

| Command | Difference | Why |
|---|---|---|
| Old block and item names (`unastar_data::legacy_names`) | A data value no item has answers `commands.give.item.invalid` | Not measured |
| `/give` | `PlayerHotbar` sent with `shouldselectslot=true` | Shared inventory resync |
| `/weather` without a duration | Lasts 6000 to 18000 ticks | Not measured |
| `/setworldspawn` | New players stand in the world spawn block; BDS's `spawnRadius` spread is not applied | Not measured |
| `/tickingarea` | Only areas of the world's own dimension load; preloaded areas load like any other, at once and after what players need, and mobs spawn in an area only near a player | One dimension per world; when BDS loads areas is not measured |
| `/clone`, `/structure` | Whether BDS's `/clone` copies block-entity data, as ours does, is not measured; `/structure` saves no dropped items, plays no animation and leaves out what is not loaded | Not built |
| `/execute` | `in` a dimension the server does not run fails with a literal message | A server can switch the Nether and the End off |
| `/tp` | A mob or an item sent to another dimension stays, with a literal message | Mobs and items go through portals only |
| `/replaceitem` | What a mob puts on its head sounds above its feet, not at its snout | No head offset per mob |
| `/mobevent`, `/scriptevent` | Switches and events are kept or acknowledged but nothing acts on them | No mob events or behaviour-pack scripts |
| `/aimassist` | `set` always answers that the camera type is unsupported | The client's camera type is not tracked |
| `/place`, `/locate` | With `java-data` alone, `/place feature` builds the 63 features the Java-style generator has too; jigsaw structures, feature rules and other features answer "not implemented". `/locate` answers when its search is done, one search a player ([0136](../../docs/decisions/0136-search-for-places-on-a-thread-of-its-own.md)) | BDS's search order and its answers to `/place` are not measured |
| `/script`, `/wsserver`, `/reloadconfig`, `/reloadpacketlimitconfig` | Answer as BDS without script packs; `script diagnostics stopcapture` answers "not implemented"; no websocket connection is made | No script runtime or websocket client |
| `/gametest` | Answers as BDS does for a world without GameTests | No behaviour-pack scripts |
| `/tellraw`, `/titleraw` | A malformed JSON message's syntax error names another token | Unastar parses JSON in one piece |
| `/help` | Lists the operator listing for the console too | Owner-only usage lines were not captured |
| Item names in feedback | Flattened block items without their own language key use the title-cased identifier ("Red Wool") | Block names are measured as translation keys only |

Adding a command: declare its overloads and write `run` in
`src/command/exec/<name>.rs`, then add one `register` line in
`src/command/exec/mod.rs` (see `src/command/mod.rs` and the existing executors).
Tests use `exec::test_support::Harness`; to compare with BDS, add the
command's lines to a segment of `tools/bds-sweep/command-script.txt`, capture
(`tools/bds-sweep/README.md`), commit the feedback with
`commit_fixtures.py --commands` and replay the segment with
`exec::evidence::Replay::assert_segment` (the ignored
`survey_the_bds_capture` test lists every differing answer). The loopback check
is `cargo test -p unastar --test commands_e2e -- --ignored --nocapture`.

## Gameplay Permissions and Chat

Incoming chat queues a cancellable `PlayerChat` event without sending packets.
The plugin manager alone broadcasts the default chat message after event dispatch,
and cancelled events produce no default chat delivery.

Inventory transactions compare original slots with server state and validate
registry IDs, maximum counts, metadata, containers, and item conservation before
committing atomically. Creative creation requires server Creative mode, and names
only stacks of the creative inventory or copies of held ones. Unsupported
stack-request operations return an error and resend inventory instead of reporting
success or accepting client item grants.
Creative acquisition retains the advertised damage, block runtime ID, and NBT;
plugin item grants store the same block runtime ID they send to the client.

Block states are always canonical 1.26.51 palette ordinals inside the server
(chunks, storage, items, plugins). `server.block_network_ids` picks how they are
numbered on the wire and advertised by `StartGame.block_network_ids_are_hashes`:
`hashed` (default, as BDS 1.26.51 advertises) sends each state's FNV-1a hash of
its `{name, states}` NBT; `sequential` sends the ordinal, which the client only
matches because `StartGame` defines the 98 vanilla data-driven blocks (see
`unastar-data`). Every packet that carries a block state translates at the wire
(`BlockNetworkIds::to_wire`/`from_wire`): sub-chunk palettes, `UpdateBlock`,
block `LevelEvent`/`LevelSoundEvent` data, falling-block actor data, and item
descriptor `block_runtime_id` (where 0 stays "not a block").
`tests/wire_block_identity.rs` decodes generated chunks from their wire bytes
through independent client models of both schemes.
Every non-air item the server sends carries Bedrock item user data
(`item::user_data`): the default is BDS's empty encoding (ten zero bytes,
eighteen for the shield). The client drops the connection with `BadPacket`
right after spawning when creative items carry an empty buffer. Client user
data is stored verbatim and compared decoded, so a default buffer equals none.
Enchantments are the generated `unastar_rules::ids::Enchantment` (decision
[0052](../../docs/decisions/0052-generate-one-enchantment-type.md)): a stack
decodes its `ench` levels once when its user data is set, so
`stack.enchantment_level(Enchantment::Sharpness)` is an array index capped at
the highest vanilla level, and
`item::enchant::with_enchantments` writes them back. `ench` entries with ids
that are not Bedrock enchantments stay in the buffer untouched.

Block interaction requires Survival or Creative mode and server-position reach
(five blocks in Survival, six in Creative, measured to the block's bounding box).
Survival breaking follows BDS input by input:
- The break advances once per `PlayerAuthInput`, not per server tick. Inputs that arrive together
  are applied together, as BDS does; a player's inputs after one that completed a break wait one
  tick, for its commit.
- The server completes the break itself when the progress does.
- A client prediction is accepted only on the input that completes the break. An early one gets
  the blocks back and the break goes on.
- `StopDestroyBlock` does not end the break, and a completed break goes on at that position from
  zero.
- Every input is answered with BDS's crack events, and no sound is sent to the breaking client.
  Other players near the block hear its hit sound every fifth input.
- In creative, `StartDestroyBlock` breaks the block at once, except with a sword, the trident or
  the mace. An input carrying `CreativeDestroyBlock` is refused as malformed and ends the session,
  as on BDS.

- A block put where a break goes on is broken by the inputs since counted at that block's speed:
  at once if it is no slower than the progress built over the air.

`server/game/blocks/breaking_tests.rs` replays BDS captures of all of this, one with a second
player watching, in the `vanilla` protection tier. The default tier, `standard`, guards breaking
([decision 0056](../../docs/decisions/0056-guarded-block-breaking.md)): it closes two things a
modified client could use (`fast_breaking` and `air_breaking` in the
[register](../../docs/guides/protection.md)). At most one input of progress counts per server tick since the
progress began (a lagging client may catch up, never get ahead), and the progress begins again
when the block at the position is no longer the one being broken.
Block break/place intents dispatch before mutation; cancellation sends authoritative
corrections. Allowed intents revalidate current state before committing, and
Survival and adventure placement consumes one server-owned selected item. Placement
does not replace occupied blocks. An adventure player breaks and uses items only on the
blocks its item's `can_destroy` and `can_place_on` lists name (`blocks/adventure.rs`).
Item-specific replacement and unsupported inventory operations are not implemented.

Survival block clicks answer like BDS 1.26.51 click by click
(`server/game/placement_capture_tests.rs` replays the 780 captured clicks of
`server/game/testdata/bds-placements*.json`, one file per case group, for the clicking
player and for a second player watching): the placed state (orientation rules in
`server/game/placement.rs`), refusals where the block could not stay, the six
`UpdateBlock` corrections after every click, the placement sound (`place` and the
per-item sounds of `server/game/place_sounds.rs`), the inventory resync, and what the
other player is sent (blocks, sounds, level events, block actors). Stacks describe
the block BDS describes them with (`unastar_data::item_blocks`, measured for every
item). Covered since round 2: door hinges from neighbouring doors and blocks; coral
fans on floors and walls (placed dead out of water) and coral blocks dying 45 ticks
after any placement out of water (or 54 to 184 ticks after their water goes,
`block_update/coral.rs`, `crates/unastar-data/data/measured/block_updates/coral_timing.json`); skulls; beehives, bee nests, looms, chiseled bookshelves, decorated pots,
crafters, grindstones, shelf mushrooms; bells under blocks and on walls; vines, glow
lichen, sculk veins and resin clumps on every face; stacking candles, snow layers, sea
pickles, turtle eggs and petals; candles on cakes; seeds and other planting items (a
cave vine with BDS's random age); player-placed leaves; string, linked to the
tripwire beside it. Since round 3 (`testdata/bds-placements-leftovers.json`): cake
eaten slice by slice (a candle cake drops its candle; a full player eats only on
peaceful) and flower pots taking the 37 plants BDS takes and giving them back
(`server/game/flower_pots.rs`). Placed blocks BDS announces with a block actor get the measured
default (`unastar_data::block_updates::block_actor_default`, `block_actors.rs`).

Signs (`server/game/signs.rs`) work like BDS: placing one opens its editor for the
placer (the actor is locked for them), using one opens the side the player faces,
the client's edit (`BlockActorData`) is applied for a player with the sign open (both
sides' text, up to 512 characters each), dyes, glow ink sacs, ink sacs and honeycomb
change it, and the text is kept in the chunk's block actor (saved and sent with the
chunk). Doors, trapdoors, fence gates, buttons and levers open, close and press on
use (`server/game/block_use.rs`); buttons pop back after 20 or 30 ticks. Not copied:
the attribute and actor-data resend BDS sends after every click, banners (BDS's
banner stack carries item user data unastar's lacks), the plant a broken flower pot
holds, and the click corrections BDS sends after lighting with flint and steel.

Redstone (`server/game/redstone/`) runs like BDS 1.26.51, tick by tick
(`redstone/tests.rs` replays every circuit of
`crates/unastar-data/data/measured/redstone/`; decision
[0041](../../docs/decisions/0041-run-redstone-as-a-two-tick-circuit-update.md)). The circuit
is worked every other game tick; a change made in a tick is seen from the next update of a
later tick. An update takes each dust's level from the outputs as they stand (and shows it on
the dust), then the new outputs of repeaters (delay, pulse stretching, locking), comparators
(compare, subtract, block and container readings), torches (burnout) and observers, then the
blocks power acts on: lamps, doors, trapdoors, fence gates, copper bulbs, hoppers (locked),
dispensers, droppers, crafters and powered and activator rails. Which
blocks conduct, cut climbing dust and let dust climb are measured per block
(`unastar_data::redstone`). Levers and buttons switch through `block_use.rs`.
Targets, daylight detectors and trapped chests give power by public references. A circuit already
in a chunk loaded from disk starts working once a block next to it changes.
An update looks only at the chunks where something was stirred and those their circuits reach
into (`redstone/parts.rs`). A new source of power that no block state shows has to stir its chunk;
in tests every update is decided again for all circuits and compared.

Pressure plates (`redstone/plates.rs`) press in the tick an actor touches them and release at a
check every 20 ticks (10 for weighted plates), replayed against BDS from the measured actor
positions.

Pistons (`redstone/pistons.rs`, decision
[0050](../../docs/decisions/0050-move-pistons-from-the-circuit-update.md)) read their power in
the circuit update and move a tick later; heads and moving blocks appear at once and land two
ticks later; at most 12 blocks move, slime and honey drag their neighbours, and how each block
moves, breaks or holds is measured (`unastar_data::pistons`). Block actors move with their
blocks; clients get the `PistonArm` and `MovingBlock` actors. Actors are not pushed yet.

Explosions (`server/game/explosion.rs`) break blocks along 1352 rays, drop every block they
break (and what a broken container held) and hurt and push actors by distance and exposure,
compared with BDS (`explosion/tests.rs`, `crates/unastar-data/data/measured/explosions/`): the
blocks by distribution, each hurt and push exactly. Simultaneous fuses index actors in
4×4×4 buckets. Each blast sees earlier drops and moves. Rays and sight lines reuse cells
while the surrounding chunk revisions match (`explosion/cells.rs`).
Power primes TNT in the circuit update; the
primed TNT (`minecraft:explode`, `entity/mob/combat/explode.rs`) explodes 81 ticks later a
sixteenth of its height above its feet. With the `tntExplodes` game rule off, players, power and
explosions leave TNT blocks standing.

Liquids (`server/game/liquids/`) flow like BDS 1.26.51, tick by tick (`liquids/tests.rs`
replays the cells of `crates/unastar-data/data/measured/liquids/`; decision
[0051](../../docs/decisions/0051-tick-liquids-per-chunk-in-a-random-chunk-order.md)). A liquid is
still until a block beside it changes or a bucket places it (`liquids::place_source`,
`liquids::take_source`); water then ticks every 5 game ticks, lava every 30 (10 in the
nether). Flow, falling, the drop search, sources between two sources, obsidian, cobblestone,
stone and basalt follow the measured rules; per block, a liquid breaks it, fills its liquid
layer or stays out (`unastar_data::liquids`). Concrete powder with water above or beside it
hardens: at once where it is set or lands, a tick after water came to it, and in mid-fall in the
first water with more water above or beside it; water inside a waterlogged block does nothing to
it, nor does lava (`liquids/tests/powder.rs` replays the sweeps). A block that holds water keeps the
water it is set into, and air set over it leaves the water as a source. Ticks crossing into another chunk land
early by BDS's random chunk order; changes are sent once per tick, batched per subchunk. Not
modelled: BDS's order for ticks due in the same game tick, nether water evaporation, bubble
columns and sponges.

Random block ticks (`server/game/random_ticks.rs`) follow BDS 1.26.51 by distribution
(`random_ticks/tests.rs` compares measured fields of
`crates/unastar-data/data/measured/random_ticks/` by chi-square): each sub-chunk of a ticking
chunk gets `2 x randomtickspeed` random positions per game tick (a block is ticked
`randomtickspeed / 2048` times per tick on average). Crops grow by the growth factor of the
farmland around them, sugar cane ages and grows to three blocks, farmland dries away from
water and turns to dirt, grass spreads to dirt, leaves with no log within four steps through
leaves decay, and copper oxidises (a door's halves together), held back by younger copper
near it. Crops grow and grass spreads only at a light of 9 (measured); crops by the light of the
hour, so at night only beside a light. Ice and snow layers melt by block light, and lava lights
what it ignites.

The other plants grow in `server/game/growth/`, by random ticks and by bone meal: saplings,
stems and the small crops, cacti with their flowers (measured like the crops), bamboo, kelp,
the climbing vines, chorus, mushrooms, sea pickles and budding amethyst. Their rates follow public
references; saplings, stems, berries and bamboo need the light measured for wheat. Trees, huge
mushrooms and fungi are features of the Java-style generator, run on an overlay of the live blocks:
they appear whole through the normal block writes, or not at all when they do not fit or reach a
chunk that is not loaded (decision [0087](../../docs/decisions/0087-grow-saplings-with-the-java-style-tree-features.md)).
Random ticks try at most four trees in a game tick (`TREES_PER_TICK`); the other saplings try
again later. Liquids and coral beside a plant react to it as to any other block.
Java feature placement, including `/place feature`, trees other than poplar, huge
mushrooms, fungi and spreading vegetation with bone meal, requires `java-data`.
Poplar growth uses Bedrock states directly.

Weather (`world/weather/`): rain and thunder each have a countdown that flips them while
`doWeatherCycle` is on; `/weather` sets both, `level.dat` keeps both. `weather::sky` answers
what falls on a position (rain level, blocks that stop rain, the biome's rain and its
temperature by height) for mobs, players, fire, farmland, cauldrons and lightning. Every tick a
sixteenth of the ticking chunks have one column looked at, where water freezes, snow settles up
to the biome's `snow_accumulation` and cauldrons fill. A thunderstorm strikes each ticking chunk
once in 100000 ticks on average: `weather::lightning` finds a rod or someone near, pulses the
rod, cleans copper, starts fires and hurts what stands around with the bolt as the attacker.

Fire blocks (`server/game/fire/`) tick every 30 to 39 ticks, at most 128 of them in one server
tick; the rest wait for the next, and fire outside the simulation distance sleeps until its
chunk ticks again. How readily each block catches fire and burns away is measured
(`unastar_data::fire`), and `fire/tests.rs` compares how long fire lasts with a BDS recording.

Gameplay reads the light at a position with `world::light::brightness` (the brighter of the
darkened sky light and the block light) or `block_light`. Block light is worked out by the read:
it lights the sub-chunks around the position the first time, and follows the writes chunks logged
since. Writes, loads and idle ticks cost nothing, and nothing is sent to clients, which light
their own world (decision 0076). `examples/light_bench.rs` times it. Rain and thunder darken
the sky for every daylight check. Sky light that comes in from the side is searched for by the read
(`world::light::sky`, decision 0140). The `is_brightness` filter
and the enderman's teleport still read the sky light alone.

Using a crafting table (unless sneaking with an item in hand) opens BDS's
WORKBENCH screen (type 1 at the block, no actor) from the shared window-ID
counter; ItemStackRequest crafting then uses the 3x3 grid. Crafts from the recipe book
(`CraftRecipeAuto`) take their ingredients from anywhere in the inventory; the server works
out the result, creates several results one by one and refuses a request that leaves some. A craft of one
result in the grid may leave some: the rest is gone, as on BDS. Closing a screen leaves the
items on the cursor, in both crafting grids, in the slots of a trade and in a station where they
are, until such a screen is opened again. Leaving the world gives everything back; what does not
fit is thrown.

Anvils, grindstones, smithing tables, enchanting tables, stonecutters and
cartography tables open the same way (`server/game/inventory/stations/`; maps in
`server/game/maps/`); the loom
does not open yet. Their inputs are slots of the player's UI container. The server
works every result, price and offer out from those slots and refuses a request that
does not take exactly them. Rules come from the BDS captures and the packs
(decision [0074](../../docs/decisions/0074-take-station-rules-from-captures-and-packs.md)),
enchanting offers from the player's seed
(decision [0075](../../docs/decisions/0075-draw-enchanting-offers-from-the-players-seed.md)).

`BlockPickRequest` follows the BDS 1.26.51 pick-block behaviour (`server/game/inventory/pick.rs`):
reach 14 blocks in Creative and 8.7 otherwise from the eye to the block corner,
hotbar matches are selected, main-inventory matches swap into the hotbar, only
Creative creates the item, and an `item_lock` held item is never displaced. The
picked item is the one of the measured table (`unastar_data::block_picks`: a wall
sign gives its sign, a crop its seeds), otherwise the block's own item when it is in the
creative content, and `GuiDataPickItem` names it first: a block item
by its block's measured translation key, another item by its native name key
when the vanilla language file has it (a bed goes unnamed). A pick with data
copies a block actor's data (up to 64 KiB) with the lore `(+DATA)`, never that of a
command or structure block.

### Containers

Chests (single and double), trapped chests, barrels, ender chests, furnaces,
blast furnaces, smokers, hoppers, brewing stands, shulker boxes, copper chests,
dispensers and droppers have block actors (`crate::block_entity`, world
integration in `server/game/containers.rs`, the last five in files of their own
under `server/game/containers/`):

- Placing one creates its actor in the chunk; every committed change
  re-encodes the BDS actor NBT into the chunk and marks it dirty, so contents
  persist through LevelDB and BlazeDB and reach clients with the subchunk.
  Unmodelled keys (`CustomName`, `LootTable`, `isMovable`) are kept.
- Using one opens BDS's window (`ContainerOpen {id, type, clicked block, -1}`
  then `InventoryContent`); the I4 engine moves items with BDS's per-screen
  allow-lists (`LevelEntityContainer`, `BarrelContainer`, furnace ingredient,
  fuel and result containers plus the player's hotbar/inventory/cursor).
- Chests pair with an unpaired neighbour of the same type and facing, the
  existing chest leading its 54-slot window; lids open for the first viewer
  and close for the last (barrels flip `open_bit`).
- Breaking drops the contents (random 10..30 item chunks, furnaces whole
  stacks; also with `doTileDrops` off, when the block itself and every other
  broken block drop nothing), unpairs the partner and closes viewers with a server-initiated close.
- Furnaces tick per BDS (cook 200 or 100 ticks, measured fuel times scaled by
  the cook interval, progress decay, lit/unlit swap, `ContainerSetData` 0..3);
  every measured fuel burns a furnace for its BDS time (`containers/tests/fuel.rs`)
  and pay XP straight to the taking player. Follow-up: spawn XP orbs once the
  entity lane's XP orb entity reaches main (also for breaking a furnace).
- Hoppers move one item per 8 ticks between containers (furnace input from
  above, fuel from the side, output from below) and collect dropped items.
- Ender chests show the player's own 27 slots, saved in the player record.
- Brewing stands brew the pack's recipes in 400 ticks, 20 brews to a blaze powder,
  and show their bottles on the block; a running brew is saved every 100 ticks; what the window is sent matches BDS's
  recording packet for packet (`containers/testdata/bds-brewing.jsonl`).
- A broken shulker box is one item holding its contents, however it breaks, and
  placing it puts them back. No box goes into a box. An item carries at most
  256 KiB; the rest falls beside it
  (decision [0089](../../docs/decisions/0089-bound-what-a-dropped-shulker-box-carries.md)).
  It stays shut while a block is in the half block its lid opens into, and a
  cauldron's water washes its colour off (both after public references).
- Copper chests keep their contents as they age, are waxed or scraped; the
  halves of a double chest stay the same block.
- Dispensers and droppers fire 4 ticks after power reaches them. Dispensers
  shoot arrows and thrown items, use buckets, bone meal, flint and steel and
  TNT, place shulker boxes, spawn eggs, wax, shear, light and fill bottles, and dress a player in
  front (`containers/dispenser/`); everything else pops out. Droppers feed the container in front. A
  shot waiting while its chunk unloads fires when the chunk is back; one waiting at a stop is lost.

Generated chests unpack their loot table the first time they are opened,
broken or reached by a hopper, with the saved seed and the Java `fill`
spreading algorithm; BDS's random sequence is not reproduced, so a seed gives
different (but table-valid) contents than BDS.

Not implemented: chest obstruction (Bedrock's default `minecraft:chest_obstruction`
rule is `shape`, and bottom slabs and sitting cats block opening, but which
vanilla shapes obstruct needs native evidence the capture bot cannot produce
yet), a shulker box's lid pushing what is in front of it, trapped-chest
redstone, furnace ambient sounds, and the `Block` compound BDS adds to saved
block items (a shulker box item carries it).

BDS evidence: the `BlockActorData` a newly placed chest is announced with is
compared against a BDS 1.26.51 capture (`containers/testdata`). Windows, lids,
`ContainerSetData` and hopper timing still follow the BDS research notes. BDS
ignored the client-diff bot's clicks until the bot sent the loading-screen
packets (`tools/client-diff/README.md`); with that fixed a chest opens for the
bot, and a window capture is the next step. They are covered by
`containers/tests.rs` and the loopback test `tests/container_loopback.rs`
(take the native lock to run it).

### Item use

Eating, durability, tools on blocks and ranged items live in
`server/game/{item_use,hunger,effects,attributes,durability}`. Item facts
come from data: food values, effects, `using_converts_to` and use durations
from the pack's `minecraft:food`/`use_modifiers` (or the native
`maxUseDuration`), durability from `minecraft:durability` or the native
`maxDamage`, exhaustion from `player.json` `exhaustion_values`, block
conversions from registered block names. Evidence: the BDS 1.26.51 capture
`tools/client-diff/runs/item-use-20261029` (client-diff `item-use-*`
scenarios); "public reference" rows are not measured yet and are listed in
`docs/quirks/bds.md`.

| Behaviour | Status | Evidence |
|---|---|---|
| Eat/drink: start on air use, server finishes after the use duration, early consume finishes at once, release or slot switch cancels | done | BDS capture (timing, `CompletedUsingItem` 1 / -1, burp at eye - 0.1, using flag word to the user too) |
| Food values, effects (in document order), removed effects, bowls/bottles, the burp, milk clears effects | done | every vanilla food eaten against the BDS food captures (`server/game/item_use/food_tests.rs`) |
| Suspicious stew effects (data 0-13), the Saturation effect (food level only), chorus fruit teleport (random x/z kept, teleport sounds) | done | BDS food captures |
| Chorus fruit teleport | done | `on_use_range` from pack data; 16 tries and the landing search are public references |
| Hunger tick: exhaustion steps, regeneration at 18 food, starvation floors, peaceful refill | done | survival research; hunger drain matched the capture (0.005 x 256 per tick) |
| Exhaustion from sprinting, swimming, jumping, mining, attacking, being hurt | done | `player.json` values; movement exhaustion matches the BDS movement capture tick by tick (`entity/player_life/tests/movement.rs`) |
| Attribute sync (health, absorption, hunger, saturation, exhaustion, movement with the sprint modifier) to the player and its viewers | done, changed values once | BDS join ranges and movement capture; BDS also repeats some attributes, not copied |
| Player effects (regeneration, poison, wither, hunger, saturation, absorption, health boost, resistance, fire resistance, speed and slowness attributes, instant health/damage) and `MobEffect` packets | done | the shared `entity::effects` step, replayed against BDS effects captures (`entity/effects/testdata`) and the stew/golden apple captures; BDS sends a duplicate modify after a stew effect, not copied |
| Tool wear: mining (swords, mace, trident 2; other tools and shears 1; non-tools 0), melee (swords, mace, trident, spears 1; other tools 2), bow and crossbow shots, Unbreaking, break sound | done | BDS mining and attack sweeps (`unastar-data/data/measured/`) for mining and melee wear; Unbreaking and sounds are public references |
| Break time: tier speed, Efficiency (not on a sword's cobweb speed), Haste `(1 + 0.2L) × 1.2^L`, Mining Fatigue `0.21^L`, harvestability divisor | done | BDS mining sweep, every measured cell within ±1 tick (`server/game/mining/measured_tests.rs`); airborne, riding and underwater divisors are public references |
| Melee damage: measured per item, Sharpness +1.25 per level truncated to whole points | done | BDS attack sweep (`entity/mob/combat/hit/measured_tests.rs`); critical hits, Strength and the sprint and Knockback pushes as in the PvP sweep |
| Weapon enchantments (Smite, Bane of Arthropods, Impaling, Fire Aspect, Breach, Density, Wind Burst), a mace's smash, Thorns, the protection enchantments by cause, Power, Punch, Flame, Infinity, Multishot, Piercing, Quick Charge, Mending, the curses, the turtle helmet | done, numbers provisional | `entity/mob/combat/enchant.rs`, `enchant_armour.rs`, `entity/projectile/enchanted.rs`, `server/game/mending.rs`: Minecraft Wiki numbers, listed in the parity row `crafting.enchantments` (which causes armour and the protection enchantments reduce, and the 80 % cap, are measured: `unastar_data::armour_causes`); a level counts at most as the highest vanilla one |
| A mob's armour, worn and its own, reduces damage | done | husks in netherite against TNT (`server/game/explosion/tests/round2/live.rs`); only the husk's own points are measured |
| Melee reach (6 blocks from the eye to the mob's box) and a killing hit showing only the death | done | BDS spear capture (`entity/mob/combat/hit/spear_tests.rs`): a sword hit 5.55 blocks away lands, 6.55 does not |
| Item cooldowns (`minecraft:cooldown`): a spear's attack cooldown starts on a hit and on a jab that hits nothing, `PlayerStartItemCooldown` with the category, every hit and jab of that category refused while it runs | done | BDS spear capture (`entity/mob/combat/hit/spear_tests.rs`); the ender pearl and the wind charge start theirs when thrown |
| Spear jab (`UseAsAttack`, also packed into the input): the tier's miss sound and the cooldown, no damage; holding a spear sets the using flag | done | BDS spear capture; a jab that pierces several entities is not done; the charge (kinetic damage) follows Java Edition's rule (`entity/mob/combat/spear.rs`) |
| Missed swing (`MissedSwing` input): the item's `swing_sounds` miss sound or `attack.nodamage` | done | BDS spear capture |
| `/enchant` on spears | done | BDS command capture (`item/spear_enchant_tests.rs`) |
| Armour wear when hurt (`max(1, floor(damage/4))` per piece with armour points; the elytra never) | done | BDS armour-wear sweep (`entity/player_life/tests/hurt.rs`) |
| Grid repair (multi recipe `...0001`) | not done | BDS advertises it; result rule unmeasured |
| Hoe, shovel, axe (strip, wax off, scrape), honeycomb on copper, shears on pumpkins: blocks, sounds, level events, drops, arm swing, wear, corrections and resent inventory | done | BDS tool-use capture (`server/game/item_use/tool_use_tests.rs`); copper doors (both halves change) and trapdoors while sneaking not measured, copper chests and golem statues left alone |
| Fire charges on blocks | done | public reference; not measured |
| Flint and steel: the click corrections, update, `ignite` position, relit campfire actor data and wear (no slot update) | done | BDS capture (`server/game/item_use/flint_tests.rs`) |
| Placed containers announced with actor data: chests, ender chests and barrels, not furnaces or hoppers | done | BDS capture (`server/game/containers/tests.rs`) |
| Bone meal on crops, stems, grass, saplings, mushrooms, fungi, nylium, moss, bamboo, vines, kelp, sugar cane and sea pickles | done | public reference (`server/game/growth/`); grass, dripleaves, seagrass, glow lichen and petals too |
| Buckets: take and place water, lava, powder snow; milk | done | BDS buckets capture (`server/game/item_use/bucket_tests.rs`, sounds at the player's feet); liquids do not flow, no waterlogging, fish and tadpole buckets keep their mob (`server/game/item_use/fish_bucket.rs`), the axolotl's is not done (it cannot spawn) |
| Fishing: cast, flight, bobbing, bite, catch, pulling mobs, wear | done | BDS fishing recording replayed (`server/game/item_use/fishing/tests.rs`); wait and bite lengths, rain, range and the rod's durability provisional (parity `player.fishing`) |
| Bow, crossbow, snowball, egg | done | capture (speeds 3.0/3.15/1.5, sounds); throws replayed against the BDS throwables capture (`server/game/item_use/throw_tests.rs`); draw curve and spread are public references |
| Splash potions and experience bottles: splash colours, effects by distance, fire put out, orbs | done | BDS throwables captures (`server/game/item_use/throw_tests.rs`); the splash reaches players only |
| Spawn eggs on blocks: survival use, peaceful monsters, the PlayerSpawnedMob event | done | BDS buckets-eggs capture; a spawner set by an egg not done |
| `/give` user data (Damage 0, banner, map, fireworks) | done | BDS `/give` sweep of every item (`command/exec/give.rs`) |
| Stuck arrows: shake, pickup, despawn after 1200 ticks | done | capture (shake event); lifetime is a public reference |
| Ender pearls: cooldown, landing, fall damage, endermites | done | two BDS recordings (`server/game/item_use/thrown_tests/pearl.rs`); landing beside a wall instead of in it is ours |
| Lingering potions and area effect clouds | done | BDS recording, tick for tick (`thrown_tests/cloud.rs`); instant effects at half strength are a public reference |
| Wind charges: launch, burst, spared fall, doors and buttons | done | launch from the BDS throwables capture (`thrown_tests/wind.rs`); the burst's push, blocks and fall rule are public references |
| Firework rockets: from a block, pushing a glide, star damage | done | BDS recording of the climb and of two boosts (`thrown_tests/rocket.rs`); lifetime, star sounds and damage are public references, and so is all of a rocket a crossbow shoots from the off hand |
| Eyes of ender: rise, drop or shatter | partial | public reference; they fly to the nearest stronghold of a Java-style Overworld, elsewhere they only rise |
| Tridents: thrown, picked up, Impaling, Loyalty, Channeling, Riptide; saved with their chunk | done | public references (`entity/projectile/trident.rs`); damage, speed and sounds are the packs' |
| Potions and ominous bottles: drinking (32 ticks), the effects of all 47 potion data values, instant health and damage, Bad Omen, sounds, glass bottle | done | BDS item-use capture (`server/game/item_use/drink_tests.rs`); tipped arrows give theirs for an eighth of the time |
| Effect pulses (poison, wither, regeneration on the duration before the tick), poison as a hurt, invisibility sounds, effect packet order | done | BDS item-use capture |
| Goat horns (`horn_call<data>`, 140-tick cooldown, using flag) and the spyglass (using flag) | done | BDS item-use capture |
| Jukeboxes: music discs in and out, popup, actor data, drops, breaking a playing jukebox | done | BDS jukebox capture (`server/game/jukebox/tests.rs`); no redstone signal |
| Blocks used in place: campfires, composters, cauldrons (buckets, bottles, potions, dyes, washing), bells, note blocks, hives; lecterns, item frames, banners | done, with gaps | BDS utility capture for the first six (`server/game/utility/tests.rs`); lecterns and frames follow public reference; gaps per block in `docs/parity/blocks.toml` |
| Maps: started from empty and locator maps, drawn while held, saved with the world, sent to players who hold or see them, in item frames; copied, zoomed out, marked and (at the table) locked and named; explorer maps from chests | partial | The item an empty map becomes and `/give` follow BDS captures, block colours the native table; how BDS shades, sends and crafts them is not captured (`server/game/maps/`) |
| Elytra: a glide needs one with more than 1 durability left, wears it every 20 ticks, ends at 1 left | done | BDS elytra captures (`server/game/elytra/tests.rs`); the glide's movement is the client's |
| Experience from breaking ores, sculk blocks and the spawner (ranges, orb sizes, Silk Touch, harvesting tool, hoe for sculk) | done | BDS ore captures (`server/game/block_drops/experience_tests.rs`) |
| Player death from starvation or arrows | not done | entity lane (player death and respawn) |

The loopback test `tests/item_use_loopback.rs` eats an apple, mines stone
with an iron pickaxe and shoots a cow with a bow through a real client
(take the native lock to run it).

### Leads and name tags

A lead on a mob with `minecraft:leashable` ties it to the player; a click on a fence ties every mob the
player leads to the fence's leash knot, and sneaking and using a mob with `minecraft:leashable_to` ties them
to that mob. Past the soft distance the mob walks to its holder, past the hard distance the lead pulls it,
past the maximum it breaks and drops. Leads and knots are saved; a lead whose holder is in an unloaded chunk
waits for it (`src/entity/mob/leash/`, `src/entity/mob/ai/leash.rs`). A name tag renamed in an anvil names a
mob as its `minecraft:nameable` allows; the name is saved and the mob no longer despawns, as one named by
`/summon` (`src/entity/mob/interaction/naming.rs`). Every use of an item on a mob is refused past 6 blocks, 12
in creative (`within_reach` in `src/entity/mob/interaction/interact.rs`). The packets are replayed against a BDS 1.26.51 recording
(`src/entity/mob/tests/leads.rs`); unmeasured rules are listed under `mobs.leads` in
[docs/parity/systems.toml](../../docs/parity/systems.toml).

### NPCs

`/summon npc` or its spawn egg makes an NPC (`src/entity/mob/npc/`). An operator in creative names it and
gives it a look, a text and buttons in the client's own screen; dialogue files (`dialogue/*.json`) of the
world's behaviour packs hold scenes that `/dialogue` shows a player or puts on the NPC. A button's commands
run as the NPC at the level operators have, with `@initiator` for the player, and a client's answer counts
once and only for a dialogue it has open. The tests send the packets a hostile client would
(`src/server/game/privilege_tests/npc.rs`).

### What a player sees of others

Every player's locator bar has the other players on it (`src/server/game/locator.rs`), and a boss sends its
bar once a second to the players in its `hud_range` (`src/entity/mob/boss/bar.rs`). Both are replayed
against BDS 1.26.51 recordings.

### Player-versus-player

`entity/player_life/pvp.rs` is one player's melee hit on another, handled
with the world as it is when BDS applies it (with the attacker's next
input); `hurt.rs` is the victim's side. Evidence: three lockstep
`bds-sweep-client` players against BDS 1.26.51 (`sweep.py pvp`, 710 trials,
`entity/player_life/testdata/bds-1.26.51-pvp.json`), replayed by
`entity/player_life/tests/pvp.rs`; the copied oddities are the "PvP /" rows
of `docs/quirks/bds.md`.

| Behaviour | Status | Evidence |
|---|---|---|
| Checks: dead attacker, immune victim (creative, spectator), the `pvp` rule, held slot and item, claimed position within 6, reach 6.7 / 12 between positions | done | sweep; no facing or wall check (strict entity interactions off, as BDS's default) |
| Damage: weapon, Sharpness, Strength and Weakness, crit x 1.5 (falling, off the ground, no Blindness or Slow Falling), no difficulty scaling | done | sweep |
| Victim: armour with toughness, Protection, Resistance, then the hurt window (counted from the tick an attack is carried out in; an excess hit pushes and restarts it) | done | sweep |
| Knockback: half the victim's velocity kept, netherite resistance, the sprint and Knockback second push | done | sweep; the victim's velocity is the one its client reported (no server-side player simulation yet) |
| Feedback: `SetLastHurtBy`, crit and magic-crit `Animate`, the attack sound a tick later to all but the attacker | done | sweep |
| Order: an attack with its player's next input, after what was sent before it; players latest joiner first | done | race captures replayed by `server/game/packet_order_replay.rs` (decisions 0045, 0155) |
| Shields and totems of undying | partial | BDS shield and totem captures of `/damage` hits (`server/game/item_use/shield_totem_tests.rs`); a player's blocked hit is not measured; open points in the `minecraft:shield` and `minecraft:totem_of_undying` rows of `docs/parity/items.toml` |
| Mace smash | done | not measured above a jump's fall, which is a plain crit; numbers from the Minecraft Wiki |

### Sleeping

`entity/player_life/sleep.rs` is beds: the click checks, lying down, waking, where a sleeper
stands up, the night skip and a bed's respawn point. Evidence: five scripted `bds-sweep-client`
captures of BDS 1.26.51 (`tools/bds-sweep/scripts/sleeping*.txt`, distilled by
`tools/bds-sweep/sleeping_fixture.py` into `entity/player_life/testdata/bds-1.26.51-sleeping.json`),
replayed by `entity/player_life/sleep/tests.rs`; the copied oddities are the "Player / sleeping"
rows of `docs/quirks/bds.md`.

| Behaviour | Status | Evidence |
|---|---|---|
| Click answers: occupied, too far, the respawn point, day (with rain and lightning darkening the sky), monsters | done | 55 clicks |
| Lying down and waking: event, actor data, the stand-up search; waking when asked, at day and on damage | done | 17 stand-ups, 2 wakes by a command, actor data of the first sleep and wake |
| Waking by a teleport, a broken bed or leaving (the bed freed, the player saved standing); a stopping server wakes everyone before it saves, and a click frees a bed a crash left occupied | done | not measured on BDS |
| Lying down ends a sprint, sneak, swim or glide; the inputs from the bed still move the player's input tick on | done | not measured on BDS |
| Night skip: as many sleepers as needed with 100 ticks each, `playersSleepingPercentage`, the clock to the next sunrise, the weather kept with `doWeatherCycle` off and ended with it on | done | 7 nights with one and two players; not measured: the weather with `doWeatherCycle` on, how the sleepers needed round (up here), and adventure and spectator players (not counted here) |
| Respawn at a bed's point; `tile.bed.notValid` once the bed is gone, looked up after its column is loaded | done | death after a bed click |
| Respawn screen (`entity/player_life/respawn.rs`): searching at the death position, then one answer to the client's request (searching at the point's block or `(0, 32767, 0)`, ready-to-spawn) with the respawn, also with `doImmediateRespawn` | done | six deaths (`scripts/respawn.txt`, `testdata/bds-1.26.51-respawn.json`, `player_life/tests/respawn_screen.rs`); BDS's second search for a dead bed's point and its spread around the world spawn are not copied |
| A blocked respawn point moves the player up to the first free block, looked up after its column is loaded | done | one death, with two full stone blocks in a `/spawnpoint` point; slabs, liquids and bed points not measured |


## Plugin Isolation

Plugins are WebAssembly components implementing the `unastar-api` WIT world.
`#[unastar_api_macros::plugin]` registers a typed `unastar_api::Plugin`
implementation; build components with `--target wasm32-wasip2`.
Discovery compiles components at startup. Instantiation and `on-load` run during
the first game tick with a live world attached, so initialization host queries
cannot dereference an absent world.

Manifest `limits.max_memory` caps each linear memory at creation and growth;
`limits.fuel_per_tick` is a shared instruction budget for the plugin's event
batch each tick. Instantiation and `on-load` share a separate initialization
budget of the same size. Epoch interruption is an independent wall-clock guard.
Trapping plugin callbacks are logged, and cancellable callbacks fail closed.

## Persistence

The world database opens at `worlds/<server.level_name>/db` (LevelDB by default, or BlazeDB
with `world.blazedb_cache_chunks` cached columns). If it can't be opened, for
example because another instance holds it, startup fails rather than running
without chunk persistence. The same goes for the player database at
`<players.data_dir>/db` when `players.leveldb_enabled` is on: startup fails
rather than letting everyone join with first-join state.

Both providers use load-before-generate chunk requests. For Java-style terrain,
storage reads and generation run off the ECS tick thread; only a confirmed
storage miss generates terrain. A storage read error drops that chunk request
on both the asynchronous and the synchronous path: it never becomes a generated
replacement column and never panics the tick thread. It is logged as an error
naming the column's coordinates and dimension and saying the stored column is
kept on disk untouched; players see a gap there until it is repaired. A
stored subchunk, biome or block-entity record that doesn't decode fails the load
of its column the same way, in both providers, rather than loading as air.

Sub-chunks are saved as BDS 1.26.51 saves them, and those BDS saved load block for block.
Each sub-chunk storage says in the low bit of its header how its palette is
written: as block names and states in NBT (`{name, states, version}`, resolved
through `BlockRegistry::state_by_properties`), the form BDS writes and unastar
writes, or as runtime ids, the form unastar wrote before (still read; a column
saved that way is rewritten in BDS's form the next time it is saved). Reading
follows what BDS reads: the key places a
record whatever its Y byte, bytes after the last storage are skipped, and a
palette may list more entries than its bit width indexes. Damage that BDS would
paper over fails the column instead: an index past its palette or an unknown
NBT shape (`docs/quirks/bds.md`, "World / storage";
`tests/bds_subchunks.rs` against `tests/fixtures/bds_1_26_51_subchunks.json`,
written by `tools/bds-sweep/subchunk_fixture.py`). Blocks an older Bedrock version
wrote are read under their names of today (`unastar_data::block_upgrade`), also those
saved by data value or by number. A block nobody knows, of a newer game, is
`minecraft:unknown` while the server runs; its own name, states and version are saved
again as long as it stands.

A world keeps each chunk as the version that last saved it did. Of those from 1.0 on this
server reads what older versions keep elsewhere: the version under its key from before
1.16.100, one biome a column (before 1.18) and the actors in one record (before 1.18.30).
Saving the chunk moves all three to today's records. A chunk from before 1.0 fails its
column, so it is never generated over. As BDS does, loading an old chunk works out the arms
of fences and panes and the corners of stairs, which were not saved before 1.26.50
(`server::game::upgraded`), and names a head by its block actor. Loading alone writes nothing.

Sub-chunk records are saved as BDS writes them when a chunk unloads, byte for
byte: palette entries in the order edits added them, the smallest width that holds them, a
changed section's unused entries dropped only when that narrows the width, a
second storage once a section has held a waterlogged block, no record for a
section of air, and unchanged sections exactly as they were read
(`tests/bds_subchunks.rs` against BDS's records after the same edits,
`tests/fixtures/bds_1_26_51_subchunk_edits.json`; BDS reopened worlds unastar
edited and generated, `tools/bds-sweep/subchunk_roundtrip.py`), so BDS worlds can
be served in place. Biomes go to Data3D with
the "same as below" marker only above the last stored section: BDS stops loading a
chunk with the marker under a stored section. Its heights are relative to y -64 and
it has 24 sections in every dimension, where BDS uses the dimension's bottom and
height. The column's version is 41 where BDS writes 42, and none of the per-chunk records
BDS adds (`0x3f`, `0x40`, `0x41`) is written: BDS keeps every block of such a chunk,
raises the version and adds the records itself (`tools/bds-sweep/old_chunks.py`).
Loaded columns start clean, while generated or edited columns are saved by the
autosave, on unload and at shutdown. A chunk whose save before unload fails stays loaded, with
its edits and mobs. Its unload is retried with a per-chunk exponential backoff
(the grace period doubled per failure in a row, up to 64 times), and one
rate-limited summary, `N chunks held in memory awaiting save`, is logged when
the first chunk is held and then every 30 seconds while any stay held. It's a
warning, or an error from 64 held chunks.

While the server runs, an autosave pass (`src/server/autosave.rs`) starts every
`autosave.interval_seconds` (60 by default, 0 turns it off; both settings are
unastar's own, not BDS's). It writes the loaded chunks that changed, then the
ones with mobs, `autosave.saves_per_tick` (4) per tick. One last tick copies
every player together with up to 64 chunks in which something changed hands
meanwhile, over all dimensions, so an item that moved between a player and a chest is stored once.
That counts for blocks and containers, for mobs that gave or took an item or
died, and for things thrown, dropped or picked up. Until a pass has copied such
a chunk with the players, it doesn't unload.

A player who left within the last save interval is written with the next save,
not when it leaves. If the server crashes before that, the player loses
everything since the save before, like the players still online: up to
`autosave.interval_seconds` (60 seconds by default) plus the time the save takes.
Its record waits in memory until then, also for the player itself if it joins
again. When more than 256 wait, a pass starts at once. A chunk that
only changed by itself (plants, water, fire) unloads as before. Then follows the level
data. The writes run in the background, so slow storage delays the save and not
the game. Generated chunks nobody touched are written between the passes. A
crash or a kill loses what changed since the last pass; what a crash can still
tear apart is listed in [decision 0073](../../docs/decisions/0073-autosave-in-budgeted-passes.md). A write that fails stays in memory and
is retried on the next pass; each cause is logged once until a pass succeeds.
`/save hold` first writes what changed, `/save query` lists the files once that
is done, and nothing changes them until `/save resume`, not even LevelDB's own
background work, which is suspended meanwhile. Until then chunks with
changes or mobs don't unload, and generated chunks nobody touched unload
unsaved; players who leave wait in memory as well. A
warning every 5 minutes reminds of a hold, and it ends by itself, with an error
in the log, once 4096 chunks and players wait in memory to be written: a copy of the files
that is still running may then be damaged.

Shutdown (`/stop`, Ctrl+C; SIGTERM and SIGHUP on Unix, the latter unless the
server runs under `nohup`; Ctrl+Break, closing the console and system shutdown
on Windows) saves the chunks in which something changed hands, then every player
(those who just left included), the level data, the other chunks and last the generated chunks nobody touched, then
closes the world and player databases so queued writes reach
disk. Windows ends the process a few seconds after the console closes or the
system shuts down, and `docker stop` after 10 seconds: in a large world that
can cut off the last of these, which loses the least (decision 0073 says what),
so prefer `/stop`. If any player or chunk
save fails, or a database doesn't close cleanly, the process exits with an error
naming how many saves failed.

Player state is loaded through the configured player provider before StartGame
and restored before initial inventory, abilities, and attributes are sent.
The autosave and shutdown use the same snapshot, also for players who left: position/rotation, dimension,
gamemode, main inventory, armour, offhand, cursor, the stacks in an open
crafting grid or station (given back at the next join), held slot, health, hunger,
experience and air supply (BDS keeps it across a rejoin; the join packet still
says full air and the first update after it carries the saved value), and the
enchanting seed `StartGame` carries. Older
player records without inventory fields load with empty slots, and without an
air supply with full air. Missing records use first-join defaults. A record
that can't be read, parsed or validated (a transient read error included)
refuses the join with the disconnect message "Unable to load saved player
data. Contact the server operator.", logs the player's name, XUID and UUID,
and is left in storage untouched, so no save can overwrite it with first-join
state; the same happens when its items don't resolve. When `players.save_previous_position` is
enabled, saves also update the per-player TOML position used by spawn rules.
Spawn rules retain their ordering, and the player joins in the dimension of its
saved position; a position in a dimension the server does not run is skipped.

Level data is kept as BDS 1.26.51 keeps it (`src/storage/level/`,
`src/world/level_data.rs`): `worlds/<server.level_name>/level.dat` (clock, tick count,
game rules, world spawn, weather, difficulty, and every BDS setting unastar
does not use, written back as read) and the world database's `scoreboard`,
`mobevents`, `WorldClocks`, `tickingarea_<uuid>` and `structuretemplate_<name>`
records (BlazeDB keeps the records in a checked side file). It loads before
players join and saves in every autosave pass, where a record that did not change is not
written again, and at shutdown. Like BDS with
`server.properties`, the configured difficulty applies at every start. Players
keep their scores through leaving and restarts (their record's `unique_id`),
and saved mobs through unloading. An unreadable `level.dat`, `scoreboard`,
`mobevents` or `WorldClocks` stops the start and is left as it is; an
unreadable ticking area or structure record is skipped and kept. A world BDS
saved opens with its settings, and BDS opens one unastar saved
(`src/world/level_data/tests.rs` against
`tests/fixtures/bds_1_26_51_level_data.json`, from
`tools/bds-sweep/level_data.py`).


Dropped items, experience orbs, falling blocks and projectiles in flight or stuck are saved with their
chunk too (`src/entity/mob/persistence/loose.rs` lists the tags and which are unastar's own). Items,
orbs, arrows and pearls load from the records BDS 1.26.51 saves. Their time counts only while the
chunk is loaded. After a crash an item can be younger than it was: its age is not saved by every pass. Not saved: fishing hooks, and area effect clouds. A record that can't be read stays in
storage as it is, and at most 128 actors of a chunk come into the world per tick.

Mobs are saved as Bedrock actor records with their chunk (`src/entity/mob/persistence`); the zombie
classes' random spawn bonuses (a knockback resistance, and for about a third of them a raised follow
range) are saved the way BDS saves them (`RandomSpawnBonus` modifiers of
`minecraft:knockback_resistance` and `minecraft:follow_range`) and restored on load instead of being
rolled again.

Regression coverage: `cargo test -p unastar --test persistence` exercises both
world providers, stored-column preservation through asynchronous loading and
the save cycle, player disconnect/reconnect, corrupt player data, storage errors
on both load paths, and out-of-range block heights. Unload save failures, the
shutdown order and undecodable subchunks are covered by unit tests in
`entity/mob/persistence`, `server/game` and `storage/leveldb_world`;
`cargo test -p unastar --test bds_subchunks` loads BDS-saved sub-chunks of every
palette width, both layers and all three dimensions. On Windows,
set `VCPKG_ROOT=C:\Users\jvigu\vcpkg` before building the LevelDB dependency.

## Bedrock-style generator

The default build loads BDS packs at startup from a local directory or server ZIP.
After validation, it shares the bound rules, biomes and referenced templates across
seeds and releases the parser's block palette and feature documents.
For Java 1.21.11 terrain, set either or both Java paths **above** the first TOML table.

```toml
java_data_dir = "worldgen-inputs"
# java_server_jar = "server.jar"

[world.generator]
kind = "bedrock"
seed = 12345
bds_dir = "bedrock-server.zip"
```

Without explicit Java paths, the server reads `UNASTAR_JAVA_DATA_DIR` and
`UNASTAR_JAVA_SERVER_JAR`. The verified JAR takes precedence for registries.
The optional climate report in the data directory supplies 3D biomes. Without
it the runtime uses plains. The Overworld applies supported BDS surfaces, ores,
features and structure templates to this terrain. Without either Java input,
it logs that it uses standalone BDS terrain. Invalid configured inputs stop
startup. Keep the same terrain provider when reopening a world.

With no `bds_dir`, a default build reads `UNASTAR_BDS_DIR`. A build with
`bedrock-worldgen` uses its baked data unless `bds_dir` explicitly selects
runtime packs. Runtime packs cannot continue imported or legacy BDS terrain.
Standalone Nether and End saves that used Overworld terrain require the
original build.

### Ahead-of-time Bedrock generation

The following build compiles BDS 1.26.51 packs into the server.

```sh
UNASTAR_JAVA_DATA_DIR=/path/to/worldgen-inputs UNASTAR_BDS_DIR=/path/to/bds/server cargo build -p unastar --features bedrock-worldgen
```

`UNASTAR_BDS_DIR` names the BDS server directory (the one containing `bedrock_server`,
`definitions/` and `behavior_packs/vanilla*`); the build fails with a message naming the
variable when it is unset. The protocolgen submodule must be initialised for block ids.

Select the baked generator by omitting `bds_dir`:

```toml
[world.generator]
kind = "bedrock"
seed = 12345
```

A Bedrock-style world saved before 2026-12-25 keeps its chunks and the seed of its random, and new ones beside them differ in snow, icebergs, badlands
pillars, camps and two biomes (`sulfur_caves`, `dappled_forest`).

The Nether and the End are Bedrock-style too: BDS's own terrain, biomes, chorus and end cities block for block, its fortresses and
bastions where it has them, with their mobs. How bastions join their pieces, where caves and ore veins lie and the End's gateways
are not BDS's. `/locate structure` answers there as BDS did all 548 times it was asked.

Both editions use the same `Generator`/`ChunkPipeline` and bounded generation pool.
Native Java keeps active neighbours pinned and spills idle source chunks beyond
the pipeline capacity to a temporary LevelDB. Both editions keep evicted structure
placements in temporary files. Allow temporary disk space for the explored area
until the session ends. Bedrock replays cached decoration independently.
Bedrock's proto stage uses shared noise/aquifers/veins, maps quart biomes to native Bedrock IDs, applies BDS-data
surface builders and cave subsurface ranges, then runs compiled carver rules.
Decoration places data-driven structure sets before feature passes. Height
oracles use two bounded 128-entry single-flight caches of column heights.

The region adapter's non-air and solid query-height caches remain lazy for
unqueried columns. Below-top writes preserve known heights; occupied top
insertions update them directly, while removing a cached top requests a rescan.
An old/new differential smoke at seed 12345, chunk `(6,-4)`, preserved ordered
writes and encoded block/actor bytes across all 83 overworld biomes. It observed
1.44% fewer block reads across that decoration workload (54 biomes improved,
none increased); this is a work-count reduction, not a measured wall-time speedup.

The decorator also stores the world's two population-seed multipliers once,
sharing the same wrapping coordinate mix across geology, surfaces, carving,
structures and decoration. Each phase retains its original RNG seed and salts;
only repeated world-seed MT19937 setup is removed. Independent signed-boundary
stream fingerprints pass before and after, and old/new carver and decoration
bytes match across all 83 overworld biomes in each of two signed-seed worlds.
This preserves the existing model; it does not establish native BDS seeding parity.

Overworld and badlands surface scans reuse the occupied-height bound already
discovered by sea filling rather than traversing the same empty sky twice.
Badlands extend that bound when raising spires, so their new tops are dressed.
Column write bounds, non-overworld builders and cave ranges remain unchanged.
An old/new differential across all 89 biomes, two signed-seed chunks and 1,780
real-terrain and boundary column cases preserved complete blocks, ordered writes
and RNG continuation. The two changes observed 854,362 -> 562,221 block reads
(34.19% fewer in that surface-only workload, none increased), not a measured
whole-chunk speedup.

Geode scratch keeps vanilla's three-to-four distribution centres and the first
32 growth candidates inline; larger point counts or candidate clouds retain
growable storage. A 93-case old/new differential preserved complete block
volumes, ordered writes, read counts, return values and continued RNG draws,
including explicit dense-candidate heap spills, early aborts and height edges.
The 48-case vanilla-bounds bank needed no scoped heap allocations during feature
calls with preallocated worlds; spill cases reduced allocations without changing
output. This is allocation evidence, not a wall-time or native geometry/RNG claim.

Structure-set selection keeps up to 32 weighted candidates inline; the shipped
sets contain one or 18 entries. Larger custom sets retain growable storage with
the original allocation size. A 264-case comparison over both compiled sets,
three signed seeds, signed regions and flat/sloped terrain preserved every
selected piece descriptor, oracle-query count and continued RNG draw. Empty,
all-rejected and 32/33/64-entry cases exercise the inline/spill boundary without
changing selection or imposing a new size limit. This preserves the current
model; native structure-grid seeding and legacy placement remain unmeasured.

Jigsaw assembly keeps parent/child connector orderings and pool/fallback
candidates inline at 32 and 64 entries respectively; the compiled tables need
at most 27 and 49. A 354-case differential preserves every ordered piece,
surface/biome query count and 64 continued MT draws, including 90 authored
boundary cases with oversized connectors, 65-entry pools and fallback-triggered
spills. The 228 compiled-table starts produced this scoped heap traffic:

| Quantity | Vec scratch | Inline scratch |
|---|---:|---:|
| Allocations | 2,526 | 1,778 |
| Allocated bytes | 215,776 | 167,232 |

The 36 all-rejected cases retain identical allocation counts and bytes.
Larger custom tables remain growable without a new size limit; their allocator
capacity can differ. This proves allocation and output preservation, not
wall-time improvement or native structure placement/RNG parity.

Molang `query.noise` is a stateless intrinsic in `molang_noise`, not a world-seeded
Java noise instance. Its fixed permutation/hash gradients are evaluated at compile
time; sampling keeps the measured native float32 operation order. Authored BDS
controls cover seed independence and exact float patterns at signed/fractional/
large inputs. This does not establish the still-unmeasured feature/pass RNG
seeding or draw order.

Frozen-ocean warm-water patches use fixed native MT3456 octave fields plus the
shared MT2345 biome-info field. Their permutations/gradients are also compiled
tables, not per-world allocations. This matches every measured sea-level
water/ice column in the BDS fixture; iceberg geometry, snow placement and other
surface-noise fields are not thereby established.

`cargo run -p unastar --features bedrock-worldgen --example worldgen_parity_report -- --kind bedrock`
prints metrics against the BDS fixture. `worldgen_bench --kind bedrock` reports
the same single-threaded workload as the Java generator, including allocations.

Runtime pieces: `world` (block access trait and decoration context), `rng` (Bedrock's
MT19937), `scatter` (rule/scatter distributions), `features` (JSON feature type
algorithms), `builtin` (BDS built-in features registered under their identifiers),
`surface` (Bedrock surface builders), `adapter` and `decorate` (shared 3x3 region and driver with
per-chunk seeding). **BDS parity is not established**, including statistical
decoration parity. The codegen crate's [measurement ledger](../unastar_bedrock_codegen/README.md)
lists the unmeasured algorithms and required reference controls.

The shared `JavaGenerator` exposes `generate_noise_proto` and its callback-based
dense helper `generate_noise_with`: density, aquifers, ore veins and quart biomes
before edition-specific surface/carver passes. `sample_biome` samples an absolute block
position using the same seeded noise registry; `noise_heightmap` is a chunk-level
motion-blocking height oracle before surface/carvers. Callers cache oracle
results per placement run rather than regenerate a chunk for every queried column.

### Template liquid layers

Bedrock template placement carries both compiled layers through the shared
region journal and disk/network codecs. The placement regression exercises
wet, preserve, secondary-only and explicit-dry actions across a negative
chunk-coordinate boundary at both build-height edges; LevelDB and BlazeDB
close/reopen, network decoding and same-primary dry overwrites retain the
expected states. A controlled primary-only placement ablation fails that
regression by replacing required secondary water with air.
Secondary-only liquid participates in the region's occupied-height query while
the solid-height query remains primary-only. Layered writes below a known top
retain its cached height; removing that top triggers a downward rescan.

A separate local-install smoke independently decoded ten shipped sulfur-spring
templates: 29 source-water cells survived all four rotations at both height
edges (80 full-volume placements, 232 verified water placements), 160 real
provider reopens, 160 network roundtrips and 64 continued MT draws per case.
No pack assets are committed. This proves source-to-AOT placement/storage retention, not BDS
world-placement, feature RNG, jigsaw or terrain parity; no parity floors change.

### Offline aquatic observations

With BDS stopped, export primary-layer aquatic runs from an existing world:

```sh
cargo run -p unastar --all-features --example bds_worldgen_reference -- --aquatic <world-directory> <output.json> -4:-4:4:4
```

Ranges are inclusive chunk coordinates (`min_x:min_z:max_x:max_z`); multiple
ranges are accepted. The reader opens a private temporary copy, not the source
database. Missing chunks are reported rather than generated.

This mode records contiguous vertical runs of kelp, seagrass, sea pickles and
waterlilies across the full build height, with absolute coordinates, primary
support/cap names, explicit build-height boundary flags, root biome and chunk
finalization state. Separated runs remain separate; a run is not an inferred
plant or placement origin. The output declares its layer-0, block-name-only
scope: block states and secondary liquids are not retained. Other exporter
modes keep their existing formats.

Use world/control provenance before treating these observations as natural
generation. Raw level metadata alone does not establish the generator mode;
authored edits, ungenerated chunks and primary-only output cannot establish
feature RNG, anchoring, complete aquatic density or full-layer parity.

### Aquatic origin controls

`tools/bds-worldgen-controls/aquatic_controls.py` prepares authored kelp and
shortest-seagrass origin controls without launching BDS or copying vanilla packs:

```sh
python tools/bds-worldgen-controls/aquatic_controls.py prepare --out <outside-repo-directory> --repeats 2
```

The control uses the seed-12345 fixture's native water-covered biome-0 site and
contrasts floor water, mid-water, top water, first air, an air gap, the nested
seagrass-query height, solid/buried inputs and a dry floor. Each attempt resets
an authored stone/water column and saves
paired before/after volumes. Fills stay below the native command block limit.
Existing native marker measurements already establish that `query.heightmap`
includes liquids and returns first air; this tool measures the separate builtin
origin contract instead of changing that query speculatively.

Only after coordinating shared-runtime/build safety, use the separate `run`
mode with the same `--out` directory. It checks the sanctioned executable and
observed competing processes (including Go/Rust builds), uses one BDS thread
with bounded startup/console deadlines, and stops via the shared runtime helper.
It preserves the stopped world outside the repository. Export exact
saved names with `bds_structure_reference export --stopped --controls` before
interpreting results. Verify the authored panel/corner marker and require a
positive native floor-water placement before interpreting other origins;
command responses alone, no edits or clipped captures establish no anchoring,
RNG, density or natural-pass parity claim.


## Generated block entities

Java and Bedrock placement retain sparse actors in `Chunk`, through proto
generation, decoration overlays and chronological replay. Native Java
`WorldGenRegion` writes to actor blocks queue the exact uninstantiated ProtoChunk
`{id:"DUMMY",x,y,z}` marker, not constructor-default NBT. An existing live actor
survives property changes and replacement by another actor block; replacement
with a nonactor removes it. Later explicit feature/template NBT replaces the
pending marker. ProtoChunk live saves omit the later LevelChunk `keepPacked`
flag. Native marker writes outside build height are retained even though the
block state remains void air; ordinary Bedrock setters keep their bounded
placement and block-type-removal behavior.

Typed Java recipes and pending markers remain source-native until the explicit
one-way Bedrock adapter. Generation does not inverse-map state IDs or draw extra
random values for actor serialization. `NativePendingActorProbe.java` reproduces
the controlled pending/live transition fixture, actual source actor identities,
and all 889 pinned template actors saved through actual ProtoChunk APIs, using a
constructor-only server context without ticks/listeners. Fullstage sculk
witnesses additionally retain their original capture hash and complete states.
The focused fixtures include nondefault loot, subsequent loot mutation after
actor-block replacement, and explicit template overwrites; they do not establish
whole-world feature parity.

The final actor adapter is fallible and leaves its source unchanged on error.
It maps measured native actor types, not arbitrary source block names. Java-only
test actors and the native moving-piston null constructor are explicit errors,
not fabricated empty actors. The ignored all-template conformance consumer uses
both `UNASTAR_NATIVE_ACTOR_CAPTURE` (the original LevelChunk-boundary golden) and
`UNASTAR_NATIVE_PROTO_ACTOR_CAPTURE` (the probe's `.proto-template-actors.json`
output); both native captures remain unchanged.

The shared build-time actor compiler accepts observed native identities and
normalizes their Java aliases explicitly. A supported-block BDS 1.26.51 control
verified `CreakingHeart`, `CopperGolemStatue` and `Shelf`; in particular,
`minecraft:creaking_heart` must become `CreakingHeart`, not remain a namespaced
Java id. Unknown identities fail compilation rather than becoming another
actor kind. This identity conversion does not translate Java-only payload
semantics.

LevelDB stores concatenated fixed-little-endian roots under chunk key `0x31`.
BlazeDB writes format v4 with an explicit metadata length and still reads v1/v2
columns without actors. Flush and close drain queued writes before returning.
Its `index.dat` has a checksum; one that is empty, damaged or behind the data
file is completed from `chunks.dat` at the next start.
Subchunk network responses append the actors belonging to that section;
request-mode `LevelChunk` biome payloads remain unchanged.

Regression coverage includes rotated Java outpost chest/mansion spawner and
authored Bedrock chest/spawner placement through real provider close/reopen,
negative coordinates, section filtering, stale-data removal and old BlazeDB
versions. This is metadata retention, not a claim of implemented container
interaction, loot rolling, mob spawning or interpretation of Java-only fields.

## LevelDB after a full disk

`src/storage/leveldb.rs` holds the world's and the players' LevelDB. After a
failed write it closes and opens the database again before the next one, once the
disk has room for that. LevelDB by itself would go on writing where its next start
does not look, or refuse every write until a restart. Our changes to LevelDB are
listed in `deps/bleveldb-sys/leveldb/NEWS`, the one to its Rust wrapper in
`deps/bleveldb/README.md`.

## LevelDB / BDS SST interoperability

The vendored `bleveldb-sys` build invokes `cc` directly, not CMake. It explicitly
enables zlib, Snappy and the fork's legacy-zlib enum compatibility; otherwise
the linked libraries alone leave compressed SST reads compiled out. On Windows,
set `VCPKG_ROOT` to the installation containing the static-md triplet's `include`
and `lib` directories (`zs` and `snappy` remain statically linked). Unix builds
use system include paths; only Windows was exercised for this correction.

Readers accept raw-zlib id 4, legacy wrapped-zlib id 2 and Snappy id 1.
The world provider explicitly writes raw-zlib id 4 for compressible SST blocks,
with uncompressed id 0 when compression would not help, matching BDS's format.
`tests/leveldb_compression.rs` builds authored checksummed SST fixtures independently
of the native writer, reads all three codecs, and independently inflates/checksums
the provider's actual compacted tables. This catches failures hidden by successful
reads from an uncompressed write-ahead log. After changing native build flags,
use `cargo clean -p bleveldb-sys` before the acceptance run.
