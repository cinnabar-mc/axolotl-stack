# The packets we did not send: which BDS 1.26.51 uses, and when

*2026-12-25.* Forty rows of `docs/parity/protocol.toml` were missing. This note sorts them by evidence.

**Evidence.** Every packet of 303 client recordings of BDS 1.26.51 (2.87 million packets: the dimension, technical, village, recipe
and mob sessions; raw files stay on the measuring machine), the committed captures (`crates/bds-extractor/captures`), and Mojang's
published protocol notes. **Never seen is not proof**: where nothing but absence speaks, the row stays open and names what would
trigger the packet.

## BDS sends it in normal play

| Packet | Seen | When | Here |
|---|---|---|---|
| `UpdateBlockSynced` | 506 times in 22 recordings | A block becomes a falling block (message 1, just before its `AddActor`), a falling block lands (2). Beside other changes of the sub-chunk the same two fields are in `UpdateSubChunkBlocks` (54 and 69 entries); all 190,000 other entries name no actor | built |
| `SetPlayerInventoryOptions`, `SetPlayerFurnaceOptions` | 31 and 93, in 31 joins | Only to a player that played before, one for the inventory and one per kind of furnace. 272 first joins have none. The player's saved record holds the same choices | built |
| `TickingAreasLoadStatus` | 3 joins | Waiting, then done 2 ms later, to the first player after a start of a world with preloading areas | built |
| `ShowCredits` | 2 | Leaving the End | #219 |
| `OnScreenTextureAnimation` | 2 | With raid omen (36, after its `MobEffect`) and hero of the village (29, before its `MobEffect`); not with bad omen | built with the raids (`entity/mob/raid`) |

## No server does anything with it

| Packet | Why |
|---|---|
| `ServerSettingsRequest`, `ServerSettingsResponse` | Mojang's notes: "There is no handler for this packet, should be removed". Without one nothing asks for the response |
| `StructureTemplateDataResponse` | Mojang's notes: "completely disabled and does nothing" |

## Only for scripts, packs, experiments or online services

Not one is in the recordings; plain BDS with the vanilla packs has nothing that would send them.

| Packet | What would trigger it | Here |
|---|---|---|
| `ModalFormRequest`, `ModalFormResponse`, `ClientboundCloseForm` | forms of a script | built for plugins ([decision 0145](../decisions/0145-show-forms-as-the-clients-json-and-check-the-answers.md)) |
| `ScriptMessage` | a script or a client mod | plugins can send it; a client's is ignored |
| `ClientboundDataDrivenUI*` (show, close, reload), `ClientboundDataStore` | data-driven screens of a script | built for plugins (`plugin/manager/shown.rs`) |
| `PrimitiveShapes`, `ClientboundTextureShift`, `GraphicsOverrideParameter`, `ClientboundUpdateSoundData`, `PlayerUpdateEntityOverrides` | a script draws shapes, shifts textures, changes rendering, sounds or properties for one player | built for plugins, `ToastRequest` too |
| `AddVolumeEntity`, `RemoveVolumeEntity` | a pack with volumes | built for plugins |
| `FeatureRegistry` | probably a pack with features and generation on the client | no |
| `ServerboundPackSettingChange` | the player changes a pack's own setting | ignored |
| `CameraAimAssistActorPriority`, `ClientCameraAimAssist` | a camera preset with aim assist | ignored |
| `ServerPresenceInfo`, `SendPartyDestinationCookie` | a server with presence or party settings; which ones is not documented | plugins can send them |
| `AutomationClientConnect` | `/wsserver` or `/connect` with cheats and websockets on | ignored from a client |

## Open: what BDS does is not known

`SimpleEvent`, `UpdateClientOptions`, `ClientMovementPredictionSync`, `SubClientLogin` (a client sends them; ours ignores each, and a test
shows that nothing comes of it), `SetScoreboardIdentity`, `ChangeMobProperty`, `AwardAchievement`, `RecordStarted`. The scenarios
are in [verification-backlog.md](verification-backlog.md), session N1.

## What the same recordings say about packets we send already

- A landing falling block makes **no sound and no particles**, and its actor is removed exactly three ticks later (158 of 167 landings).
- A lava source that touches water hisses: `LevelEvent` 1004 at the block's middle, data 1908 to 3336, a thousand times the pitch.
  Lava that flows into a cell of the Nether hissed 178 times; what stood there is not in the recordings.
- `BlockEvent` 1 comes from chests, spawners and end gateways, never from a piston (375 piston sounds, no event).
- `SpawnParticleEffect` never came, a breeze's wind charges included.
- `Animate` with the source `interact` goes to a player whose trade screen opens.
- The join's `SetSpawnPosition` names the point `/spawnpoint` set, with no bed; without a point every coordinate is `i32::MIN`.
- No block change goes out twice: of 290,000 none was sent both alone and in a batch. The blocks come first in a tick, then items and other
  actors, then sounds, then block actors; ours follows that where many blocks change at once (`blocks/together.rs`).
- Collected experience is `LevelEvent` 1051 at the orb, ahead of the attributes; every fifth level sounds `levelup` with
  `min(level, 30) / 5 * 2^21 - 1` as its data.

## What split screen needs (`SubClientLogin`)

A second player of one console logs in over the first one's connection. Nothing below exists here:

1. **Sub-client ids.** The header of every game packet has a sender and a target sub-client (two bits each). `jolyne` keeps them when
   it reads and writes, but nothing above it looks at them: today a connection is one player.
2. **A login inside a session.** `SubClientLogin` carries a second signed identity. It needs the checks of the first login (signature, XUID,
   the account's lease of [decision 0113](../decisions/0113-lease-an-account-to-one-session.md), the skin limits), and a refusal that ends only the sub-client.
3. **Several players per session.** Sessions map to one entity in the join, the send queue, the budgets and the leave path; limits
   have to count per connection, or four sub-clients quadruple them.
4. **Shared chunks.** The players of a connection share a chunk cache, and what BDS sends once or per sub-client was never recorded.

First step: a recording of a real console, or a client of ours that logs in twice, against BDS. It touches the transport, authentication and
persistence at once, so it is a lane of its own: [the proposal](../../openspec/changes/split-screen/proposal.md).
