# BDS 1.26.71 join payloads

Packet payloads (without the packet ID header) that Bedrock Dedicated Server
1.26.71 (protocol 2259) sends during the join. The first two come before
`StartGame`; unastar sends them through `jolyne::WorldTemplate` in the same
order, and the client refuses to join ("Missing structure data from
server.") without `JigsawStructureData`. The other three come after it, in
the batch that ends with `AvailableCommands`; unastar sends them from
`server::game::join`.

| File | Packet | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| `jigsaw_structure_data.nbt` | `JigsawStructureData` (313): network NBT | 209535 | `61b1f6a0f292f9f618f72f91e971cedf959eb8c414f37ac80328fd09c8b78e61` |
| `voxel_shapes.bin` | `VoxelShapes` (337) | 23178 | `7cd81b39d20489d703c5ca0319ff8793a3b225e49a701edf504516a12fffc406` |
| `camera_presets.bin` | `CameraPresets` (198) | 337 | `5cea450cbd4b48de442512d6efa3889d85c538f24e101371528fa3ebc566d0df` |
| `camera_aim_assist_presets.bin` | `CameraAimAssistPresets` (320) | 1096 | `64a8b0b85a7b728848ba3747aa25b6933e6ea025110478f2116f1b228fb0b13a` |
| `trim_data.bin` | `TrimData` (302) | 1269 | `db0fdab6ea1618b6fd634b7865d9f5856ad7b04c8b1959cdac2ca0ac4cbd5bed` |

Source: the committed member join of 2026-12-26 (`crates/bds-extractor/captures/1.26.71/member/`: `definitions/00014`, `join/00015`,
`00044`, `00045`, `00049`) without the packet ID header. In 1.26.51 each of them was byte-identical in every recorded join, so they do
not depend on the player or session. Against 1.26.51 the jigsaws got an empty `on_placed` and the aim-assist presets changed; the other
three are the same bytes.

To refresh, take the same packets from a new `capture.py` member join and strip the varuint header; the `server::game::join_data` tests
compare them with the recording and re-encode them.
