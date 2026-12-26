//! Layouts of the packets whose fields differ between protocol 2193 and 2259, in the
//! notation of [`crate`]. Written from the canonical manifests of both versions.

/// Packets [`crate::upgrade`] rewrites: ID and layout.
pub(crate) const REWRITTEN: &[(u32, &str)] = &[
    // ResourcePackStackPacket
    (7, "1 a(s s s) s A(s 1) 1 1"),
    // TextPacket
    (9, "1 u(0: 1 s | 1: 1 s s | 2: 1 s a(s) +00) s s o(s)"),
    // StartGamePacket
    (
        11,
        "v v v 4 4 4 4 4 8 2 s v v v 1 v v v v 1 v 1 1 +00 v v 1 s 4 4 1 1 1 v v 1 1 a(s 1 \
         u(0:  | 1: 1 | 2: 4 | 3: 4)) A(s 1) 1 1 1 1 4 1 1 1 1 1 1 1 1 1 1 s 4 4 1 s s o(1) 1 \
         1 v 1 s s s 1 v 1 8 v a(s n) s 1 s n 8 16 1 1 1 o(o(16 s o(16) o(s) s o(16) o(s) \
         o(s)) o(s s) o(o(s)) +00) s s s s",
    ),
    // AddPlayerPacket
    (
        12,
        "16 s v s 4 4 4 4 4 4 4 4 4 2 2 v o(v) v s v a(v u(0: 1 1 | 1: 1 2 | 2: 1 v | 3: 1 4 \
         | 4: 1 s | 5: 1 n | 6: 1 v v v | 7: 1 v | 8: 1 4 4 4)) a(v v) a(v 4) 8 1 1 a(2 4 4 4 \
         4 4) a(v v 1 1 1 4) +00 s 4",
    ),
    // AddActorPacket
    (
        13,
        "v v s 4 4 4 4 4 4 4 4 4 4 a(s 4 4 4) a(v u(0: 1 1 | 1: 1 2 | 2: 1 v | 3: 1 4 | 4: 1 \
         s | 5: 1 n | 6: 1 v v v | 7: 1 v | 8: 1 4 4 4)) a(v v) a(v 4) a(v v 1 1 1 4) +00",
    ),
    // InventoryTransactionPacket
    (
        30,
        "v o(a(1 a(1))) u(0: a(v o(1) o(v) v 2 2 v o(v) v s 2 2 v o(v) v s) | 1: a(v o(1) \
         o(v) v 2 2 v o(v) v s 2 2 v o(v) v s) | 2: a(v o(1) o(v) v 2 2 v o(v) v s 2 2 v o(v) \
         v s) v 1 v v v 1 v 1 2 2 v o(v) v s 4 4 4 4 4 4 v 1 1 | 3: a(v o(1) o(v) v 2 2 v \
         o(v) v s 2 2 v o(v) v s) v v v +00 2 2 v o(v) v s 4 4 4 4 4 4 | 4: a(v o(1) o(v) v 2 \
         2 v o(v) v s 2 2 v o(v) v s) v v 2 2 v o(v) v s 4 4 4 +00)",
    ),
    // AnimatePacket
    (44, "1 v 4 o(s) +00"),
    // LevelChunkPacket
    (58, "v v v v o(v) 1 a(8) s +00"),
    // PlayerListPacket
    (
        63,
        "a(u(0: 1 16 | 1: 1 16 v s s ^ s 4 s -s s 4 4 s a(4 4 s v 4 v) 4 4 s s s s s s 1 4 \
         a(s 4 16 1 s) a(s 4 4 4 4) 1 1 1 1 1 s s 1 1 1 4))",
    ),
    // LegacyTelemetryEventPacket
    (
        65,
        "v v 1 u(0: 1 | 1: v 1 v v 1 | 2: v | 3: v v | 4: v v v v v s | 5: v z z | 6: v v v 1 \
         | 7: v v v | 8: v v s s | 9: v v 1 | 10: 1 z | 11: 1 z | 12: z | 13: s | 14: v v 1 | \
         15: v | 16: v 1 | 17: v | 18: s | 19: s v | 20: 2 4 4 4 | 21: )",
    ),
    // CommandBlockUpdatePacket
    (78, "u(0: v | 1: v v v v 1 1) s s s s 1 4 1 +00"),
    // CommandOutputPacket
    (79, "s 16 s 8 s 4 a(s 1 a(s) +00) o(s)"),
    // TransferPacket
    (85, "s 2 1 o(16 s o(16) o(s) s o(16) o(s) o(s)) +00"),
    // PlaySoundPacket
    (86, "s v v v 4 4 v 1 o(8) o(4) +00 +00"),
    // PlayerSkinPacket
    (
        93,
        "16 s -s s 4 4 s a(4 4 s v 4 v) 4 4 s s s s s s 1 4 a(s 4 16 1 s) a(s 4 4 4 4) 1 1 1 \
         1 1 s s s s",
    ),
    // NetworkSettingsPacket
    (143, "2 2 1 1 4 +00"),
    // DimensionDataPacket
    (180, "a(s v v v v 16 s +00 +00)"),
    // PlayerAuthInputPacket
    (
        144,
        "4 4 4 4 4 4 4 4 a(v) v v v 4 4 v 4 4 4 o(v o(a(1 a(1))) a(v o(1) o(v) v 2 2 v o(v) v \
         s 2 2 v o(v) v s) v 1 v v v 1 v 1 2 2 v o(v) v s 4 4 4 4 4 4 v 1 1) o(v a(u(0: 1 1 1 \
         o(4) 1 4 1 o(4) 1 4 | 1: 1 1 1 o(4) 1 4 1 o(4) 1 4 | 2: 1 1 o(4) 1 4 1 o(4) 1 4 | 3: \
         1 1 1 o(4) 1 4 1 | 4: 1 1 1 o(4) 1 4 | 5: 1 1 1 o(4) 1 4 | 6: 1 1 | 7: 1 | 8: 1 v v \
         | 9: 1 v v 4 | 10: 1 v 1 | 11: 1 v 1 a(u(0: 1 | 1: 1 s v | 2: 1 s 2 | 3: 1 s) 2) | \
         12: 1 v 1 | 13: 1 v 4 | 14: 1 4 1 v | 15: 1 s 1 | 16>17: =18>19 | 17>18: =19>20 \
         a(u(0: 1 | 1: 1 s v | 2: 1 s 2 | 3: 1 s) 2 v s) 1)) a(s) 4) o(a(v v v v v)) o(4 4) \
         o(v) 4 4 4 4 4 4 4",
    ),
    // ItemStackRequestPacket
    (
        147,
        "a(v a(u(0: 1 1 1 o(4) 1 4 1 o(4) 1 4 | 1: 1 1 1 o(4) 1 4 1 o(4) 1 4 | 2: 1 1 o(4) 1 \
         4 1 o(4) 1 4 | 3: 1 1 1 o(4) 1 4 1 | 4: 1 1 1 o(4) 1 4 | 5: 1 1 1 o(4) 1 4 | 6: 1 1 \
         | 7: 1 | 8: 1 v v | 9: 1 v v 4 | 10: 1 v 1 | 11: 1 v 1 a(u(0: 1 | 1: 1 s v | 2: 1 s \
         2 | 3: 1 s) 2) | 12: 1 v 1 | 13: 1 v 4 | 14: 1 4 1 v | 15: 1 s 1 | 16>17: =18>19 | \
         17>18: =19>20 a(u(0: 1 | 1: 1 s v | 2: 1 s 2 | 3: 1 s) 2 v s) 1)) a(s) 4)",
    ),
];

/// Packets that differ as well but that no recording needs so far.
pub(crate) const UNSUPPORTED: &[(u32, &str)] = &[
    (90, "StructureBlockUpdatePacket"),
    (133, "StructureTemplateDataResponsePacket"),
    (137, "EducationSettingsPacket"),
    (166, "AddVolumeEntityPacket"),
    (167, "RemoveVolumeEntityPacket"),
    (190, "EditorNetworkPacket"),
    (198, "CameraPresetsPacket"),
    (315, "ServerboundDiagnosticsPacket"),
    (322, "ClientMovementPredictionSyncPacket"),
    (324, "PlayerVideoCapturePacket"),
    (330, "ClientboundDataStorePacket"),
    (332, "ServerboundDataStorePacket"),
    (345, "ClientboundAttributeLayerSyncPacket"),
    (348, "ClientboundUpdateSoundDataPacket"),
];
