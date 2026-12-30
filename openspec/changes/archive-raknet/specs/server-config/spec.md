## ADDED Requirements

### Requirement: NetherNet only
The server SHALL advertise only NetherNet and reject other transport names.

#### Scenario: Default configuration
- **WHEN** the transport is omitted
- **THEN** the server accepts NetherNet through its HTTP endpoint and may also offer LAN discovery

#### Scenario: Obsolete configuration
- **WHEN** unastar.toml or server.properties selects RakNet
- **THEN** configuration fails before binding
