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
An item of a pack SHALL be registered with a network number no vanilla item has and sent in the item registry packet with component data in the form BDS 1.26.51 sends. An entity of a pack SHALL be listed in the actor identifiers and can be summoned. One that names a vanilla class as `runtime_identifier` MUST also behave as that class does natively; one that names none MUST have no native behaviour, and one that names an unknown class MUST be left out.

#### Scenario: The form of the item data
- **WHEN** the component data of the vanilla component-based items is made from their pack documents
- **THEN** it equals what BDS 1.26.51 sends, byte for byte

### Requirement: Blocks of a pack
A block of a pack outside the `minecraft` namespace SHALL be registered with all its states, and each state MUST have the components its permutations give it. Clients MUST be sent its definition in the form BDS 1.26.51 sends, and the hashed network number of each state. It MUST have an item, unless the pack has one of that name. With sequential network numbers its states MUST be numbered in the place its name's 64-bit FNV-1 hash has among all blocks. Vanilla blocks MUST behave as without packs.

#### Scenario: The form of the definition
- **WHEN** the definitions of the 98 data-driven vanilla blocks are made from their pack documents
- **THEN** each equals what BDS 1.26.51 sends, byte for byte

#### Scenario: A lit state
- **WHEN** a permutation gives light 15 to the states with `ours:lit`, and `/setblock` places one
- **THEN** that state shines with 15 and the others do not

#### Scenario: Crops beside a block of a pack
- **WHEN** a server has a pack with one block
- **THEN** wheat grows on it as on any server

#### Scenario: A piston
- **WHEN** a piston pushes a block of a pack without `minecraft:movable`
- **THEN** the block moves; with `popped` it drops, with `immovable` the piston stays in

#### Scenario: Hostile names and conditions
- **WHEN** a state has a name of 70,000 bytes, or a condition 100,000 open brackets
- **THEN** the document is named in the log and left out

### Requirement: A saved block outlives its pack
A saved block outside the `minecraft` namespace that no pack defines SHALL NOT keep its chunk from loading. It MUST be shown as `minecraft:unknown`, and a section that did not change MUST be written back as it was read. When a pack defines the block again, it MUST be that block, with the default of each state the save does not name.

#### Scenario: Saved in motion
- **WHEN** a chunk was saved while a piston moved `ours:marble`, and loads without the pack
- **THEN** the block lands as `ours:marble`

#### Scenario: A pack is taken out and a later version put in
- **WHEN** a chunk with `ours:marble` is loaded and saved without the pack, then loaded with a version that has a state more
- **THEN** the block is there with its old values and the default of the new state

### Requirement: What is new is in the creative menu
New items and the items of new blocks SHALL be listed in the creative inventory, in the group their document names. A new entity that is spawnable SHALL have a spawn egg there.

#### Scenario: An egg
- **WHEN** a pack has a spawnable `ours:cow` with the class `minecraft:cow`
- **THEN** `ours:cow_spawn_egg` is listed and makes an `ours:cow`

### Requirement: A pack's player
Of a pack's `minecraft:player` the server SHALL follow `attack`, `breathable`, `exhaustion_values`, `experience_reward`, `health`, `hurt_on_condition`, `insomnia`, `loot` and `rideable`. Everything else MUST stay vanilla, and the log MUST name what the pack changes of it. A player definition with one of these that cannot be followed MUST be left out as a whole.

#### Scenario: Stronger hands and more health
- **WHEN** a pack's player has `attack` 5, `health` 40 and `movement` 0.5
- **THEN** a bare hand deals 5 and a diamond sword 12, the player has 40 health, and the log names `minecraft:movement`

### Requirement: Rewards are bounded
A death SHALL give at most 100,000 experience, whatever its definition's expression comes to.

#### Scenario: A pack's huge reward
- **WHEN** the reward of an entity is 1e30
- **THEN** its death makes fewer than 60 orbs

### Requirement: Entities have a bounded size
An entity whose largest box times its largest scale is over 32 blocks SHALL be left out, and a body MUST NOT be larger than that whatever changes box or scale while it lives.

#### Scenario: A box of a million blocks
- **WHEN** a pack's entity has a `collision_box` 1,000,000 wide
- **THEN** it is named in the log and left out, and no tick looks at its cells

### Requirement: Eggs hatch or are not offered
A pack SHALL NOT add entities to the `minecraft` namespace or take the place of a vanilla spawn egg. The egg of an entity that was left out MUST NOT be in the creative menu, and an egg of a pack used on a spawner MUST NOT change the spawner.

#### Scenario: A spawner that holds cows
- **WHEN** a player uses `ours:cow_spawn_egg` on it
- **THEN** it still holds cows, and the egg is not used up by it

### Requirement: Cameras of a pack
Camera presets, aim assist categories and presets, and camera splines of packs SHALL be laid over the vanilla ones and sent in the join. Without packs these packets MUST equal those of BDS 1.26.51. A document out of bounds, in another folder, or beyond 128 KiB in one of the packets MUST be named in the log and left out. A client that reports its camera MUST get only the settings of a preset the server has, and nothing when they did not change.

#### Scenario: A camera with aim assist
- **WHEN** a client reports a preset whose `aim_assist` is of a pack
- **THEN** it is sent those settings once, and they are cleared when it leaves that camera

#### Scenario: A name nobody has
- **WHEN** a client reports a preset the server does not have
- **THEN** it is sent nothing

### Requirement: Entities of a pack spawn by its rules
The natural spawn rules of a pack SHALL count for its new entities as for vanilla ones, with the native check of the vanilla class if one is named, and each MUST count toward the cap of its rule's category. A condition of a pack that can never spawn anything MUST be named in the log and take no draw from the others.

#### Scenario: A herd by day
- **WHEN** `ours:cow` has a rule for grass in light 7 to 15
- **THEN** it spawns there in herds by day and not at night

### Requirement: Items of a pack act by their components
An item of a pack SHALL place the block of its `block_placer` on the blocks `use_on` names, and throw the entity of its `projectile` if it is `throwable`. The item MUST be kept when nothing is placed or thrown. A projectile MUST NOT fly more than 32 blocks in a tick.

#### Scenario: A cow is no projectile
- **WHEN** a player throws an item whose `projectile_entity` is `minecraft:cow`
- **THEN** no cow appears and the item stays

### Requirement: Blocks of a pack act by their components
A block of a pack SHALL treat water, rain and snow, fences and walls, what is fixed to it, note blocks, chests, pistons and the items that mine it as its components say. A word none of them has MUST leave the block out with a line in the log. Vanilla blocks MUST behave as without packs.

#### Scenario: Water beside it
- **WHEN** water flows to a block whose `on_liquid_touches` is `popped`
- **THEN** the block drops and the water takes its place

#### Scenario: A note block over it
- **WHEN** a note block stands on a block whose `instrument_sound` has `up` as `note.pling`
- **THEN** it plays that instrument
