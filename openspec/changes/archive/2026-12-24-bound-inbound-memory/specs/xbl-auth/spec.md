## ADDED Requirements

### Requirement: Login JSON takes bounded memory
Verifying a login SHALL take, besides the request, at most three bytes of memory per character of client data and 1 MiB. A JWT header over 4,096 characters MUST be refused undecoded. The client data's signature MUST be checked over the received text before its payload is decoded, and the payload MUST be parsed into jolyne's own types only. Of a legacy chain at most nine tokens may be kept.

#### Scenario: JSON that grows when parsed
- **WHEN** a login of 3.5 MiB holds nested arrays as registered claims or as a header's embedded key, a long text in the place of a number or an object, a struct written as an array, a text full of escapes or a deeply nested geometry, or its auth JSON holds nested arrays or small objects as the certificate or the token's claims
- **THEN** its verification never holds more than the bound, whether the login is accepted or not

#### Scenario: The largest honest skin
- **WHEN** a client logs in with a 512x512 skin, a cape, 100 KB of geometry and eight animation frames (3.0 MB)
- **THEN** the login is accepted

Evidence: crates/jolyne/src/auth/util.rs (`Jwt`), crates/jolyne/src/auth/openid.rs (`verify_client_data`), crates/jolyne/src/auth/client_data.rs (`ClientData::from_payload`), crates/jolyne/src/auth/legacy.rs (`LegacyChain`, `a_chain_keeps_no_more_than_it_takes_to_refuse_it`), crates/jolyne/tests/login_memory.rs (`a_login_takes_no_more_memory_than_stated`)

### Requirement: Client data fields are bounded in size and depth
A string of the client data SHALL be at most 64 KiB, unless it is itself the value of a named image, geometry or animation field. A skin's geometry MUST be at most 512 KiB of JSON, and the JSON inside a skin MUST NOT nest over 64 levels: a server parses the geometry again to forward it, which builds a tree and may recurse.

#### Scenario: Deep geometry
- **WHEN** a skin's geometry nests 65 levels, or 200,000
- **THEN** the login fails with `AuthError::InvalidClientData`

#### Scenario: Long text in a short field
- **WHEN** `SkinId`, or a field that holds a number, is a string over 64 KiB
- **THEN** the login fails before the client data is parsed

#### Scenario: Structs written as arrays
- **WHEN** a long string stands in an array, such as `[[1,"Image","..."]]` for the animations, where its place says which field it is
- **THEN** the login fails before the client data is parsed, whatever string stands before it

Evidence: crates/jolyne/src/auth/client_data.rs (`check_string_lengths`, `MAX_GEOMETRY_BYTES`, `MAX_SKIN_JSON_DEPTH`, `skin_json_is_bounded_in_depth_and_size`, `only_the_long_fields_may_hold_long_strings`), crates/unastar/src/server/game/roster/skin.rs (`geometry_that_nests_or_goes_on_without_end_is_refused`)
