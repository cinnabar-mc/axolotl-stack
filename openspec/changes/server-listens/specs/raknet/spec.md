## ADDED Requirements

### Requirement: Listener for IPv6 alone
A listener bound to an IPv6 address with `only_v6` SHALL take IPv6 peers alone on every system, so that another listener can have the same port for IPv4. Without it the system decides.

#### Scenario: Both families at one port
- **WHEN** one listener has `0.0.0.0` and another `[::]` with `only_v6` at the same port
- **THEN** both bind

Evidence: crates/tokio-raknet/src/transport/listener.rs (`RaknetListenerConfig::only_v6`, test `an_ipv6_listener_leaves_the_ipv4_port_alone`)
