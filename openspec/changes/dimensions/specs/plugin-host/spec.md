# Spec Delta

## ADDED Requirements

### Requirement: Plugin calls act in one known dimension
A host call that names no dimension SHALL act in the dimension of the event being handled, and in the Overworld during `on-load`, `on-unload`, `on-tick` and `on-timer`. Calls that name a dimension MUST act there, or do nothing and report no block when the server does not run it. Events of one dimension MUST be delivered in the order they happened; the order between dimensions is not specified. `on-player-change-dimension` MUST be delivered after the player arrived.

#### Scenario: A block broken in the Nether
- **WHEN** a plugin calls `get-block` with the event's position while handling `on-block-break` of a player in the Nether
- **THEN** it reads the Nether's block

#### Scenario: Teleport into another dimension
- **WHEN** a plugin calls `teleport-to` with the End while handling a player's chat in the Overworld
- **THEN** the player travels there as through a command, and `on-player-change-dimension` is delivered once

## MODIFIED Requirements

### Requirement: WIT world contract
The plugin API SHALL be the WIT package `unastar:plugin@0.4.0`, world `unastar-plugin`, importing the `types` and `host` interfaces and exporting one typed function per lifecycle hook and game event. Player parameters MUST be `borrow<player>`. Host and guest bindings MUST both be generated from the one WIT directory `crates/unastar-api/wit`, so any change to the world is an API change that MUST bump the package version.

#### Scenario: Exported functions
- **WHEN** the world is inspected
- **THEN** it exports exactly `on-load`, `on-unload`, `on-tick(tick-id: u64)`, `on-player-join(player, username)`, `on-player-quit(player)`, `on-player-move(player, old-position, new-position)`, `on-player-jump(player)`, `on-player-toggle-sneak(player, is-sneaking)`, `on-player-toggle-sprint(player, is-sprinting)`, `on-player-held-slot-change(player, old-slot, new-slot)`, `on-player-start-break(player, position, face)`, `on-player-item-use(player)`, `on-player-swing(player)`, `on-player-change-dimension(player, from, to)`, `on-timer(timer-id: u64)` and `on-form-response(player, form-id: u32, answer: form-answer)`
- **AND** the cancellable exports `on-player-chat(player, message)`, `on-block-break(player, position, block-id)`, `on-block-place(player, position, block-id)` and `on-player-interact-block(player, position, face)`, each returning `bool`

#### Scenario: Imported host surface
- **WHEN** the `host` and `types` interfaces are inspected
- **THEN** `host` provides `get-tick-id`, `get-tps`, `get-player-count`, `get-spawn`, `get-block`, `set-block`, `get-block-in`, `set-block-in`, `log` and `list-players`
- **AND** the `player` resource provides `get-name`, `get-uuid`, `get-position`, `get-dimension`, `get-rotation`, `get-health`, `get-max-health`, `get-game-mode`, `send-message`, `teleport`, `teleport-to`, `give-item`, `kick`, `show-form` and `close-forms`

#### Scenario: Host instantiates a component built against the world
- **WHEN** the host instantiates a component that imports `unastar:plugin/types@0.4.0` and `unastar:plugin/host@0.4.0` and exports every function of the world
- **THEN** instantiation succeeds and each export is callable with canonical-ABI arguments

#### Scenario: Single source of bindings
- **WHEN** the WIT files under `crates/unastar-api/wit` change
- **THEN** both the guest bindings (`unastar_api`, via `wit_bindgen::generate!` and `build.rs`) and the host bindings (`wasmtime::component::bindgen!` in the plugin manager) regenerate from the same files

Evidence: crates/unastar-api/wit/world.wit, crates/unastar-api/wit/host.wit, crates/unastar-api/wit/types.wit, crates/unastar-api/src/lib.rs, crates/unastar/src/plugin/manager.rs (`wit_bindings`, test `real_plugin_load_reads_world_and_chat_cancellation_prevents_delivery`)

### Requirement: Host queries report live server state
`get-tps` SHALL return the server's measured tick rate: ticks per second over the last 100 plugin ticks (one per server tick), capped at the nominal 20, and 20 until two ticks have run. `get-game-mode` MUST return the player's current game mode from the ECS. `get-player-count` and `list-players` MUST cover every dimension.

#### Scenario: Slow server
- **WHEN** plugin ticks are recorded 100 ms apart
- **THEN** `get-tps` reports 10

#### Scenario: Before two ticks
- **WHEN** fewer than two ticks have been recorded
- **THEN** `get-tps` reports 20

#### Scenario: Game mode
- **WHEN** a plugin calls `get-game-mode` on a creative player
- **THEN** it returns `creative`

#### Scenario: Players in two dimensions
- **WHEN** one player is in the Overworld and one in the End
- **THEN** `get-player-count` is 2 and `list-players` names both

Evidence: crates/unastar/src/plugin/manager.rs (`TpsMeter`, `get_tps`, `get_game_mode`, tests `tps_meter_reports_the_measured_rate_capped_at_target`, `get_tps_returns_the_measured_rate`, `get_game_mode_reads_the_player_game_mode`)
