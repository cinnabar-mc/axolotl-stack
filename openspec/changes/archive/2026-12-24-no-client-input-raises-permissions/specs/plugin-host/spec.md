## MODIFIED Requirements

### Requirement: Guest mutations are queued as plugin actions
Host imports that change game state (`set-block`, and the player methods `send-message`, `teleport`, `give-item`, `kick`) SHALL NOT mutate the ECS during the guest call; each MUST append a `PluginAction` to the store and the host MUST move those actions into the ECS `ActionQueue` after a call that succeeds, where the server's plugin action system applies them; a kick counts from then on. The actions of a call that fails or traps MUST be discarded. Guests MUST NOT receive mutable ECS references.

#### Scenario: Teleport from a chat callback
- **WHEN** a plugin calls `player.teleport(pos)` inside `on-player-chat`
- **THEN** a `PluginAction::Teleport` is pushed to `ActionQueue` after the callback and the player's position is unchanged until the action system runs

#### Scenario: Actions of a trapped call are discarded
- **WHEN** a plugin's `on-player-chat` calls `set-block` and then traps
- **THEN** no `PluginAction` from that call reaches `ActionQueue`

Evidence: crates/unastar/src/plugin/manager.rs (`HostPlayer` and `host::Host` impls, `tick`, `dispatch_event`, test `trapped_call_actions_are_discarded`), crates/unastar/src/server/game/plugins.rs (`queue_actions`, `process_plugin_actions`), crates/unastar/src/server/game/privilege_tests.rs (`an_operator_a_plugin_kicks_runs_nothing_more`), crates/unastar/src/server/game/blocks.rs (test `plugin_given_block_echo_can_be_placed_and_consumed`)
