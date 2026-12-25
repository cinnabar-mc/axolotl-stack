# protection-register Delta

## ADDED Requirements

### Requirement: One register of glitches and anticheat checks
Every glitch of BDS and every check on modified clients that a server may treat differently SHALL be one entry of one register in the code: a unique snake_case name, what a player does, the lowest tier that closes it, whether the code asks for it, what BDS was measured doing, and the parity row or research question that records it. Code MUST ask the register by entry, never by name and never through the settings. `docs/guides/protection.md` MUST equal the page made from the register.

#### Scenario: A new entry without its page
- **WHEN** an entry is added and the page is not written anew
- **THEN** a test fails and names the command that writes it

#### Scenario: An entry nobody asks for
- **WHEN** an entry is marked as built and no code asks for it, or is marked as not built and some code does
- **THEN** a test fails and names the entry

Evidence: crates/unastar/src/protection/register.rs, crates/unastar/src/protection/page.rs (`the_page_is_the_register`), crates/unastar/src/protection/tests.rs (`the_code_uses_exactly_the_built_entries`, `records_exist`, `names_are_unique_and_read_back`)

### Requirement: Tiers only get stricter
A tier SHALL close every entry that a looser one closes (`vanilla`, `standard`, `competitive`, from loose to strict). `vanilla` MUST open an entry only where BDS does; `standard`, the default, MUST close every built one. An exception MUST change its own entry in every tier and no other.

#### Scenario: The default
- **WHEN** a server has no `[gameplay]` table
- **THEN** no glitch and no cheat of a built entry works

#### Scenario: One exception
- **WHEN** `exceptions = ["allow:fast_breaking"]` in the standard tier
- **THEN** inputs that arrive together all count for a break, and its progress still begins again on another block

Evidence: crates/unastar/src/protection/tests.rs (`tiers_only_get_stricter`, `an_exception_changes_its_entry_only`), crates/unastar/src/server/game/blocks.rs (`each_half_of_guarded_breaking_has_its_own_exception`)

### Requirement: No glitch without a recording
An entry whose record is a question to BDS SHALL have no code and no claim about BDS. A duplication that BDS does not have MUST NOT get an entry: it is a bug.

#### Scenario: An open question
- **WHEN** an entry's record is a line of `docs/research/technical-behaviours-to-confirm.md`
- **THEN** it is marked as not built, no setting changes anything, and naming it in `exceptions` logs that

Evidence: crates/unastar/src/protection/tests.rs (`records_exist`), crates/unastar/src/config/tests.rs (`the_start_says_what_is_protected`)

### Requirement: Rights and limits are not in the register
Permissions, running commands as somebody else, limits on memory, packets and their sizes, and the refusal of malformed data SHALL be the same in every tier and with every exception. The code that decides them MUST NOT ask the register. Where such a limit has an entry so that `on_violation` can count it (`false_item_requests`, `relay_flood`), the entry MUST be closed in every tier and an exception that allows it MUST stop the start.

#### Scenario: Everything open
- **WHEN** a server runs the `vanilla` tier with every exception a file can allow
- **THEN** no packet of a player without rights gives it one, its request for an item of the creative menu is refused in survival, and the others hear no more of it than in any other tier

#### Scenario: A position that is no number
- **WHEN** `allow:false_position` is set and an input reports NaN
- **THEN** the input is rejected whole

Evidence: crates/unastar/src/server/game/privilege_tests.rs (every test), crates/unastar/src/protection/tests.rs (`rights_and_limits_do_not_know_the_register`, `no_file_opens_more_than_the_loosest_protection`), crates/unastar/src/entity/player_life/tests/protection.rs (`no_setting_grants_a_false_item_request`, `no_setting_lifts_the_relay_budget`, `a_false_position_is_believed_only_by_exception`)

### Requirement: A violation is corrected, and more only if configured
A client that does something closed SHALL get the right result whatever `on_violation` says. With `"correct"` nothing else MUST happen and nothing is counted. With `"log"` the server MUST log it, at most one line per player and entry in 5 seconds. With `"kick"` it MUST also disconnect a client with more violations standing than the entry's tolerance, without naming the check.

#### Scenario: A client that goes on
- **WHEN** a client reports a false position for 60 ticks, twelve inputs a tick
- **THEN** it is corrected each time, and disconnected only with `on_violation = "kick"`

#### Scenario: An honest client
- **WHEN** a client stands still for 100 inputs with `on_violation = "kick"`
- **THEN** it is not disconnected

Evidence: crates/unastar/src/protection/violations.rs (tests), crates/unastar/src/entity/player_life/tests/protection.rs (`a_client_that_goes_on_is_kicked_if_configured`)

### Requirement: Nobody is blamed for what others or the server do
Violations SHALL be counted and forgiven by real time, never by ticks. A corrected position MUST NOT count until two round trips and 500 ms after the server pushed, moved, mounted or dismounted the player, changed its effects, or a block beside it changed; the round trip is the transport's, at most 1 second, which an unmeasured one counts as. An input over the breaking budget MUST count only if the client is ahead of real time.

#### Scenario: Attacked for a minute
- **WHEN** an honest client 200 ms away is hit, blown by wind charges and shoved by blocks every 10 ticks for a minute with `on_violation = "kick"`
- **THEN** it is corrected each time it is off and never disconnected

#### Scenario: A server that skips ticks
- **WHEN** a miner sends 20 inputs a second for a minute to a server that manages 5 or 10 ticks a second
- **THEN** it is not disconnected, and a miner that sends 80 a second is

Evidence: crates/unastar/src/protection/settling.rs, crates/unastar/src/ecs/resources.rs (`RealTime`), crates/unastar/src/entity/player_life/tests/protection.rs (`an_attacked_player_is_not_kicked`, `a_slow_server_kicks_no_miner`)
