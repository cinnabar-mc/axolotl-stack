## ADDED Requirements

### Requirement: Sequence keys have a total order

Sequence keys MUST sort numerically. Packet age MUST follow forward distance in the 24-bit sequence space.

#### Scenario: A channel crosses zero
- **WHEN** the channel expects 16777215 and receives 0, 1 and 16777215
- **THEN** it delivers 16777215, 0 and 1 in that order
