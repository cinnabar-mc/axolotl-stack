# Local worldgen inputs

Default builds need no Java install. Both terrain generators enable `java-data`.
They share noise, biome, block-state and decoration tables compiled into Cargo's
`OUT_DIR`. Use an absolute `UNASTAR_JAVA_DATA_DIR` outside the checkout.

## Prepare the directory

Run the data generators outside the checkout with your local server jars.
Use JDK 21 for 1.21.11 and JDK 25 for 26.3. Only the latter's additional
overworld biome points enter the shared tables.

```sh
export UNASTAR_JAVA_SERVER_JAR=/path/to/1.21.11/server.jar
export UNASTAR_JAVA_DATA_DIR=/path/to/new/worldgen-inputs
/path/to/jdk21/bin/java -DbundlerMainClass=net.minecraft.data.Main -jar "$UNASTAR_JAVA_SERVER_JAR" --reports --server --output /path/to/dg-1.21.11
/path/to/jdk25/bin/java -DbundlerMainClass=net.minecraft.data.Main -jar /path/to/26.3/server.jar --reports --output /path/to/dg-26.3
```

Run both imports from the workspace root into a fresh directory.

```sh
python3 crates/unastar_noise/tools/import_java_data.py \
  --java-datagen /path/to/dg-1.21.11 --java-version 1.21.11 \
  --server-jar "$UNASTAR_JAVA_SERVER_JAR" --out "$UNASTAR_JAVA_DATA_DIR"
python3 crates/unastar_noise/tools/import_bedrock_biome_points.py \
  /path/to/dg-26.3/reports/biome_parameters/minecraft/overworld.json \
  --java-version 26.3 --java-data "$UNASTAR_JAVA_DATA_DIR/java_data"
cargo check -p unastar_noise --features java-data
```

The local directory contains two subdirectories.

- `worldgen_data/` holds 1.21.11's complete `data/minecraft/worldgen` tree.
- `java_data/` holds `dimension_type/`, `tags/{block,worldgen/biome}/`,
  `blocks.json`, `block_kinds.json` and the three `biome_parameters_*.json` reports.

For `unastar --features java-worldgen`, keep `UNASTAR_JAVA_SERVER_JAR` set for
structure templates. For `--features bedrock-worldgen`, set `UNASTAR_BDS_DIR`
to a BDS 1.26.51 install for packs and templates. A prepared directory needs
no Java runtime or server jar at build time for the Bedrock generator.

## Pinned versions

| Input | Version | Why |
|---|---|---|
| Java Edition | **1.21.11** (server.jar sha1 `64bb6d763bed0a9f1d632ec347938594144943ed`) | Reference worlds, registries and structure templates use this version. |
| Bedrock palette | 1.26.70 (`protocolgen` native `canonical_block_states.nbt`) | The ordinals are unastar's runtime block ids. |
| Java→Bedrock mapping | GeyserMC/mappings `81700ab543` (MIT, see `LICENSE-GEYSER-MAPPINGS`) | Generated for Java 26.3 / Bedrock 1.26.50; its numbers were taken to the palette of 1.26.70 with `unastar-data/output/old_block_numbers.json`, and the states dust, fire, chorus plants and repeaters got since come from the Java properties of the same meaning (`JOINS` in `tools/import_java_data.py`); earlier commits predate Bedrock 1.26 state properties (e.g. stairs `minecraft:corner`). Its lists are indexed by Java 26.3 state ids, so the import keys them through the 26.3 block report. |

## Repository tables

`bedrock_blocks.json` and `bedrock_biomes.json` are Geyser mapping projections.
`block_physics.json` contains query results. The `native_actor*` files contain
observed defaults and normalization deltas. The build reads them here.

To verify the mappings, add these options to the first import and compare the
two resulting local mapping files with the ones here.

```sh
--mapping-java-blocks /path/to/dg-26.3/reports/blocks.json --mapping-java-version 26.3 \
--geyser-dir /path/to/mappings --geyser-commit 81700ab543 \
--canonical-palette crates/valentine_gen/protocolgen/data/source/inputs/1.26.70/native/canonical_block_states.nbt \
--bedrock-version 1.26.70
```

### Native block physics

Use JDK 21 and the pinned runtime root containing `server.jar`,
`server-mappings.txt`, the extracted inner jar and its official libraries.
`<CP>` is only the inner jar plus those library jars, joined with the platform's
classpath separator; `<SEP>` is `;` on Windows and `:` elsewhere.

```text
javac -J-XX:ActiveProcessorCount=1 -J-Xmx512m -proc:none -cp "<CP>" -d <classes> crates/unastar_noise/tools/JavaBlockPhysics.java
java -XX:ActiveProcessorCount=1 -Xmx1G -Djava.security.manager=allow -cp "<classes><SEP><CP>" nativephysics.JavaBlockPhysics <runtime-root> <capture.json> crates/unastar_noise/tools/JavaBlockPhysics.java
python crates/unastar_noise/tools/import_native_physics.py --capture <capture.json> --out crates/unastar_noise/java_data/block_physics.json
```

The standalone exporter verifies all three official asset hashes, binds vanilla
tags before querying states, and forbids network/listener access. Tag binding is
required for native connection exceptions such as shulker boxes. It does not
construct a world or server. Its actual isolated-classpath replay reproduced all
29,671 canonical identities and all four observed bytes per state.

The build parser checks version, count, every state id/block/property identity
and all four array checksums before emission. Feature flags and terrain heightmap
classes reuse the same validated observations; collision boxes, suffix guesses
and reverse Bedrock mappings are not substitutes for these native queries.
