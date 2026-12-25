## REMOVED Requirements

### Requirement: No behaviour pack data is loaded at runtime
**Reason**: the server reads the behaviour packs of its world.
**Migration**: a world without `world_behavior_packs.json` behaves as before.

## ADDED Requirements

### Requirement: Behaviour packs of a world
At startup the server SHALL lay the entities, loot tables, economy trade tables, spawn rules, recipes and items of the packs in `world_behavior_packs.json` over the vanilla ones. Of several documents with one name, the topmost pack's counts and replaces the others whole. Without packs the vanilla data MUST be used unchanged. Nothing is read or merged after the start.

#### Scenario: Two packs with one table
- **WHEN** the two packs of a world both have `loot_tables/entities/cow.json`
- **THEN** a cow drops what the first listed pack's says

#### Scenario: A pack for a newer game
- **WHEN** a pack's `min_engine_version` is above 1.26.51
- **THEN** it is named in the log and left out

### Requirement: A pack cannot stop or stall the server
A document of a pack that cannot be used MUST be named in the log with its path and left out, without a panic and without taking other documents with it. A vanilla entity MUST keep its vanilla definition when the one that replaces it cannot be compiled. A loot roll MUST end after a bounded number of rolls and items. A number of a table that nothing can be drawn from or counted with MUST refuse the table when it is read.

#### Scenario: One broken recipe
- **WHEN** one of a pack's recipes makes an item nobody has
- **THEN** that recipe is left out and the pack's others work

#### Scenario: An item that needs a later one
- **WHEN** a pack's axe is repaired with an ingot of the pack that comes after it, and a third item is broken
- **THEN** the axe and the ingot are used, and only the third is left out

### Requirement: New items and entities are told to clients
An item of a pack SHALL be registered with a network number no vanilla item has and sent in the item registry packet with component data in the form BDS 1.26.51 sends. An entity of a pack that names a vanilla class as `runtime_identifier` SHALL be listed in the actor identifiers and can be summoned. One without such a class MUST be left out.

#### Scenario: The form of the item data
- **WHEN** the component data of the vanilla component-based items is made from their pack documents
- **THEN** it equals what BDS 1.26.51 sends, byte for byte
