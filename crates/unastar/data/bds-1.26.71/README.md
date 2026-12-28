# BDS 1.26.71 join payloads

Place optional packet bodies without the packet ID in `join/` under the configured
data directory. The loader also checks the root, `data/bds-1.26.71/` and
`bds-1.26.71/` in that order. Each body must decode exactly and fit in 4 MiB.

Without an override, the server builds network NBT from the four worldgen
families and derives armour trims from smithing recipes and item tags.
Empty packs still send all four lists before `StartGame`. Other missing
packets use empty lists or the server's camera and aim-assist preset names.

The independent 1.26.71 member recording has these payload hashes.

| File | Packet | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| `jigsaw_structure_data.nbt` | `JigsawStructureData` (313): network NBT | 209535 | `61b1f6a0f292f9f618f72f91e971cedf959eb8c414f37ac80328fd09c8b78e61` |
| `voxel_shapes.bin` | `VoxelShapes` (337) | 23178 | `7cd81b39d20489d703c5ca0319ff8793a3b225e49a701edf504516a12fffc406` |
| `camera_presets.bin` | `CameraPresets` (198) | 337 | `5cea450cbd4b48de442512d6efa3889d85c538f24e101371528fa3ebc566d0df` |
| `camera_aim_assist_presets.bin` | `CameraAimAssistPresets` (320) | 1096 | `64a8b0b85a7b728848ba3747aa25b6933e6ea025110478f2116f1b228fb0b13a` |
| `trim_data.bin` | `TrimData` (302) | 1269 | `db0fdab6ea1618b6fd634b7865d9f5856ad7b04c8b1959cdac2ca0ac4cbd5bed` |

The `server::game::join_data` tests load the recordings from
`crates/bds-extractor/captures/1.26.71/member/` and check byte-for-byte re-encoding.
