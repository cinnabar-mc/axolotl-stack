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
| Choose the operator's name | names match nothing; a name can only make its player a visitor | [op.rs:110](../../crates/unastar/src/command/exec/op.rs#L110) | `configured_operators_are_granted_on_join_by_proven_xuid` [game/mod.rs:2277](../../crates/unastar/src/server/game/mod.rs#L2277) |
| Choose the operator's XUID on a server without `online_mode` | `xuid()` is `None` until a provider signed the token and the client proved its key | [types.rs:271](../../crates/jolyne/src/auth/types.rs#L271) | `a_claimed_identity_gives_no_operator_rights` [identity_loopback.rs:47](../../crates/unastar/tests/identity_loopback.rs#L47) |
| Unsigned, self-signed, expired or foreign token with `online_mode` | provider keys come from the provider, never from the token; issuer, audience and expiry are required | [openid.rs:180](../../crates/jolyne/src/auth/openid.rs#L180) | `self_signed_header_key_is_not_online_trust` [auth/security_tests.rs:149](../../crates/jolyne/src/auth/security_tests.rs#L149), `trusted_signatures_do_not_override_claim_validation` [auth/security_tests.rs:187](../../crates/jolyne/src/auth/security_tests.rs#L187) |
| Legacy certificate chain (`allow_legacy_auth`) | refused with `online_mode`; without it the identity is unproven | [auth/mod.rs:151](../../crates/jolyne/src/auth/mod.rs#L151) | `legacy_self_signed_chain_is_offline_only` [auth/security_tests.rs:330](../../crates/jolyne/src/auth/security_tests.rs#L330) |
| Replay somebody's recorded login | the XUID counts only after the encryption handshake proves the token's key; `online_mode` without encryption is refused | [server.rs:363](../../crates/jolyne/src/proto/server.rs#L363) | `online_identity_is_authenticated_only_after_the_encryption_handshake` [proto/tests.rs:1457](../../crates/jolyne/src/proto/tests.rs#L1457) |
| A name in `server.operators` that somebody else has or takes | the config refuses every entry that is not an XUID | [config/mod.rs:134](../../crates/unastar/src/config/mod.rs#L134) | `operators_that_are_not_xuids_are_refused` [config/tests.rs:67](../../crates/unastar/src/config/tests.rs#L67) |
| Take the name of a player who was opped and renamed itself | the level follows the XUID | [op.rs:110](../../crates/unastar/src/command/exec/op.rs#L110) | `changes_apply_to_players_who_rejoin` [op.rs:629](../../crates/unastar/src/command/exec/op.rs#L629) |
| Join under the name of a player the console opped, after it left | without an XUID operator rights are not remembered | [op.rs:125](../../crates/unastar/src/command/exec/op.rs#L125) | `changes_apply_to_players_who_rejoin` [op.rs:629](../../crates/unastar/src/command/exec/op.rs#L629) |
| Be online under the same name when the console types `/op <name>`, `/op @a[name=<name>]` or `/execute as <name> run op @s` | a name several accounts online have makes no operator, however it is given | [op.rs:179](../../crates/unastar/src/command/exec/op.rs#L179) | `a_name_two_players_have_makes_no_operator` [op.rs:679](../../crates/unastar/src/command/exec/op.rs#L679) |
| Keep a second session of the account when the first is demoted | a level reaches every session of the XUID | [op.rs:293](../../crates/unastar/src/command/exec/op.rs#L293) | `a_level_reaches_every_session_of_the_account` [op.rs:656](../../crates/unastar/src/command/exec/op.rs#L656) |
| Join as a split-screen guest of an operator | `SubClientLogin` is not handled: there are no guests, and a packet has the rights of its connection | [packets.rs:306](../../crates/unastar/src/server/game/packets.rs#L306) | T: `packets_that_claim_rights_change_nothing` |
| Bring rights in a saved player record | the record holds no level | [game/mod.rs:1370](../../crates/unastar/src/server/game/mod.rs#L1370) | T: `a_joining_player_has_its_level_before_its_first_packet` |

## 2. Packets

Every packet a client can send that reaches the game, and what it needs beyond being online. Packets not listed end in the
router's last arm and change nothing ([packets.rs:306](../../crates/unastar/src/server/game/packets.rs#L306)).

| Packet | Needs | Where |
|---|---|---|
| `CommandRequest` | the level of the command, for the session it came from; its origin, player id and version are only echoed; `is_internal` is ignored | [commands.rs:184](../../crates/unastar/src/server/game/commands.rs#L184), [command/mod.rs:147](../../crates/unastar/src/command/mod.rs#L147) |
| `RequestPermissions` | operator level; another account; visitor, member or custom without operator abilities | [permissions.rs:262](../../crates/unastar/src/server/game/client_packets/permissions.rs#L262) |
| `RequestAbility` | flying only, in a mode that flies | [permissions.rs:290](../../crates/unastar/src/server/game/client_packets/permissions.rs#L290) |
| `SetDifficulty`, `SetPlayerGameType` (own mode) | the operator-commands ability, like `/difficulty` and `/gamemode` | [settings.rs:23](../../crates/unastar/src/server/game/client_packets/settings.rs#L23) |
| `Text` | nothing; the server's name for the sender, never a command | [commands.rs:245](../../crates/unastar/src/server/game/commands.rs#L245) |
| `PlayerAuthInput`, `PlayerAction`, `MobEquipment`, `Interact`, `Respawn`, `Animate`, `ActorEvent` | what the action needs (abilities, reach, game mode); none touches a level | [packets.rs:146](../../crates/unastar/src/server/game/packets.rs#L146) |
| `InventoryTransaction`, `ItemStackRequest`, `ContainerClose`, `BlockPickRequest`, `ActorPickRequest` | build, mine, container and attack abilities; items come from the server's own stacks and creative list | [packets.rs:193](../../crates/unastar/src/server/game/packets.rs#L193) |
| `BlockActorData` | the sender's own open sign editor; only its two texts are read | [signs.rs:356](../../crates/unastar/src/server/game/signs.rs#L356) |
| `BookEdit`, `LecternUpdate` | the book in the sender's inventory; the doors-and-switches ability | [packets.rs:278](../../crates/unastar/src/server/game/packets.rs#L278) |
| `NpcRequest` | an edit: the operator marker, creative mode, reach, a real NPC. An answer: a dialogue the server knows this player has open, each part once, and the doors-and-switches ability; the commands are the server's, the packet names a button | [dialogue.rs](../../crates/unastar/src/entity/mob/npc/dialogue.rs) |
| `PlayerSkin`, `Emote`, `EmoteList` | the skin check; the sender's own ids | [packets.rs:253](../../crates/unastar/src/server/game/packets.rs#L253) |
| `RequestChunkRadius`, `SubChunkRequest`, `ClientCacheBlobStatus`, `SetLocalPlayerAsInitialized`, `ServerboundDataDrivenScreenClosed` | nothing; no rights involved | [packets.rs:112](../../crates/unastar/src/server/game/packets.rs#L112) |

| Way in | What checks it | Test |
|---|---|---|
| Ask for operator, custom with the operator bit, for oneself, the operator, nobody or id -1 | `permissions_requested` | T: `no_permission_request_of_a_player_changes_anybody` |
| Get operator from an operator's client | no packet gives an operator ability; `/op` is the console's | T: `an_operators_client_makes_no_operator` |
| Send what only a server sends (`UpdateAbilities`, `UpdateAdventureSettings`, `GameRulesChanged`, `UpdatePlayerGameType`), or a command in another packet (`NpcRequest` for something that is no NPC, `ScriptMessage`; `SettingsCommand`, `CommandBlockUpdate`, `StructureBlockUpdate`: section 3a) | not handled, or refused | T: `packets_that_claim_rights_change_nothing` |
| Claim to be the console, a command block or another player in a command's origin | the source is the session's player | T: `a_command_request_runs_with_its_senders_rights` |
| Any overload or alias of any command above `any` | one check before every executor | T: `players_run_no_overload_above_their_level` |

## 3. Things that run commands for somebody

| Way in | What checks it | Where | Test |
|---|---|---|---|
| `/execute as <operator or anybody> run …` | the context keeps the caller's rights; the command is checked again | [execute.rs:351](../../crates/unastar/src/command/exec/execute.rs#L351) | T: `operators_borrow_no_rights_above_their_own` |
| `/function` with console commands in the file | each line runs with the caller's rights | [function.rs:141](../../crates/unastar/src/command/exec/function.rs#L141) | T: `operators_borrow_no_rights_above_their_own` |
| `/schedule` a function, then leave, be demoted, or let the actor that ran it vanish | the rights its player has left, never the console's | [context.rs:125](../../crates/unastar/src/command/context.rs#L125), [function.rs:518](../../crates/unastar/src/command/exec/function.rs#L518) | T: `a_scheduled_function_keeps_no_rights_its_operator_lost` |
| Functions that run every tick, entity events with commands, minecarts with a command block | none of them runs commands yet: see "When one of these is built" | [packets.rs:306](../../crates/unastar/src/server/game/packets.rs#L306) | T: `packets_that_claim_rights_change_nothing` |
| Answer an NPC whose button holds a console command | the NPC is a source of its own at `gamedirectors`, without a player's authority; `@initiator` only names the player | [dialogue.rs](../../crates/unastar/src/entity/mob/npc/dialogue.rs) | `an_npcs_commands_never_make_an_operator`, `an_answer_counts_once_and_only_for_an_open_dialogue`, `who_may_answer_is_asked_when_the_answer_arrives`, `only_an_operator_in_creative_beside_it_edits_an_npc` [privilege_tests/npc.rs](../../crates/unastar/src/server/game/privilege_tests/npc.rs) |
| Take a command block with a stored command from the creative inventory | the list has none, and a client names an entry, not a stack | [packets.rs:172](../../crates/unastar/src/server/game/packets.rs#L172) | T: `the_creative_inventory_has_nothing_that_runs_commands` |
| `/op @a` | the console only; there it is the administrator's word | [op.rs:218](../../crates/unastar/src/command/exec/op.rs#L218) | `operators_cannot_op_like_bds` [op.rs:548](../../crates/unastar/src/command/exec/op.rs#L548) |
| Plugins | the plugin interface has no call that runs a command or changes a level | [host.wit](../../crates/unastar-api/wit/host.wit), [types.wit](../../crates/unastar-api/wit/types.wit) | none: there is nothing to call |
| Console text | only stdin, or the program that runs the server, feeds it | [commands.rs:85](../../crates/unastar/src/server/game/commands.rs#L85) | `console_lines_run_with_server_permission` [commands.rs:485](../../crates/unastar/src/server/game/commands.rs#L485) |
| Command lines in chat | chat never reaches the command parser | [commands.rs:245](../../crates/unastar/src/server/game/commands.rs#L245) | T: `chat_is_never_a_command` |
| A player name that reads like a selector or ends an argument | the server builds no command line from a name; quoted, it is a name | [parser.rs:761](../../crates/unastar/src/command/parser.rs#L761) | `a_players_name_is_never_command_text` [op.rs:756](../../crates/unastar/src/command/exec/op.rs#L756) |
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

## 3b. Hidden commands

BDS 1.26.71 runs six commands it does not advertise, and some tell where a player is, what it carries or which account it has:
`codebuilder_actorinfo`, `querytarget`, `listd`, `gettopsolidblock`, `agent`, `clearrealmevents`
([command/hidden.rs](../../crates/unastar/src/command/hidden.rs)). BDS refuses whoever types one, members, visitors and operators
alike ([hidden_commands.py](../../tools/bds-sweep/hidden_commands.py)). They have the console's level here, in every protection
tier, so there is nothing for the register to open.

**BDS has a hole here.** What a request says of itself decides who may do what: with the origin `automationplayer` (in any
letters) and an id that is not empty, BDS takes it for a program's. The UUID and the player id in it do not matter, nor does
any connection. It answers with output type `dataset`, the request's id, and JSON:

| Sent as `automationplayer`, with an id | Visitor, member | Operator |
|---|---|---|
| `codebuilder_actorinfo inventory <name>` | the whole inventory of any player online, in any dimension: 36 slots with item, count, aux and enchantments (no armour, offhand, names or wear) | the same, selectors and chest minecarts too |
| the same with `@s`, `@a`, `@e` | `permission.selector`, `statusCode` -2147483648 | the first target |
| `gettopsolidblock`, `agent`, `testfor` and other operator commands | `error.permissions`, -2147352576 | run |
| `querytarget`, `listd`, `clearrealmevents`, `op`, `stop` | `error.permissions`, -2147352576 | the same |
| `list` | runs | runs |
| anything, with an empty id | `invalidOrigin`, -2147483637 | the same |

All of it works with cheats off too, where a typed command is refused. The other operators are not told what an operator does
this way, and `/say` and `/me` name `External` as the speaker. Decision
[0111](../decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md), point 2, allows no switch for what gives
rights or reaches other players' data. So every tier, `vanilla` too, answers each such request as BDS does one without an id.
Programs connected to a client (`/connect`, Code Builder) can therefore run nothing here.

`X:` tests are in
[exec/hidden/tests.rs](../../crates/unastar/src/command/exec/hidden/tests.rs).

| Way in | What checks it | Test |
|---|---|---|
| Type one, or run it as somebody else through `/execute`, a function, a command block or an NPC | their level, `owner`: no player and no stored command has it | X: `no_tier_opens_them_to_a_player`; T: `players_run_no_overload_above_their_level`, `operators_borrow_no_rights_above_their_own` |
| Learn from the refusal whether a player is online or where | the level is checked before a target is looked up | X: `no_tier_opens_them_to_a_player` (`querytarget Nobody`) |
| Claim another origin (`automationplayer`, as a program has) or another player's id | that origin runs nothing, in any tier; the id is not read | X: `no_setting_lets_a_program_ask`, `players_are_answered_like_bds` |
| Make the server do much work by asking often | a refusal parses one line of at most 550 bytes and looks nobody up | none of its own |
| Find out where others are with a selector by place in a command everybody has (`/tell @a[x=..,r=..] hi`) | who is no operator may select nobody, as on BDS | X: `players_are_answered_like_bds` (`selectors`) |
| Fill the console with `querytarget @e` | 512 targets | X: `a_crowd_is_not_described` |

## 4. Moments

| Way in | What checks it | Where | Test |
|---|---|---|---|
| Send a command in the tick of the join | the level is set while the player is spawned, before its session can be routed | [game/mod.rs:1527](../../crates/unastar/src/server/game/mod.rs#L1527) | T: `a_joining_player_has_its_level_before_its_first_packet` |
| Have a command queued when `/deop` runs | rights are read when it runs | [command/mod.rs:90](../../crates/unastar/src/command/mod.rs#L90) | T: `a_queued_command_loses_the_rights_its_sender_lost` |
| Have commands queued when kicked, or go on sending until the connection closes | a kicked player's queue does not run and its packets are not read | [commands.rs:184](../../crates/unastar/src/server/game/commands.rs#L184), [packets.rs:55](../../crates/unastar/src/server/game/packets.rs#L55) | T: `a_kicked_operator_runs_nothing_more` |
| Have a function due between the kick and the end of the connection | a kicked player has no operator rights | [context.rs:152](../../crates/unastar/src/command/context.rs#L152) | T: `a_scheduled_function_keeps_no_rights_its_operator_lost` |
| Be kicked by a plugin, whose actions run after the tick's commands | the player counts as kicked when the plugin's call returns; one function does every kick | [plugins.rs:24](../../crates/unastar/src/server/game/plugins.rs#L24), [kick.rs:30](../../crates/unastar/src/command/exec/kick.rs#L30) | T: `an_operator_a_plugin_kicks_runs_nothing_more` |
| Lose rights while dead, then respawn | respawning restores health and place, no level | [respawn.rs:273](../../crates/unastar/src/entity/player_life/respawn.rs#L273) | T: `respawning_changes_no_rights` |
| Have a chest, sign or bed open when an ability goes | losing it ends what it was used for | [permissions.rs:154](../../crates/unastar/src/server/game/client_packets/permissions.rs#L154) | `a_player_that_loses_its_abilities_stops_what_it_was_doing` [appearance.rs:1417](../../crates/unastar/src/entity/player_life/tests/appearance.rs#L1417) |
| Be taken out of `permissions.json` before `/permission reload` | everybody with an XUID gets the level it would join with | [op.rs:452](../../crates/unastar/src/command/exec/op.rs#L452) | `reload_applies_a_level_taken_out_of_the_file` [op.rs:771](../../crates/unastar/src/command/exec/op.rs#L771) |
| Damage `permissions.json` | the server does not start with it, and a reload keeps the levels in force | [op.rs:65](../../crates/unastar/src/command/exec/op.rs#L65) | `reload_applies_a_level_taken_out_of_the_file` [op.rs:771](../../crates/unastar/src/command/exec/op.rs#L771) |
| Come back after a restart as the operator one was, because a `/deop` did not reach the file | the file is replaced whole or not at all, and the answer says when it was not | [admin.rs:145](../../crates/unastar/src/command/exec/admin.rs#L145), [op.rs:261](../../crates/unastar/src/command/exec/op.rs#L261) | `a_level_that_was_not_written_is_said_to_be_lost` [op.rs:716](../../crates/unastar/src/command/exec/op.rs#L716) |
| `/reload` | reads function files; no level changes | [function.rs:509](../../crates/unastar/src/command/exec/function.rs#L509) | T: `players_run_no_overload_above_their_level` (it takes the console) |
| Send while the server stops | no tick runs after the one that stops it | [runtime.rs:472](../../crates/unastar/src/server/runtime.rs#L472) | none: no code path |

## 5. Files

| Path made from | What checks it | Where |
|---|---|---|
| The player's UUID (`playerdata/<uuid>.toml`, database keys) | parsed as a UUID before it is used | [types.rs:200](../../crates/jolyne/src/auth/types.rs#L200), [connect.rs:271](../../crates/unastar/src/server/connect.rs#L271) |
| XUID in `permissions.json` | written as JSON text, compared whole; only a proven one | [op.rs:91](../../crates/unastar/src/command/exec/op.rs#L91) |
| Function names | looked up among the files found at start; never joined to a path | [function.rs:99](../../crates/unastar/src/command/exec/function.rs#L99) |
| Structure names | keys in the world's records, not files | [structure.rs](../../crates/unastar/src/command/exec/structure.rs) |
| Plugin folders, pack folders | read from the server's own directories | [runtime.rs:164](../../crates/unastar/src/server/runtime.rs#L164) |

## What stays open

- **A server without `online_mode` knows nobody.** Any client can take any name and UUID there, and with the UUID the saved
  position, items and tags of its player. No right hangs on them, but it is no place for a public server.
- **There, the console ops whoever has the name.** With only the impostor online, `/op Steve` makes the impostor an operator
  until it leaves: nothing tells the server, or the person typing, that it is not Steve. The same goes for a selector by
  place, tag or score.
- **There, a visitor is a member again** when it comes back under another name, because a name is all the server had of it.
- **The allowlist admits by name** as well as by XUID (as BDS writes it). It decides who joins, not what they may do.
- **Two sessions of one account** can be online at once. They share their level; what they do to one inventory is a matter of
  item conservation.
- **An operator is trusted.** It can use every `gamedirectors` command, and lower another operator from the pause screen, the
  owner too. The level is stored and counts more than `server.operators`, also after a restart; the server names every
  listed operator that is stored lower when it starts ([runtime.rs:126](../../crates/unastar/src/server/runtime.rs#L126)). `/op` on the console undoes it.

## When one of these is built

- **Minecarts with a command block, entity events, tick functions** (NPC buttons are built this way): a source of its own with level
  `gamedirectors` at most and no player behind it, never `CommandSource::server`. Only operators in creative may write or
  place a stored command (`CommandBlockUpdate`, item data from the client, `/give` with block data).
- **Another way to remove a player** goes through `kick_player`, or marks it `Kicked` itself.
- **Anything that keeps a `CommandSource`** calls `CommandSource::resumed` before it runs it.
- **A plugin call that runs a command** takes the player it runs for, or a level the server's owner gave the plugin.
- **Dimensions, split screen, transfers between servers**: the level comes from the proven XUID again, not from the packet.
- A new command needs no test of its own here: `players_run_no_overload_above_their_level` finds it.
