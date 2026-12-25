# Coming from BDS: `server.properties`

unastar's own settings are in `unastar.toml`. A `server.properties` of BDS 1.26.51 in the working directory is
read too, at every start, so an existing server folder works. The rules
(`crates/unastar/src/config/properties.rs`):

- A key that `unastar.toml` sets itself counts there. Everything else comes from `server.properties`, then
  from our defaults.
- The first start writes an `unastar.toml`. What `server.properties` sets stands in it as a comment; remove
  the `#` to take the setting over.
- A value a key cannot have stops the start, with the key and what it may be.
- The log names every value that is taken, keys with no effect and keys BDS does not have. It warns when
  `unastar.toml` overrules `online-mode`, `allow-list`, `allow-player-joining`, `allow-cheats`,
  `chat-restriction` or `default-player-permission-level`.

| `server.properties` | `unastar.toml` | Remarks |
|---|---|---|
| `server-name` | `server.motd` | |
| `gamemode` | `server.default_gamemode` | |
| `force-gamemode` | `server.force_gamemode` | everybody joins in `gamemode` |
| `difficulty` | `server.difficulty` | |
| `allow-cheats` | `server.allow_cheats` | our default is on, but **the file BDS ships has `false`**: a server folder of BDS brings that along. Off: operators keep only the commands BDS marks as no cheats (`/kick`, `/list`, …), and command blocks do nothing. The console always works. The settings screen is refused as well. `/changesetting` changes it until the next start |
| `max-players` | `server.max_players` | |
| `online-mode` | `server.online_mode` | while it is off every start warns, and names the file that turned it off |
| `allow-list` | `server.allow_list` | |
| `allow-player-joining` | `server.allow_player_joining` | off: nobody comes in |
| `chat-restriction` | `server.chat_restriction` | `Dropped`: nobody's chat reaches anybody, and nobody is told; `Disabled`: the same, and clients are told to offer no chat. Operators are not spared. `/me`, `/tell` and `/say` count as chat; the console may |
| `disable-player-interaction` | `server.disable_player_interaction` | told to clients; as on BDS, only they keep to it |
| `disable-custom-skins`, `disable-persona` | `server.disable_custom_skins`, `server.disable_persona` | told to clients |
| `server-port` | the port of `server.bind_address` | the address stays ours: `127.0.0.1`, only this machine. BDS listens on every address; for that set `bind_address = "0.0.0.0:19132"` in `unastar.toml` |
| `view-distance` | `server.max_chunk_radius` | from 5 |
| `tick-distance` | `server.tick_distance` | 4 to 12; our default is 6, BDS's is 4 |
| `player-idle-timeout` | `server.player_idle_timeout` | minutes; our default is 0 (never), BDS's file has 30 |
| `max-threads` | `world.generation_threads` | the most threads that make terrain; never more than without it. Other threads are not counted |
| `level-name` | `server.level_name` | the world is `worlds/<level-name>`; our default is `default` |
| `level-seed` | `world.generator.seed` | only for a new world; an existing one keeps the seed in its `level.dat`. Empty: every new world draws one |
| `default-player-permission-level` | `server.default_player_permission_level` | `operator` is not followed: newcomers are members |
| `texturepack-required` | `server.require_resource_packs` | see [packs](packs.md) |
| `compression-threshold` | `server.compression_threshold` | |
| `compression-algorithm` | `server.compression_algorithm` | |
| `block-network-ids-are-hashes` | `server.block_network_ids` | |
| `disable-client-vibrant-visuals` | `server.disable_client_vibrant_visuals` | |

These have one value the server always acts by; another one is named in the log: `transport=raknet`,
`content-log-file-enabled=false`, `content-log-console-output-enabled=true` (what is wrong with a pack is always
in the log), the three `server-authoritative-*-strict=false`,
`client-side-chunk-generation-enabled=false` (clients would draw the terrain of BDS around ours),
`allow-*-script-debugging=false`, `script-debugger-auto-attach=disabled`, `diagnostics-capture-auto-start=false`
and `convert-world-to-editor-project=false`.

The rest has no effect: `server-portv6`, `server-ip`, `server-udp-ports`, `enable-lan-visibility`,
`content-log-level`, `player-position-acceptance-threshold`, `player-movement-action-direction-threshold`,
`server-authoritative-block-breaking-pick-range-scalar`,
`server-build-radius-ratio`, and the settings of scripts, their debugger and watchdog, the profiler, diagnostics
and error reports. Plugins are WebAssembly here ([plugins](plugins.md)).
