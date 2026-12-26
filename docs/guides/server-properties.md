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
| `chat-restriction` | `server.chat_restriction` | `Dropped`: nobody's chat reaches anybody; `Disabled`: only operators chat. `/me` and `/tell` count as chat |
| `disable-player-interaction` | `server.disable_player_interaction` | told to clients; as on BDS, only they keep to it |
| `disable-custom-skins`, `disable-persona` | `server.disable_custom_skins`, `server.disable_persona` | told to clients |
| `server-port` | the port of `server.bind_address` | the address stays ours: `127.0.0.1`, only this machine. BDS listens on every address; for that set `bind_address = "0.0.0.0:19132"` in `unastar.toml` |
| `server-portv6` | the port of `server.bind_address_v6` | the address stays ours: `[::1]`. No effect with `transport=nethernet`, as on BDS |
| `enable-lan-visibility` | `server.lan_visibility` | see [below](#which-ports-are-open) |
| `transport` | `server.transport` | our default is `raknet`; **the file BDS ships has `nethernet`**: a server folder of BDS brings that along |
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

These have one value the server always acts by; another one is named in the log:
`content-log-file-enabled=false`, `content-log-console-output-enabled=true` (what is wrong with a pack is always
in the log), the three `server-authoritative-*-strict=false`,
`client-side-chunk-generation-enabled=false` (clients would draw the terrain of BDS around ours),
`allow-*-script-debugging=false`, `script-debugger-auto-attach=disabled`, `diagnostics-capture-auto-start=false`
and `convert-world-to-editor-project=false`.

The rest has no effect: `server-ip`, `server-udp-ports`,
`content-log-level`, `player-position-acceptance-threshold`, `player-movement-action-direction-threshold`,
`server-authoritative-block-breaking-pick-range-scalar`,
`server-build-radius-ratio`, and the settings of scripts, their debugger and watchdog, the profiler, diagnostics
and error reports. Plugins are WebAssembly here ([plugins](plugins.md)).

## Which ports are open

| `transport` | Ports | With `enable-lan-visibility`, unless only this machine reaches the address |
| --- | --- | --- |
| `raknet` | UDP: `bind_address`, and `bind_address_v6` for IPv6 | UDP 19132 (IPv4) and 19133 (IPv6), if the server's own ports are others |
| `nethernet` | TCP: `bind_address`. Then UDP at a free port for each player, on the same address | UDP 7551 |

`bind_address` has to open, or the server does not start. Each other port that cannot be opened (no IPv6 on the
machine, or another server has it) is a warning in the log, and the server runs
without it. It is one server at every port: one player limit, one player list, one ban and allow list, the same
login. Players may join at the ports for the local network too.

**Two servers on one machine:** a server whose own port is 19140 now also takes 19132, if other machines reach its
address. A second server whose own port is 19132 then does not start, or, if it started first, the first one runs
without the default port. Turn that off on every server but one: `lan_visibility = false` in `unastar.toml`, or
`enable-lan-visibility=false`. BDS has the same conflict.

`nethernet` is **not for the open internet** yet, and the log says so: no real client has been tried with it. At UDP
port 7551 only addresses on the machine's own networks are heard (with a `bind_address` of one interface, on that
one's), because the sender of a datagram can be forged. If a server loses its own port for good, it saves and stops;
want of file descriptors is waited out.

With `nethernet`, `bind_address = "0.0.0.0:…"` takes IPv6 players as well, on one socket as on BDS, unless
`bind_address_v6` is `""`. A firewall has to let the players' UDP through at any port: `server-udp-ports` has no
effect here. A sign-in is proven by the signature of the client's offer, or, for clients on the local network that
sent none, by the game's encryption. One address (an IPv6 /64) may have 16 HTTP connections, make 16 offers in
30 seconds at each of the two ports, and ask 120 times in 30 seconds at UDP port 7551; the addresses of an IPv6 /48
together three times that.

In a container whose proxy passes connections on (Docker's userland proxy), everybody comes from the proxy's address:
they are all neighbours at UDP port 7551, and share the limits of one address. Give the container the host's network,
or set `lan_visibility = false` and expect joins to be refused when many come at once.
