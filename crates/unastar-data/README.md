# unastar-data

Generated, source-attributed gameplay data for Unastar.

The crate is the boundary between raw Bedrock data sources and the server runtime:

1. `datagen` reads protocolgen's native 1.26.70 measurements and open-data
   catalogues, then writes reviewable artefacts in `output/`. `codegen` builds
   the existing native runtime tables from those artefacts.
2. `build.rs` reads the pinned bedrock-samples submodule (`data/vanilla_bp`,
   `v1.26.70.3`, `8f675ac`) and native biome measurements. It writes normalised
   actor definitions, enriched biomes, canonical loot JSON and item/recipe document
   bundles into Cargo's `OUT_DIR`, embeds them
   and decodes it once at startup. Pack-derived JSON/KDL and per-entity Rust
   are not committed (D2/D13); `output/pack-manifest.json` records a count and
   SHA-256 for every build output (actor definitions, component registry, schema
   defaults and generated component bodies, actor wire catalog, biomes, loot
   tables, spawn rules, item and recipe bundles). `src/pack_manifest.rs` lists
   the families; datagen writes from that list and `tests/pack_data.rs` checks
   every entry, so a family cannot be written without being checked.
3. `unastar` consumes the decoded typed APIs, not raw pack files in tick paths.

What came with 1.26.70, what it has no table for and what is still that of 1.26.51:
[game-data-1.26.70.md](../../docs/research/game-data-1.26.70.md).

## Source priority

Gameplay facts should be merged in this order:

1. Pinned protocolgen native 1.26.70 inputs for canonical block state
   ordinals, physical measurements, native tags, item IDs/stack limits, and biome IDs/definitions.
2. Vanilla behavior/resource packs for exposed gameplay components absent from native tables.
3. BDS handshake extraction for packet/runtime facts sent during login.
4. Pinned protocolgen packet registry projections (Cloudburst) for item component flags/version.
5. Prismarine `minecraft-data` for cross-checks only; it does not supply these block/item/biome artifacts.
6. Local overrides with version/source notes.

See [`source-gap-audit.md`](source-gap-audit.md) before adding new artifact
families. In particular, do not derive canonical biome gameplay data from
Valentine/Prismarine biome tables alone; use vanilla behavior-pack biome JSON
first, then enrich with BDS packet/native facts.

## Manifest

`output/manifest.kdl` records source paths, commits/hashes, confidence, and artifact hashes.
Native inputs live under
`../valentine_gen/protocolgen/data/source/inputs/1.26.70/native/`, pinned by
the protocolgen submodule. They are CC0 BDS measurements from
`didntpot/bedrock-data` release/1.26.70, commit
`bfd8f554a6cec60e5bdb150fd26d6da15676183f`; see its README/LICENSE and protocolgen's
`data/NOTICE.md`. Every consumed native file has its own SHA-256/commit entry.
Text inputs are hashed with CRLF folded to LF (binary files verbatim), so the digests
equal protocolgen's `data/source/lock.json` on any checkout, including Windows
`core.autocrlf` ones.
`generated/data/registry/items.nbt` supplies packet metadata absent from native
item properties and is separately hashed (Cloudburst provenance in protocolgen's source lock).
Those of 1.26.51 matched the `ItemRegistryPacket` BDS sends (all 2,076 entries; checked
against a capture by `unastar`'s `vanilla_item_registry_packet_matches_bds_capture`).

Current golden artifacts:

- `actor_definitions.json` (**OUT_DIR only**): 130 normalised definitions,
  including full component bodies, component groups, event trees, properties,
  description metadata and format versions. `actor_definitions::{vanilla,get}`
  decodes via the shared `unastar-packs::actor` loader. No `_defaults.kdl`,
  per-entity bundles or generated spawn functions remain.
- `actor_component_registry.json` (**OUT_DIR only**): 411 parser-kind names
  plus canonical name patterns and `ActorDocument` member names from stable
  Mojang schemas in the samples metadata and `data/upstream/mojang/entity_forms`.
  Build/runtime actor loading uses the same registry
  (`actor_definitions::parser()`); addon names register before loading. Only
  its count/hash is committed in the manifest.
- `component_schema_defaults.json` (**OUT_DIR only**): published field defaults
  for 406 component schemas, selecting each kind's latest stable numeric schema
  version. Local references and inline overrides are resolved at build time;
  false/zero defaults remain values and an absent default remains absent.
  `actor_definitions::component_field_default` exposes these to startup prototype
  compilers without merging them into actor bodies. Dynamic-value descriptions
  are not invented defaults. Only counts/hashes are committed.
- `actor_components.rs` (**OUT_DIR only**, `build/actor_components.rs`):
  `actor_components::ActorComponent` (one variant per registered component,
  411) and 264 typed component bodies generated from the same selected stable
  schemas (343 types; `$ref` definitions deduplicated, filters kept as
  `FilterJson`, enums/unions typed, published defaults as serde defaults,
  `deny_unknown_fields` everywhere, no untyped holes). Older-version and
  form-only fields vanilla still authors are appended as optional legacy
  fields. The "Dynamic value" components the cow and chicken use have
  hand-written bodies (`src/actor_components/dynamic.rs`) whose unpublished
  defaults live in `actor_components::provisional` (D12).
  `actor_components::decode`/`decode_component` decode authored bodies;
  `tests/actor_components.rs` decodes every typed vanilla component instance.
- `actor_wire.json` (**OUT_DIR only**): 112 measured summon observations and
  native property-descriptor order/type codes, decoded with the generated 2193
  codec and shared NBT reader. All 126 consumed capture files are checked against
  manifest byte counts/SHA-256; the two capture manifests are recorded trust roots.
  Attribute names/order/bounds and actual actor aliases remain intact.
  `observed_current` is sampled state, not a constructor default: the retained
  zombie is baby-consistent, while adult movement comes from its BP group.
  Type codes are joined to canonical BP declarations, never guessed for missing
  kinds. `actor_wire::{vanilla,get}` decodes once; only hashes/counts are committed.
- `blocks.kdl`: 1,507 native blocks and 25,047 states in **unaltered canonical
  NBT order**; each state retains typed properties, network hash and physical measurements.
  Native property tables and tags are also preserved. Generated block physical fields
  project the first state; state-dependent measurements remain in KDL.
- `block_materials.json`: the material of every block, for the world generator's build. The native
  tables have had neither materials nor items' `useAnimation` since 1.26.60: `datagen/src/carried.rs`
  takes those of 1.26.51 for what existed then, and each row says where its value is from. The few
  blocks nothing describes are in `data/overrides/block_materials.json`, unmeasured.
- `old_block_numbers.json`: today's number of every block state 1.26.51 numbered
  (`block_upgrade::numbered_in_1_26_51`), for what this server saved by number.
- `block_light.bin` (**OUT_DIR only**, `build/block_light.rs`): light emission and dampening of
  every canonical state, from the native per-state table; `light::of(state)`. Read it instead of
  `BlockData::{emit_light,filter_light}`, which are those of the first state.
- `map_colors.json` (**OUT_DIR only**, `build/map_colors.rs`): what every block state shows on a map
  and the grass, leaf and water colours of every biome, from the native tables and the packs;
  `map_colors::{of,biome}`. `data/overrides/map_tints.json` lists the blocks a biome colours.
- `data/overrides/structure_spawns.json`: what spawns inside generated structures, as spawn rules in
  the packs' format, measured where its `source` says so. Read with `structure_spawns::vanilla`.
- `data/overrides/structure_names.json`: the Java structures behind each name `/locate structure`
  and the packs' `exploration_map` functions use, and the data value and icon of the map to each;
  `structure_names::{java,map,destination}`.
- `biomes.json` (**OUT_DIR only**): 90 native IDs/definitions enriched with
  complete pack components, tags and climate; `biomes::{vanilla,get,iter}`.
- `items.kdl`: 2,109 native IDs/stack limits/properties/tags plus packet registry metadata.
  The 78 items whose registry component data is not the empty compound carry it as
  `component_nbt` (base64 of the exact network NBT, sliced from `items.nbt`, never
  re-encoded). Codegen emits the typed `ItemData` schema in `src/items.rs` and
  compact rows in `src/items.json`, decoded once by `items::vanilla()`; no
  per-item Rust constants remain. Native offhand/head capability tags and reviewed
  effective bucket stack limits are applied by datagen, with drift checks.
- `creative.kdl`: the creative inventory BDS sends a joining player (`data/measured/creative_inventory.json`, from the recorded join of 1.26.71: `tools/extract_creative.py`).
- `loot_tables.json` (**OUT_DIR only**): the 338 canonical tables of the vanilla
  pack plus `data/overrides/loot_tables/blocks.json`, decoded at startup by
  `loot::vanilla() -> &unastar_rules::loot::LootTables`. Tables retain the
  complete canonical JSON alongside typed pools/entries/conditions/functions;
  unknown functions/conditions are explicit `Other` values and evaluation
  returns an error rather than silently ignoring them.
  The block tables are generated from the BDS drop sweep (see "Block loot tables"
  below) and use Java-format extensions (`alternatives`, `apply_bonus`, `limit_count`,
  binomial providers, `table_bonus`, `block_state_property`, `inverted`). I11 owns
  vanilla loot completion and BDS RNG parity.
- Optional `biome_packets.kdl` / `entity_identifiers.kdl`: validated BDS captures.
- `actor_identifiers.json`: measured BDS 1.26.71 capture facts (139 rows,
  protocol 2259), including JSON-less built-in actors. `actor_identifiers::vanilla`
  retains `rid`, `id`, `bid`, `hasspawnegg`, `summonable` and capture row order.
  The artefact records TOOLING's source path/commit and raw-packet SHA-256.
- `available_commands.json`: the `AvailableCommands` packet BDS 1.26.51 sends at
  join (82 commands, 253 enums, 14 soft enums), lossless: lists keep packet
  order and every packet index is replaced by the name it points at.
  `commands::vanilla` validates and decodes it; `unastar` rebuilds the packet
  and tests it byte-identical to the member and operator captures (SHA-256 in
  the committed bds-extractor manifests; BDS sends both the same packet).
- `game_rules.json`: the 39 game rules of the committed join
  `GameRulesChanged` fixture, in BDS order with defaults and modifiability
  (`game_rules::vanilla`).
- `help_usage.json`: the 269 usage lines BDS's `/help` lists for an operator,
  from a bds-extractor `--commands` capture of `/help 1` … `/help 39`
  (`help::vanilla`); `/help` is not in `AvailableCommands`.
- `legacy_names.json`: what block and item names, states and data values from before the
  flattening became (`legacy_names::vanilla`), from the dumps of BDS's upgrades in the
  `valentine_gen/bedrock-data` submodule and its history. Regenerate with
  `python tools/extract_legacy_names.py`, which also checks it against the measured
  tables ([decision 0126](../../docs/decisions/0126-take-old-names-from-dumps-of-the-game-upgrades.md)).
- `block_upgrades.json`: what the blocks and items of worlds from 1.9 on are today
  (`block_upgrade`), from pmmp's
  [BedrockBlockUpgradeSchema](https://github.com/pmmp/BedrockBlockUpgradeSchema) and
  [BedrockItemUpgradeSchema](https://github.com/pmmp/BedrockItemUpgradeSchema), both
  CC0-1.0; the file names the commits. `python tools/extract_block_upgrades.py` writes it and,
  with a checkout of their BedrockBlockPaletteArchive, takes every recorded old state through it
  ([decision 0156](../../docs/decisions/0156-upgrade-old-worlds-with-the-public-schemas.md)).
- `lang::en_us()`: the vanilla `en_US.lang`, read from the samples submodule at
  build time (nothing committed), for console command feedback and the English
  item/entity names BDS writes into command messages.

  Regenerate the three command artefacts (the capture cache is the untracked
  shared one; the game rules come from the committed fixture):

  ```powershell
  cargo run -p unastar-data-gen -- --commands-only `
    --commands-capture C:/Users/jvigu/orca/bds-runtime/captures/1.26.51/20261025T172246Z `
    --help-capture C:/Users/jvigu/orca/bds-runtime/captures/1.26.51/20261029T162355Z/operator-commands/command-outputs.json
  ```
- `shapes.json`: every state's collision, outline and liquid-clip geometry,
  deduplicated by shape, from protocolgen `7b2e47c`. The geometry is
  [CloudburstMC/Data](https://github.com/CloudburstMC/Data), Apache-2.0; its
  pinned revision and the input hashes are recorded in the artefact and
  `manifest.kdl` (see protocolgen `generated/data/semantic_sources.json` and
  `data/NOTICE.md`). The 30 unavailable liquid-clip shapes remain explicitly
  unavailable, distinct from known-empty shapes. Runtime `shapes` decodes once.

Item/recipe pack families use the same shared `unastar-packs` reader as the
actor/loot pipeline. `item_components::decode_vanilla()` retains typed legacy and
modern item components; `recipes::decode_vanilla()` parses shaped, shapeless,
furnace, brewing and smithing documents. The game server freezes one
`recipes::RecipeRegistry` at startup and shares it through `RecipeRegistryResource`.
`furnace_result(identifier, aux)` borrows a canonical `ResultItem` without JSON
parsing, allocations or tag walks. `with_items(recipes, items)` permits an
addon-capable item snapshot before freeze; duplicate identifiers keep the first
loaded recipe. The built-in pack projection resolves duplicate source files by
newest format version, then later path, before loading that snapshot. Lower
numeric recipe priority wins; exact and wildcard furnace inputs share the same
priority ordering.
The registry also implements `unastar_rules::loot::FurnaceSmelt`: the evaluator
borrows the canonical result identifier/aux and preserves its own source loot
count rather than replacing it with the furnace recipe yield. The actual
headless `GameServer` constructor/tick and 128 canonical cow/chicken raw/burning
rolls exercised that provider against the frozen 1,881-recipe snapshot, including
multi-item beef drops and unchanged secondary drops. This is not production
mob-death or native-RNG parity evidence.

Legacy recipe spellings (`minecraft:coal:1`, `minecraft:fish`, etc.) normalize
through `data/measured/recipe_legacy_identities.json`, a small projection of the
pinned 1.26.71 CraftingData capture; no raw/cooked mob table is maintained.
The shared `item_identity` module decodes this projection once for both recipe
loading and entity/item-field compilation. Ingredient and result aliases remain
separate because ingredient aux can be unrestricted. Numeric aux lookups use
typed indexes without constructing temporary lookup strings. This projection is
not a complete historical upgrader: unmeasured nonzero aux values in a known
legacy alias family are rejected instead of inventing a base-item identity.

Name-only aliases preserve an explicit ingredient aux; only an alias with a
measured aux replaces that constraint.

`recipes::native` loads the other measured facts absent from pack JSON:
161 native shaped recipes, 1,241 native shapeless recipes, 1,456 user-data
recipes, 14 stable multi-recipe identities, native result NBT/state identities,
and 48 potion aux identities. Native variant UUID groups are retained by stable
group names rather than captured random UUID values. Potion aux values are
uniquely solved from the complete captured reagent-labelled graph, not a
hand-written numeric enum. These are D4 measurements, not committed copies of
pack-derived recipe rows. Regenerate all three measured files from this crate
directory with:

```powershell
cargo run -p unastar-data --example recorded_json -- ../bds-extractor/captures/1.26.71/member/definitions/00055-CraftingDataPacket.bin > crafting.json
python tools/extract_recipe_identities.py crafting.json
```

Unastar's `crafting::CraftingCatalog` consumes these families into one frozen
advertisement and recipe-network-id index. Crafting execution is a separate
inventory-engine slice.

Generated `blocks::BlockData` also carries the native block-level physics
(`friction`, `material`, `blocks_motion`, `liquid`, `solid`, `falling`,
`requires_correct_tool_for_drops`, `visual_shape`) and the per-state property
table (`properties` + `state_values`, queried with `state_value` /
`with_state_value`).

Native data does **not** identify each block's placement/default state. As before,
`default_state_id` selects the first canonical state, explicitly marked
`weak_first_canonical_state_not_measured_default`; it is not a measured BDS default.
Block `id` is now the first canonical state ordinal, **not** a Prismarine legacy ID;
identifiers and `by_runtime_id` are the stable lookup contracts. Names are identifiers,
not unsourced translated display names. Opacity is native `opaqueFullBlock`;
hardness/resistance map directly to `destroySpeed`/`explosionResistance` without Java scaling.
Runtime IDs are ordinals. `BlockData::network_hashes` carries each state's native
hashed network ID (`block_network_ids_are_hashes=true`, BDS's default): 32-bit
FNV-1a of the state's little-endian `{name, states}` NBT. `tests/network_hashes.rs`
re-derives all 25,047 from the palette. Unastar translates ordinals to whichever
scheme its `StartGame` advertises only at the wire.

With sequential IDs the client numbers its built-in blocks **plus the blocks
`StartGame` defines**, not over the full canonical palette. The 125 vanilla
data-driven blocks (behavior pack `blocks/`: concrete/wool slabs and stairs)
are canonical palette entries that the client only knows from a definition, so
each carries `server_definition_nbt` in `blocks.kdl` (`BlockData::server_definition`):
the network NBT definition BDS sends, transcoded from protocolgen
`generated/data/registry/data_driven_blocks.nbt` (CloudburstMC/Data). The 98 of
1.26.51 were byte-identical to a BDS 1.26.51 `StartGame` capture. Omitting them shifts
every later client ID (air becomes 15844 instead of 17025) and the client
renders a wrong block almost everywhere.

Initialize both source submodules **before building**, not only generation:

```powershell
git submodule update --init crates/valentine_gen/protocolgen crates/unastar-data/data/vanilla_bp
```

Refresh only the manifest without regenerating artifacts:

```powershell
cargo run -p unastar-data-gen -- --manifest-only
```

Refresh only native block data plus the manifest:

```powershell
cargo run -p unastar-data-gen -- --blocks-only
```

Pack-derived artefacts regenerate automatically when their submodule inputs
change. Refresh their committed hash/count manifest with `--manifest-only`.
`data/measured/manifest.json` is checked too: `tests/measured_manifest.rs`
fails when a measured file no longer matches its recorded SHA-256 or a new
file is missing from the manifest.
The D9 comparison uses the same pack-stack/brarchive reader as worldgen:

```powershell
$env:UNASTAR_BDS_DIR = 'C:/path/to/BDS-1.26.51'
cargo test -p unastar-packs --test vanilla bedrock_samples_match_the_bds_layer_stack
```

The samples' 128 entities equal the BDS layered definitions; BDS alone contains
`minecraft:agent`. Without the environment variable the install test prints a
skip message. This data comparison does not establish crafted-pack parser or
gameplay parity with BDS.

Regenerate the committed, openly licensed shape family:

```powershell
cargo run -p unastar-data-gen -- --shapes-only
```

Refresh the native items and the measured creative inventory plus the manifest:

```powershell
cargo run -p unastar-data-gen -- --items-only
```

### Block loot tables

`data/overrides/loot_tables/blocks.json` is written by a script from the BDS 1.26.51 drop
sweep (`data/measured/block_drops/`); don't edit it by hand:

```powershell
python crates/unastar-data/tools/block_drop_tables.py          # rewrite it
python crates/unastar-data/tools/block_drop_tables.py --check  # is it current?
```

- A block has a table only where BDS differs from the default rule (its own item).
- Drops that never vary are derived from the measured cells. Random ones take a law from the
  script's `RANDOM` list by likelihood; the script stops if the sweep rejects it. Each table's
  `//source` gives the sweep file, the law with its p-value, and any other law the sweep
  "also fits".
- `//unmeasured` names the blocks the sweep says nothing about. They keep the table they had, as
  do the beds in the script's `KEPT` list.
- To add a random block or change a law, edit `RANDOM`, never the JSON.
- `unastar`'s `block_drops.rs` tests compare the running server with every sampled cell.

Loot tables regenerate on pack/override changes during the build. Refresh
their committed hash/count manifest:

```powershell
cargo run -p unastar-data-gen -- --manifest-only
```

Refresh only BDS-extractor packet/runtime facts plus the manifest:

```powershell
cargo run -p unastar-data-gen -- --bds-only --bds-extraction <path-to-bds-extractor-json>
```

Generate or refresh the Rust consumer surface for BDS packet artifacts:

```powershell
cargo run -p unastar-data-codegen -- --bds-packets-only
```

Generate or refresh the Rust consumer surface for block artifacts:

```powershell
cargo run -p unastar-data-codegen -- --blocks-only
```

Generate or refresh the Rust consumer surface for creative inventory artifacts:

```powershell
cargo run -p unastar-data-codegen -- --creative-only
```

Run full artifact generation and include BDS packet/runtime facts:

```powershell
cargo run -p unastar-data-gen -- --bds-extraction <path-to-bds-extractor-json>
```

List parsed vanilla entities without writing artifacts:

```powershell
cargo run -p unastar-data-gen -- --list
```

Run full artifact generation:

```powershell
cargo run -p unastar-data-gen --
```

Regenerate all Rust consumers after artifact generation:

```powershell
cargo run -p unastar-data-codegen --
```

Neither datagen nor codegen embeds wall-clock time; leave
`UNASTAR_DATA_GENERATED_AT` unset (or pin it to the same value). Determinism is
not checked automatically: run both twice and diff `output/` and the generated
sources by hand when you change them.

## BDS capture workflow

Use `bds-extractor` for packet/runtime facts that are sent by BDS during login:

```powershell
cargo run -p bds-extractor -- `
  --addr 127.0.0.1:19132 `
  --name BDSExtractor `
  --output .tmp/bds-capture.json
```

Then normalize and generate:

```powershell
cargo run -p unastar-data-gen -- `
  --bds-only `
  --bds-extraction .tmp/bds-capture.json `
  --output crates/unastar-data/output

cargo run -p unastar-data-codegen -- --bds-packets-only
```

Commit BDS-derived artifacts only when the capture came from a real validated
BDS source. Synthetic fixtures are for tests only and must not be checked in as
runtime facts.
