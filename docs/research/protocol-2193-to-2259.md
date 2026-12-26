# Protocol 2193 (1.26.51) against 2259 (1.26.70)

What changed on the wire and what we do with it. The packet and field lists come from the two canonical
manifests of protocolgen (`generated/1.26.51`, `generated/1.26.70`), compared field by field; reasons come from
Mojang's protocol notes at `772b0b69` (`developer_notes/`). The dedicated server 1.26.71.1 speaks 2259 as well.

**"To record"** marks a value of ours that no recording of the new server backs yet.

## Packets removed

| ID | Packet | What we do |
|---:|---|---|
| 166, 167 | `AddVolumeEntity`, `RemoveVolumeEntity` | Gone from the codec, and `add-volume` / `remove-volume` from the plugin contract: no client of this version understands them. |

## Packets added

| ID | Packet | From | What we do |
|---:|---|---|---|
| 353 | `ClientboundMatchmakingState` | server | Not sent: matchmaking of partnered servers. |
| 354 | `ServerboundStonecutterSetRecipe` | client | **Open.** Decoded, no effect: crafting still goes by the item stack request. |
| 355 | `ClientboundStonecutterSetRecipe` | server | **Open.** Not sent. |
| 356 | `ServerboundMatchmakingCancel` | client | Decoded, no effect. |
| 357 | `SetPassengerOfBlock` | server | **Open.** Not sent: sitting on blocks is not in unastar. |
| 358 | `ServerboundCursorItemDrag` | client | **Open.** Decoded, no effect. |
| 359, 360 | `ClientboundPlayAudioContent`, `ServerboundRegisterAudioContent` | both | **Open.** Signed audio content; not sent, no effect. |
| 361 | `Chat` | both | **Open.** Signed ("managed") chat. We announce none in `StartGame`; `Text` remains the chat. |
| 362, 363 | `ServerboundRequestOnlineMusicPlayback`, `ClientboundOnlineMusicPlaybackResponse` | both | **Open.** Not answered. |
| 364 | `PlayerToggleArmorVisibilityRequest` | client | **Open.** Decoded, no effect; it goes with one of the two new actor flags. |
| 365 | `ClientboundMusicPlaybackFailure` | server | **Open.** Not sent. |
| 366, 367 | `VirtualContainerOpen`, `VirtualContainerClose` | server, both | **Open.** Not sent: containers of scripts. |

## Fields changed

| Packet | Change | What we do |
|---|---|---|
| `NetworkSettings` | + SCTP recovery profile | `Default`, as BDS 1.26.71 sends it. |
| `ResourcePackStack` | "include editor packs" became the editor pack type | `None`, as BDS 1.26.71 sends it. |
| `StartGame` | + editor level migration version, + managed chat in the join info | `Legacy` and no managed chat in the (empty) join info, as BDS 1.26.71 sends them. |
| `AddPlayer`, `AddActor` | + block the actor sits on | Absent. |
| `PlayerList`, `PlayerSkin` | PlayFab ID moved from the skin to the list entry; image bytes keep their layout | Empty, as before: it is not the client's to claim. BDS 1.26.71 sends it empty to offline players; online ones are not recorded. |
| `LevelChunk` | + "is a client biome update" | `false`, as BDS 1.26.71 sends it. |
| `Text` | + queue flag on translated messages | `false`. **To record** for a disc's "now playing". |
| `Animate` | + hand | Main hand for our own; a player's swing is passed on with the hand it named. |
| `InventoryTransaction` | + hand on "use on actor" and "release" | Decoded; the main hand is used, as before. **Open:** the offhand. |
| `CommandOutput` | + raw message per line | Absent. |
| `CommandBlockUpdate` | + "last output is a raw message" | Read, not kept. |
| `Transfer` | + texts and buttons of the transfer screen | Absent. |
| `PlaySound` | + start delay, + actor it is attached to | Absent. |
| `ClientboundUpdateSoundData` | seven copies of the change became one, with its type | One. |
| `ClientboundDataStore`, `ServerboundDataStore` | store / property / path and nested values became named variables with a number, truth or text and one count | The plugin contract follows: `data-change` sets or removes a variable. |
| `StructureBlockUpdate` | the name and its filtered copy became one record; + keep structure void | Name used as before. **Open:** the flag. |
| `StructureTemplateDataResponse` | the structure is optional | Present when there is one. |
| `DimensionData` | + cloud height, + render clouds | Only sent for custom dimensions, which we have none of. |
| `ItemStackRequest`, `PlayerAuthInput` | action 18 is "craft at the disc press"; "not implemented" and "results" moved to 19 and 20 | Follows from the codec. The disc press is **open**. |
| `PlayerAction`, `PlayerAuthInput` | action 38 and input 65 became "swap offhand" | **Open.** No effect. |
| `ClientMovementPredictionSync` | actor flags: 133 bits (131) | The two new ones are appended: 132 is `ARMOR_HIDDEN` (measured: worn armor is not drawn); 131 has no known name or meaning: Mojang's notes tell of the other alone, and BDS 1.26.71 never set it while recorded. No other flag was seen to move ([measurements](changes-bds-1.26.71.md#actor-flags-two-are-appended-none-moved)). |
| `CameraPresets`, `EditorNetwork`, `EducationSettings`, `ServerboundDiagnostics`, `PlayerVideoCapture`, `ClientboundAttributeLayerSync`, `LegacyTelemetryEvent` | layout | Not sent by us, or only decoded. |
| Enums | + disconnect reasons 150–159, + container names 67–71 (disc press, virtual), + the mob frostbite (199579) and the ice ball (4194460), + a persona piece type (28; "unsupported" is 29 now) | In the codec. The mob and the item are v70-data's. |

## Content that changed without a layout

From Mojang's notes, none of it recorded yet: `LevelEventGeneric` 1900 and 1901 may carry `serverHandle`; the command version of
`CommandRequest` went up; blend version of worlds went up; fences, panes, bars, stairs, wires, chorus plants, fire, redstone
dust, scaffolding and repeaters have more block states, so their network hashes differ.

## Reading older recordings

`crates/valentine/recordings` (`bedrock-recordings`) rewrites a packet recorded in 2193 to its 2259 layout, for tests
and build scripts. The recordings themselves are unchanged.
