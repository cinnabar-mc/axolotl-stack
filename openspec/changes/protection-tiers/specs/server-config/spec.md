# server-config Delta

## ADDED Requirements

### Requirement: Gameplay rules and protection
`[gameplay]` SHALL take `rules` (`"bedrock"`), `protection` (`"vanilla"`, `"standard"`, `"competitive"`; default `"standard"`), `exceptions` (a list of `allow:<name>` and `block:<name>`; default empty) and `on_violation` (`"correct"`, `"log"`, `"kick"`; default `"correct"`). Unknown keys MUST be rejected. They MUST be resolved once, before the server starts.

#### Scenario: An unknown exception
- **WHEN** `exceptions = ["allow:piston_dupe"]`
- **THEN** loading fails with an error that lists the nearest names, `piston_duplication` first

#### Scenario: An exception that cannot be
- **WHEN** an exception has no `allow:` or `block:`, allows an entry without a switch, or allows what another one blocks
- **THEN** loading fails with an error that says so

#### Scenario: Java rules
- **WHEN** `rules = "java"` or an exception begins with `java:`
- **THEN** loading fails with an error that says they are not built yet

Evidence: crates/unastar/src/protection/settings.rs, crates/unastar/src/config/tests.rs (`the_protection_reaches_runtime_configuration`, `mistakes_in_the_protection_stop_the_start`)

### Requirement: The start says what is protected
At the start the server SHALL log the rules, the tier, the exceptions and `on_violation` in one line. It MUST log a warning for each exception that changes nothing, because the tier does the same or no code asks for the entry yet.

#### Scenario: A glitch that is not built
- **WHEN** `exceptions = ["block:zero_tick_farm"]` in the competitive tier
- **THEN** the server starts and warns that this changes nothing yet

Evidence: crates/unastar/src/server/runtime.rs (`UnastarServer::new`), crates/unastar/src/protection/settings.rs (`GameplayConfig::summary`, `GameplayConfig::notices`), crates/unastar/src/config/tests.rs (`the_start_says_what_is_protected`)

### Requirement: The old block breaking key still loads
`[gameplay] block_breaking` SHALL still be read: `"bds"` as `allow:fast_breaking` and `allow:air_breaking`, `"guarded"` as `block:` of both. The server MUST warn at the start that it is an old name and what to write instead. Together with an exception that says the opposite, loading MUST fail.

#### Scenario: A file from before
- **WHEN** a file has only `block_breaking = "bds"`
- **THEN** breaking follows BDS as before, and a warning names the two exceptions

#### Scenario: A line that is left over
- **WHEN** a file has `block_breaking = "guarded"` and the standard tier
- **THEN** nothing changes and the warning says to remove the line

Evidence: crates/unastar/src/protection/settings.rs (`BlockBreaking`), crates/unastar/src/config/tests.rs (`the_old_block_breaking_key_still_works`)
