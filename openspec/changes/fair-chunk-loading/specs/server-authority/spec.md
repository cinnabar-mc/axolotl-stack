## ADDED Requirements

### Requirement: Fair chunk admission and encoding
Within each load budget Unastar SHALL admit requested columns, views, prefetches and kept terrain in that order. Views MUST share slots by distance and take turns across ticks on ties. Loads without view demand MUST skip network encoding and hashing.

#### Scenario: Short refills
- **WHEN** disjoint stationary views repeatedly share fewer available generation slots than players
- **THEN** all inner 3×3 views complete within nine generations per player plus the pool's outstanding allowance

#### Scenario: A player visits a ticking area
- **WHEN** players enter a previously unviewed ticking area
- **THEN** they share the current revision's network encoding and the column releases it after the last viewer leaves
