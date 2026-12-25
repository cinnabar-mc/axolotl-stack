## MODIFIED Requirements

### Requirement: Command permission is decided by the server
Player commands SHALL run with permission `any`, or `gamedirectors` when the player is an operator; console lines MUST run as `owner`. A command whose captured permission level is above the source's MUST answer `commands.generic.error.permissions` and MUST NOT run. A player SHALL be an operator only when `permissions.json` or `server.operators` list the XUID its login proved, or by the console's `/op`. Chat MUST carry the server's name for the sender. See the Commands quirks.

#### Scenario: Member runs an operator command
- **WHEN** a non-operator player runs `/summon minecraft:cow 6 70 9`
- **THEN** the answer is `commands.generic.error.permissions` naming `summon` and no cow spawns

#### Scenario: Configured operator
- **WHEN** a player whose login proved XUID `2535400000000042` joins a server whose operators are `2535400000000042`
- **THEN** it is an operator, and a player with another XUID or none is not, whatever its name is

#### Scenario: Every overload
- **WHEN** a member, a visitor or a custom player sends any overload of any command above `any`, by its name or an alias
- **THEN** each answer is `commands.generic.error.permissions` and nothing changes

Evidence: crates/unastar/src/command/mod.rs (`prepare`), crates/unastar/src/command/context.rs (`player_permission`, `CommandSource::server`), crates/unastar/src/command/exec/op.rs (`OperatorList::level`, test `operators_cannot_op_like_bds`), crates/unastar/src/server/game/commands.rs (`handle_text`, tests `members_get_the_bds_permission_error_for_operator_commands`, `console_lines_run_with_server_permission`), crates/unastar/src/server/game/privilege_tests.rs (`players_run_no_overload_above_their_level`), crates/unastar/src/server/game/mod.rs (test `configured_operators_are_granted_on_join_by_proven_xuid`), [docs/parity/commands.toml](../../../../../../docs/parity/commands.toml) (`teleport`), [docs/quirks/bds.md](../../../../../../docs/quirks/bds.md) (Commands / permission)

## ADDED Requirements

### Requirement: No client input raises permissions
Nothing a client sends (login, packet, command, name, text) SHALL give a player an operator ability or another source's rights. A level SHALL belong to a proven XUID and reach every session of that account; without one, operator rights MUST end when the player leaves, and no name that several accounts online have, typed or in a selector, SHALL make an operator. An operator's client MAY only make others visitors, members or custom players without operator abilities. No setting changes this.

#### Scenario: Claimed identity
- **WHEN** a client joins a server without `online_mode` with the operator's name and XUID in an unsigned login
- **THEN** it joins as a member and `/difficulty hard` answers `commands.generic.error.permissions`

#### Scenario: Permission request
- **WHEN** a client sends `RequestPermissions` with level operator, or custom flags with an operator ability, for itself or another player
- **THEN** nobody's level changes, also when the sender is an operator

#### Scenario: A name taken over
- **WHEN** the console ops a player without an XUID, it leaves, and another client joins under its name
- **THEN** the newcomer is a member

#### Scenario: A name two players have
- **WHEN** two players without an XUID are online as `Steve` and the console types `/op Steve` or `/op @a[name=Steve]`
- **THEN** the answer is `commands.generic.tooManyTargets` and neither is an operator

#### Scenario: Two sessions of one account
- **WHEN** one of two sessions of an operator's account is made a member
- **THEN** neither session is an operator

Evidence: crates/unastar/src/command/exec/op.rs (`OperatorList::level`, `give_level`, `targets`, tests `changes_apply_to_players_who_rejoin`, `a_level_reaches_every_session_of_the_account`, `a_name_two_players_have_makes_no_operator`), crates/unastar/src/server/game/client_packets/permissions.rs (`permissions_requested`), crates/unastar/src/server/game/privilege_tests.rs, crates/unastar/tests/identity_loopback.rs (`a_claimed_identity_gives_no_operator_rights`), [docs/research/privilege-audit.md](../../../../../../docs/research/privilege-audit.md), decisions [0111](../../../../../../docs/decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md) and [0112](../../../../../../docs/decisions/0112-give-operator-rights-to-proven-accounts-only.md)

### Requirement: Late commands run with the rights that are left
A command that runs later than it was given, a queued request or a scheduled function, SHALL run with the rights its player has when it runs, and never with more than that player had when it gave the command. Once the player has left or was kicked, by `/kick` or a plugin, it has none beyond `any`; a kicked player's queued commands and later packets MUST NOT count. Only what the console scheduled SHALL run with the console's rights.

#### Scenario: Operator leaves before its function is due
- **WHEN** an operator schedules a function of operator commands and leaves before it is due
- **THEN** none of them runs

#### Scenario: Kicked and still connected
- **WHEN** an operator is kicked and sends `RequestPermissions`, `SetDifficulty` or a command before its connection closes
- **THEN** nothing changes and nothing is answered

#### Scenario: Deop with a command queued
- **WHEN** an operator's command waits for the next tick and the console deops the operator
- **THEN** the command answers `commands.generic.error.permissions`

Evidence: crates/unastar/src/command/context.rs (`CommandSource::resumed`), crates/unastar/src/command/exec/function.rs (`run_due`), crates/unastar/src/server/game/commands.rs (`run_player_request`), crates/unastar/src/command/exec/kick.rs (`kick_player`), crates/unastar/src/server/game/packets.rs (`route_packet`), crates/unastar/src/server/game/privilege_tests.rs (`a_scheduled_function_keeps_no_rights_its_operator_lost`, `a_queued_command_loses_the_rights_its_sender_lost`, `a_kicked_operator_runs_nothing_more`, `an_operator_a_plugin_kicks_runs_nothing_more`)
