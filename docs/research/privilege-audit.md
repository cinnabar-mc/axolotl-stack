# Who can get rights on an unastar server, and what stops everybody else

Audit of 2026-12-24 for [decision 0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md), point 2:
every way a player could become an operator, run a command it may not run, act as somebody else, or keep rights it lost. The
rule is the requirement "No client input raises permissions" in
[server-authority](../../openspec/specs/server-authority/spec.md); the choices are in
[decision 0112](../decisions/0112-give-operator-rights-to-proven-accounts-only.md). Lines are those of the commit that added
this file; the names next to them stay true for longer.

How it was made: every place that inserts the operator marker, builds a command source, runs a command line or reads an
identity was followed back to what a client can influence, and every packet the router handles was read. Nothing was tried on
BDS for it; what BDS does in the cases below is open unless a quirk row says so.

`T:` tests are in [game/privilege_tests.rs](../../crates/unastar/src/server/game/privilege_tests.rs) unless another file is named.

## The model in five sentences

- A right is a level (visitor, member, operator) or a custom set of abilities; the operator marker is what commands look at.
- A level belongs to an XUID the login proved, in `permissions.json` or `server.operators`. Nothing else carries over a session.
- Only the console makes an operator: `/op` and `/permission set` have level `admin`, operators run `gamedirectors`.
- A command source holds the rights of one player or of the console. `/execute as` changes who acts, never whose rights they are.
- Rights are read when a command runs, not when it was sent.

## 1. Who is an operator

| Way in | What checks it | Where | Test |
|---|---|---|---|
| Choose the operator's name | names match nothing; a name can only make its player a visitor | [op.rs:97](../../crates/unastar/src/command/exec/op.rs#L97) | `configured_operators_are_granted_on_join_by_proven_xuid` [game/mod.rs:2276](../../crates/unastar/src/server/game/mod.rs#L2276) |
| Choose the operator's XUID on a server without `online_mode` | `xuid()` is `None` until a provider signed the token and the client proved its key | [types.rs:244](../../crates/jolyne/src/auth/types.rs#L244) | `a_claimed_identity_gives_no_operator_rights` [identity_loopback.rs:47](../../crates/unastar/tests/identity_loopback.rs#L47) |
| Unsigned, self-signed, expired or foreign token with `online_mode` | provider keys come from the provider, never from the token; issuer, audience and expiry are required | [openid.rs:177](../../crates/jolyne/src/auth/openid.rs#L177) | `self_signed_header_key_is_not_online_trust` [auth/security_tests.rs:149](../../crates/jolyne/src/auth/security_tests.rs#L149), `trusted_signatures_do_not_override_claim_validation` [auth/security_tests.rs:187](../../crates/jolyne/src/auth/security_tests.rs#L187) |
| Legacy certificate chain (`allow_legacy_auth`) | refused with `online_mode`; without it the identity is unproven | [auth/mod.rs:138](../../crates/jolyne/src/auth/mod.rs#L138) | `legacy_self_signed_chain_is_offline_only` [auth/security_tests.rs:330](../../crates/jolyne/src/auth/security_tests.rs#L330) |
| Replay somebody's recorded login | the XUID counts only after the encryption handshake proves the token's key; `online_mode` without encryption is refused | [server.rs:357](../../crates/jolyne/src/proto/server.rs#L357) | `online_identity_is_authenticated_only_after_the_encryption_handshake` [proto/tests.rs:1340](../../crates/jolyne/src/proto/tests.rs#L1340) |
| A name in `server.operators` that somebody else has or takes | the config refuses every entry that is not an XUID | [config/mod.rs:128](../../crates/unastar/src/config/mod.rs#L128) | `operators_that_are_not_xuids_are_refused` [config/tests.rs:67](../../crates/unastar/src/config/tests.rs#L67) |
| Take the name of a player who was opped and renamed itself | the level follows the XUID | [op.rs:97](../../crates/unastar/src/command/exec/op.rs#L97) | `changes_apply_to_players_who_rejoin` [op.rs:553](../../crates/unastar/src/command/exec/op.rs#L553) |
| Join under the name of a player the console opped, after it left | without an XUID operator rights are not remembered | [op.rs:112](../../crates/unastar/src/command/exec/op.rs#L112) | `changes_apply_to_players_who_rejoin` [op.rs:553](../../crates/unastar/src/command/exec/op.rs#L553) |
| Be online under the same name when the console types `/op <name>` | a name several players have is refused | [op.rs:138](../../crates/unastar/src/command/exec/op.rs#L138) | `a_name_two_players_have_makes_no_operator` [op.rs:601](../../crates/unastar/src/command/exec/op.rs#L601) |
| Keep a second session of the account when the first is demoted | a level reaches every session of the XUID | [op.rs:225](../../crates/unastar/src/command/exec/op.rs#L225) | `a_level_reaches_every_session_of_the_account` [op.rs:580](../../crates/unastar/src/command/exec/op.rs#L580) |
| Join as a split-screen guest of an operator | `SubClientLogin` is not handled: there are no guests, and a packet has the rights of its connection | [packets.rs:301](../../crates/unastar/src/server/game/packets.rs#L301) | T: `packets_that_claim_rights_change_nothing` |
| Bring rights in a saved player record | the record holds no level | [game/mod.rs:1369](../../crates/unastar/src/server/game/mod.rs#L1369) | T: `a_joining_player_has_its_level_before_its_first_packet` |

## 2. Packets

Every packet a client can send that reaches the game, and what it needs beyond being online. Packets not listed end in the
router's last arm and change nothing ([packets.rs:301](../../crates/unastar/src/server/game/packets.rs#L301)).

| Packet | Needs | Where |
|---|---|---|
| `CommandRequest` | the level of the command, for the session it came from; its origin, player id and version are only echoed; `is_internal` is ignored | [commands.rs:184](../../crates/unastar/src/server/game/commands.rs#L184), [command/mod.rs:147](../../crates/unastar/src/command/mod.rs#L147) |
| `RequestPermissions` | operator level; another account; visitor, member or custom without operator abilities | [permissions.rs:262](../../crates/unastar/src/server/game/client_packets/permissions.rs#L262) |
| `RequestAbility` | flying only, in a mode that flies | [permissions.rs:290](../../crates/unastar/src/server/game/client_packets/permissions.rs#L290) |
| `SetDifficulty`, `SetPlayerGameType` (own mode) | the operator-commands ability, like `/difficulty` and `/gamemode` | [settings.rs:23](../../crates/unastar/src/server/game/client_packets/settings.rs#L23) |
| `Text` | nothing; the server's name for the sender, never a command | [commands.rs:245](../../crates/unastar/src/server/game/commands.rs#L245) |
| `PlayerAuthInput`, `PlayerAction`, `MobEquipment`, `Interact`, `Respawn`, `Animate`, `ActorEvent` | what the action needs (abilities, reach, game mode); none touches a level | [packets.rs:141](../../crates/unastar/src/server/game/packets.rs#L141) |
| `InventoryTransaction`, `ItemStackRequest`, `ContainerClose`, `BlockPickRequest`, `ActorPickRequest` | build, mine, container and attack abilities; items come from the server's own stacks and creative list | [packets.rs:188](../../crates/unastar/src/server/game/packets.rs#L188) |
| `BlockActorData` | the sender's own open sign editor; only its two texts are read | [signs.rs:356](../../crates/unastar/src/server/game/signs.rs#L356) |
| `BookEdit`, `LecternUpdate` | the book in the sender's inventory; the doors-and-switches ability | [packets.rs:273](../../crates/unastar/src/server/game/packets.rs#L273) |
| `PlayerSkin`, `Emote`, `EmoteList` | the skin check; the sender's own ids | [packets.rs:248](../../crates/unastar/src/server/game/packets.rs#L248) |
| `RequestChunkRadius`, `SubChunkRequest`, `ClientCacheBlobStatus`, `SetLocalPlayerAsInitialized`, `ServerboundDataDrivenScreenClosed` | nothing; no rights involved | [packets.rs:107](../../crates/unastar/src/server/game/packets.rs#L107) |

| Way in | What checks it | Test |
|---|---|---|
| Ask for operator, custom with the operator bit, for oneself, the operator, nobody or id -1 | `permissions_requested` | T: `no_permission_request_of_a_player_changes_anybody` |
| Get operator from an operator's client | no packet gives an operator ability; `/op` is the console's | T: `an_operators_client_makes_no_operator` |
| Send what only a server sends (`UpdateAbilities`, `UpdateAdventureSettings`, `GameRulesChanged`, `UpdatePlayerGameType`), or a command in another packet (`NpcRequest`, `ScriptMessage`; `SettingsCommand`, `CommandBlockUpdate`, `StructureBlockUpdate`: section 3a) | not handled, or refused | T: `packets_that_claim_rights_change_nothing` |
| Claim to be the console, a command block or another player in a command's origin | the source is the session's player | T: `a_command_request_runs_with_its_senders_rights` |
| Any overload or alias of any command above `any` | one check before every executor | T: `players_run_no_overload_above_their_level` |

## 3. Things that run commands for somebody

| Way in | What checks it | Where | Test |
|---|---|---|---|
| `/execute as <operator or anybody> run …` | the context keeps the caller's rights; the command is checked again | [execute.rs:351](../../crates/unastar/src/command/exec/execute.rs#L351) | T: `operators_borrow_no_rights_above_their_own` |
| `/function` with console commands in the file | each line runs with the caller's rights | [function.rs:141](../../crates/unastar/src/command/exec/function.rs#L141) | T: `operators_borrow_no_rights_above_their_own` |
| `/schedule` a function, then leave, be demoted, or let the actor that ran it vanish | the rights its player has left, never the console's | [context.rs:124](../../crates/unastar/src/command/context.rs#L124), [function.rs:518](../../crates/unastar/src/command/exec/function.rs#L518) | T: `a_scheduled_function_keeps_no_rights_its_operator_lost` |
| Functions that run every tick, entity events with commands, minecarts with a command block, NPC buttons | none of them runs commands yet: see "When one of these is built" | [packets.rs:301](../../crates/unastar/src/server/game/packets.rs#L301) | T: `packets_that_claim_rights_change_nothing` |
| Take a command block with a stored command from the creative inventory | the list has none, and a client names an entry, not a stack | [packets.rs:167](../../crates/unastar/src/server/game/packets.rs#L167) | T: `the_creative_inventory_has_nothing_that_runs_commands` |
| `/op @a` | the console only; there it is the administrator's word | [op.rs:177](../../crates/unastar/src/command/exec/op.rs#L177) | `operators_cannot_op_like_bds` [op.rs:472](../../crates/unastar/src/command/exec/op.rs#L472) |
| Plugins | the plugin interface has no call that runs a command or changes a level | [host.wit](../../crates/unastar-api/wit/host.wit), [types.wit](../../crates/unastar-api/wit/types.wit) | none: there is nothing to call |
| Console text | only stdin, or the program that runs the server, feeds it | [commands.rs:85](../../crates/unastar/src/server/game/commands.rs#L85) | `console_lines_run_with_server_permission` [commands.rs:485](../../crates/unastar/src/server/game/commands.rs#L485) |
| Command lines in chat | chat never reaches the command parser | [commands.rs:245](../../crates/unastar/src/server/game/commands.rs#L245) | T: `chat_is_never_a_command` |
| A player name that reads like a selector or ends an argument | the server builds no command line from a name; quoted, it is a name | [parser.rs:761](../../crates/unastar/src/command/parser.rs#L761) | `a_players_name_is_never_command_text` [op.rs:620](../../crates/unastar/src/command/exec/op.rs#L620) |
| Signs, books and item names with commands | they are stored and shown as text | [signs.rs:356](../../crates/unastar/src/server/game/signs.rs#L356) | none of its own: nothing reads them as commands |

## 3a. Operator blocks

Command blocks and structure blocks ([game/operator_blocks](../../crates/unastar/src/server/game/operator_blocks/mod.rs),
[decision 0124](../decisions/0124-give-stored-commands-a-level-of-their-own.md)). `H:` tests are in
[operator_blocks/tests/hostile.rs](../../crates/unastar/src/server/game/operator_blocks/tests/hostile.rs), `S:` tests in `tests/structures.rs`
beside it.

| Way in | What checks it | Test |
|---|---|---|
| Write a command (`CommandBlockUpdate`) as a member, a custom player with operator commands, an operator in survival or adventure, a kicked or dead one | `may_use`, when the packet is handled | H: `outsiders_write_no_command` |
| Name a block out of reach, another block or an actor, a mode that does not exist, a negative delay, text no save can hold | `target`, then each field | H: `an_edit_names_a_command_block_in_reach_and_keeps_its_bounds`, `each_packet_edits_its_own_block` |
| Repeat edits to flood viewers and the save | the relay budget, by size | H: `edits_have_a_rate` |
| Edit, save or load with a structure block (`StructureBlockUpdate`) | the same checks; sizes, offsets, numbers and names are bounded | S: `bad_edits_are_refused`, `a_doctored_block_is_held_to_the_bounds` |
| Read a structure (`StructureTemplateDataRequest`) | nobody is answered | S: `a_structures_contents_are_not_sent` |
| Have a block run `/op`, `/permission`, `/stop` or any command above `gamedirectors`, alone, through `/execute as`, a function or `/schedule` | `runner::run_stored` lowers every source to `gamedirectors` and calls `CommandSource::resumed` | H: `stored_commands_have_no_console_rights`, `a_command_block_makes_no_operator` |
| Place a block whose item carries a command, or place one at all without the right to | the placed block starts blank; `may_place`, at the click and again when it is committed | H: `an_item_never_carries_a_command` |
| Pick a block "with its data" | the picked item has none | H: `a_picked_block_leaves_its_command_behind` |
| `/structure load`, `/clone`, `/setblock`, `/fill`, `/give` as a member | their level, `gamedirectors` | H: `members_reach_no_command_that_copies_blocks` |
| Keep the editor open while the rights go | the window closes, and an edit is checked again | H: `an_open_editor_gives_no_rights` |
| Stall the server with a chain that bites its tail, or a long one | a block is reached once a tick; all chains of a tick share `maxCommandChainLength` steps | `a_chain_that_bites_its_tail_ends`, `a_chain_stops_at_the_rule` in `operator_blocks/tests.rs` |
| Change a rule or the default game mode from the settings screen (`SettingsCommand`, `SetDefaultGameType`) | a typed command's rights and length; the operator-commands ability | `a_settings_command_has_its_senders_rights`, `only_an_operator_changes_the_default_game_mode` in [settings.rs](../../crates/unastar/src/server/game/client_packets/settings.rs) |

Open: the block actor, command included, is sent to every player who sees the block, as other block actors are. It gives no right,
but a modified client can read it.

## 4. Moments

| Way in | What checks it | Where | Test |
|---|---|---|---|
| Send a command in the tick of the join | the level is set while the player is spawned, before its session can be routed | [game/mod.rs:1526](../../crates/unastar/src/server/game/mod.rs#L1526) | T: `a_joining_player_has_its_level_before_its_first_packet` |
| Have a command queued when `/deop` runs | rights are read when it runs | [command/mod.rs:90](../../crates/unastar/src/command/mod.rs#L90) | T: `a_queued_command_loses_the_rights_its_sender_lost` |
| Have commands queued when kicked | they do not run | [commands.rs:184](../../crates/unastar/src/server/game/commands.rs#L184) | T: `a_kicked_operator_runs_nothing_more` |
| Lose rights while dead, then respawn | respawning restores health and place, no level | [respawn.rs:273](../../crates/unastar/src/entity/player_life/respawn.rs#L273) | T: `respawning_changes_no_rights` |
| Have a chest, sign or bed open when an ability goes | losing it ends what it was used for | [permissions.rs:154](../../crates/unastar/src/server/game/client_packets/permissions.rs#L154) | `a_player_that_loses_its_abilities_stops_what_it_was_doing` [appearance.rs:1312](../../crates/unastar/src/entity/player_life/tests/appearance.rs#L1312) |
| Be taken out of `permissions.json` before `/permission reload` | everybody with an XUID gets the level it would join with | [op.rs:379](../../crates/unastar/src/command/exec/op.rs#L379) | `reload_applies_a_level_taken_out_of_the_file` [op.rs:635](../../crates/unastar/src/command/exec/op.rs#L635) |
| Damage `permissions.json` | the server does not start with it, and a reload keeps the levels in force | [op.rs:63](../../crates/unastar/src/command/exec/op.rs#L63) | `reload_applies_a_level_taken_out_of_the_file` [op.rs:635](../../crates/unastar/src/command/exec/op.rs#L635) |
| `/reload` | reads function files; no level changes | [function.rs:509](../../crates/unastar/src/command/exec/function.rs#L509) | T: `players_run_no_overload_above_their_level` (it takes the console) |
| Send while the server stops | no tick runs after the one that stops it | [runtime.rs:463](../../crates/unastar/src/server/runtime.rs#L463) | none: no code path |

## 5. Files

| Path made from | What checks it | Where |
|---|---|---|
| The player's UUID (`playerdata/<uuid>.toml`, database keys) | parsed as a UUID before it is used | [types.rs:173](../../crates/jolyne/src/auth/types.rs#L173), [connect.rs:260](../../crates/unastar/src/server/connect.rs#L260) |
| XUID in `permissions.json` | written as JSON text, compared whole; only a proven one | [op.rs:78](../../crates/unastar/src/command/exec/op.rs#L78) |
| Function names | looked up among the files found at start; never joined to a path | [function.rs:99](../../crates/unastar/src/command/exec/function.rs#L99) |
| Structure names | keys in the world's records, not files | [structure.rs](../../crates/unastar/src/command/exec/structure.rs) |
| Plugin folders, pack folders | read from the server's own directories | [runtime.rs:158](../../crates/unastar/src/server/runtime.rs#L158) |

## What stays open

- **A server without `online_mode` knows nobody.** Any client can take any name and UUID there, and with the UUID the saved
  position and items of its player. No right hangs on them, but it is no place for a public server.
- **The allowlist admits by name** as well as by XUID (as BDS writes it). It decides who joins, not what they may do.
- **Two sessions of one account** can be online at once. They share their level; what they do to one inventory is a matter of
  item conservation.
- **An operator is trusted.** It can lower another operator from the pause screen, and use every `gamedirectors` command.

## When one of these is built

- **Minecarts with a command block, NPC buttons, entity events, tick functions**: a source of its own with level
  `gamedirectors` at most and no player behind it, never `CommandSource::server`. Only operators in creative may write or
  place a stored command (`CommandBlockUpdate`, item data from the client, `/give` with block data).
- **Anything that keeps a `CommandSource`** calls `CommandSource::resumed` before it runs it.
- **A plugin call that runs a command** takes the player it runs for, or a level the server's owner gave the plugin.
- **Dimensions, split screen, transfers between servers**: the level comes from the proven XUID again, not from the packet.
- A new command needs no test of its own here: `players_run_no_overload_above_their_level` finds it.
