# Decisions

Why the project is built the way it is. One [MADR 4](https://adr.github.io/madr/) record per
decision; copy [template.md](template.md) or use the `record-decision` skill. Records are never
deleted: a changed decision gets a new record, and the old one's status becomes
`superseded by NNNN`.

Old ids (D1–D13, WD1–WD5, entities Q1–Q5) come from the 2026-10-24 decisions and research
documents and still appear in code comments and research docs; the table maps them.

| # | Decision | Date | Status | Old id |
|---|---|---|---|---|
| [0000](0000-record-decisions-as-madr.md) | Record decisions as MADR files in docs/decisions | 2026-11-04 | accepted | |
| [0001](0001-compile-density-functions-to-rust-at-build-time.md) | Compile density functions to Rust at build time | 2024-12-30 | accepted | |
| [0002](0002-generate-worldgen-code-in-build-script.md) | Generate worldgen code in build.rs, not committed | 2024-12-30 | accepted | |
| [0003](0003-drive-java-worldgen-from-pinned-data.md) | Drive Java-style worldgen from the pinned Java data | 2025-01-02 | accepted | |
| [0004](0004-compile-surface-rules-with-build-time-block-states.md) | Compile surface rules with build-time block states | 2025-01-02 | accepted | |
| [0005](0005-build-biome-source-from-java-parameter-points.md) | Biome source from Java's parameter points and R-tree | 2025-01-02 | accepted | |
| [0006](0006-generate-protocol-take-game-data-from-bds-sources.md) | Generate protocol; game data from BDS-native sources | 2025-12-27 | accepted | |
| [0007](0007-unastar-is-a-server-product-with-wasm-plugins.md) | Unastar is a server product with WASM-first plugins | 2025-12-26 | accepted | |
| [0008](0008-blocks-are-data-rows-with-hashed-network-ids.md) | Blocks are data rows with hashed network ids | 2026-01-04 | accepted | |
| [0009](0009-plugin-calls-are-synchronous-and-time-bounded.md) | Plugin calls are synchronous and time-bounded | 2026-02-12 | accepted | |
| [0010](0010-game-state-in-ecs-resources-plugins-outside-the-world.md) | Game state in ECS resources; plugins outside the World | 2026-02-13 | accepted | |
| [0011](0011-pin-vanilla-packs-to-bedrock-samples-1-26-50.md) | Pin vanilla packs to bedrock-samples 1.26.50+ | 2026-10-24 | accepted | D1 |
| [0012](0012-codegen-schemas-decode-vanilla-data-at-startup.md) | Codegen schemas; decode vanilla data at startup | 2026-10-24 | accepted | D2 |
| [0013](0013-copy-bds-behaviour-exactly.md) | Copy BDS behaviour exactly, quirks included | 2026-10-24 | accepted | D3 |
| [0014](0014-measure-built-in-facts-from-bds.md) | Measure built-in facts from BDS, not wikis | 2026-10-24 | accepted | D4 |
| [0015](0015-vanilla-scope-with-extensible-registries.md) | Vanilla scope with extensible registries | 2026-10-24 | accepted | D5 |
| [0016](0016-describe-behaviour-never-engine-internals.md) | Describe behaviour; never name engine internals | 2026-10-24 | accepted | evidence rule |
| [0017](0017-compile-worldgen-ahead-of-time-end-to-end.md) | Compile worldgen ahead of time, end to end | 2026-10-24 | accepted | D6 |
| [0018](0018-ship-java-style-and-bedrock-style-generators.md) | Ship Java-style and Bedrock-style generators | 2026-10-24 | accepted | D7 |
| [0019](0019-gate-generators-with-fixtures-and-ratchets.md) | Gate generators with fixtures and ratchets | 2026-10-24 | accepted | D8 |
| [0020](0020-entity-data-from-bedrock-samples-checked-against-bds.md) | Entity data from bedrock-samples, checked against BDS | 2026-10-24 | accepted | D9 / O1 / Q1 |
| [0021](0021-shared-rules-engines-in-bevy-free-crate.md) | Shared rules engines in a bevy-free crate | 2026-10-24 | accepted | D10 / O2 / Q2 |
| [0022](0022-first-mobs-by-gameplay-value.md) | First mobs by gameplay value | 2026-10-24 | accepted | D11 / O3 / Q4 |
| [0023](0023-land-parked-branches-with-recorded-deviations.md) | Land parked branches with recorded deviations | 2026-10-24 | accepted | D12 / O4 / O5 / Q5 |
| [0024](0024-do-not-commit-eula-derived-artefacts.md) | Don't commit EULA-derived artefacts | 2026-10-24 | accepted | D13 / O6 |
| [0025](0025-one-rust-implementation-per-component-kind.md) | One Rust implementation per component kind; BDS-exact loader | 2026-10-24 | accepted | entities Q3, §4.7 |
| [0026](0026-bedrock-features-from-the-bds-install.md) | Bedrock features from the BDS install | 2026-10-24 | accepted | WD1 |
| [0027](0027-port-bds-surface-builders.md) | Port BDS surface builders | 2026-10-24 | accepted | WD2 |
| [0028](0028-decode-worldgen-data-at-startup.md) | Decode worldgen data at startup | 2026-10-24 | superseded by 0017 | WD3 |
| [0029](0029-statistical-decoration-first.md) | Statistical decoration first | 2026-10-24 | accepted | WD4 |
| [0030](0030-use-26x-world-clocks.md) | Sync time with 26.x world clocks | 2026-10-24 | accepted | WD5 |
| [0031](0031-parallel-chunk-generation-is-allowed.md) | Parallel chunk generation is allowed | 2026-10-24 | accepted | world §1.3 |
| [0032](0032-two-worldgen-numeric-backends.md) | Two worldgen numeric backends | 2026-10-27 | superseded by 0053 | |
| [0033](0033-persist-block-states-by-name.md) | Save block states on disk by name and states | 2026-11-04 | accepted | |
| [0034](0034-bound-the-java-native-session.md) | Bound the Java-style native session without changing its output | 2026-11-05 | proposed | |
| [0035](0035-disable-a-plugin-after-it-traps.md) | Disable a plugin after it traps | 2026-11-05 | accepted | |
| [0036](0036-run-a-command-before-its-players-later-inputs.md) | Run a command before the inputs its player sent after it | 2026-11-10 | superseded by 0045 | |
| [0037](0037-keep-level-data-in-bds-layout.md) | Keep level data in BDS's layout and never replace unreadable level data | 2026-11-10 | accepted | |
| [0038](0038-store-players-as-bds-player-records.md) | Store players as BDS's player records, starting with reading them | 2026-11-10 | accepted | |
| [0039](0039-fail-the-column-on-damaged-sub-chunks.md) | Fail the column load on damaged sub-chunk data | 2026-11-10 | accepted | |
| [0040](0040-judge-player-movement-with-a-shared-simulation.md) | Judge player movement with a simulation shared with the measuring client | 2026-11-11 | proposed | |
| [0041](0041-run-redstone-as-a-two-tick-circuit-update.md) | Run redstone as one circuit update every other tick, in BDS's phases | 2026-11-10 | accepted | |
| [0042](0042-one-effect-system-for-mobs-and-players.md) | One status effect system for mobs and players | 2026-11-11 | accepted | |
| [0044](0044-send-pre-start-game-roster-packets-before-start-game.md) | Send the roster packets BDS sends before StartGame before it | 2026-11-11 | accepted | |
| [0045](0045-apply-client-packets-in-bds-network-and-player-passes.md) | Apply client packets in BDS's network pass and player pass | 2026-11-11 | accepted | |
| [0046](0046-resolve-a-pvp-hit-with-the-attacker-state-passed-in.md) | Resolve a PvP hit with the attacker's state passed in, from before its first input of the tick | 2026-11-11 | superseded by 0155 | |
| [0048](0048-write-item-nbt-in-bds-key-order.md) | Write item NBT in BDS's key order | 2026-11-12 | proposed | |
| [0050](0050-move-pistons-from-the-circuit-update.md) | Move pistons from the circuit update, with measured per-block movement | 2026-11-11 | proposed | |
| [0051](0051-tick-liquids-per-chunk-in-a-random-chunk-order.md) | Tick liquids per chunk in a random chunk order | 2026-11-11 | proposed | |
| [0052](0052-generate-one-enchantment-type.md) | Generate one canonical Enchantment type from source-attributed data | 2026-11-12 | accepted | |
| [0053](0053-bedrock-terrain-uses-java-exact-noise.md) | Bedrock-style terrain uses the Java-exact noise backend | 2026-11-12 | accepted | |
| [0054](0054-measure-bds-movement-through-a-far-reporting-client.md) | Measure BDS's own movement with a client that reports a far position | 2026-11-12 | proposed | |
| [0056](0056-guarded-block-breaking.md) | Guard survival block breaking by default, keep BDS's breaking as an option | 2026-11-12 | accepted | |
| [0058](0058-refuse-execute-chains-deeper-than-bds-survives.md) | Refuse `/execute` chains deeper than BDS survives | 2026-11-12 | accepted | |
| [0059](0059-infested-blocks-are-a-measured-table.md) | Infested blocks are a measured table | 2026-11-12 | proposed | |
| [0060](0060-validate-the-movement-harness-against-bds-itself.md) | Validate the movement harness against BDS itself | 2026-11-12 | proposed | |
| [0061](0061-wall-climbers-head-straight-for-an-unreachable-goal.md) | Wall climbers head straight for an unreachable goal | 2026-11-12 | proposed | |
| [0062](0062-hopping-mobs-move-through-a-hop-control.md) | Hopping mobs move through a hop control, not the path follower | 2026-11-12 | proposed | |
| [0063](0063-move-actors-with-measured-piston-pushes.md) | Move actors with measured piston pushes, not moving-block collision | 2026-11-12 | proposed | |
| [0064](0064-refuse-oversized-serverbound-packets-in-the-network-task.md) | Refuse the serverbound packets BDS refuses in the network task | 2026-11-12 | proposed | |
| [0065](0065-swimming-mobs-follow-a-pulled-swim-path.md) | Swimming mobs follow a pulled swim path with no gravity | 2026-11-12 | proposed | |
| [0066](0066-the-enderman-carries-blocks-in-its-main-hand.md) | The enderman carries blocks in its main hand | 2026-11-12 | proposed | |
| [0067](0067-find-movement-rules-from-random-seeds-and-probes.md) | Find movement rules from random seeds and targeted probes, and lay the fixtures out a tick a line | 2026-11-12 | proposed | |
| [0068](0068-stomp-is-a-melee-reach-judged-after-the-move.md) | The stomp attack is a reach of the one melee goal, judged after the move | 2026-11-12 | proposed | |
| [0069](0069-flyers-push-straight-at-their-point.md) | Float-navigating flyers push straight at their point, with no path and no gravity | 2026-11-12 | proposed | |
| [0070](0070-the-vex-flies-one-held-course.md) | The vex flies one held course, steered before its goals | 2026-11-13 | proposed | |
| [0071](0071-take-the-windows-runtime-sine-on-every-platform.md) | Take the Windows C runtime's sine on every platform, as rounded sines plus shipped exceptions | 2026-11-16 | proposed | |
| [0072](0072-land-agent-work-through-review-and-a-ci-gate.md) | Land agent work through independent review and a CI gate | 2026-12-24 | accepted | |
| [0073](0073-autosave-in-budgeted-passes.md) | Autosave in passes that copy a few chunks per tick | 2026-12-24 | proposed | |
| [0074](0074-take-station-rules-from-captures-and-packs.md) | Take station rules from captures and packs, and name the values that are ours | 2026-12-24 | proposed | |
| [0075](0075-draw-enchanting-offers-from-the-players-seed.md) | Draw enchanting offers from the player's saved seed with the game's generator | 2026-12-24 | proposed | |
| [0076](0076-light-a-sub-chunk-when-someone-reads-near-it.md) | Light a sub-chunk when someone reads near it, and follow writes from a log | 2026-12-24 | proposed | |
| [0078](0078-bound-inbound-memory-by-decoded-size.md) | Charge inbound packets by the most memory they can decode to, before decoding them | 2026-12-24 | proposed | |
| [0082](0082-save-a-pets-owner-by-the-players-uuid.md) | Save a pet's owner by the player's UUID, beside BDS's owner id | 2026-12-24 | proposed | |
| [0086](0086-a-ridden-mob-is-moved-by-the-server.md) | A ridden mob is moved by the server, and riders are a relation between live actors | 2026-12-24 | proposed | |
| [0087](0087-grow-saplings-with-the-java-style-tree-features.md) | Grow saplings with the Java-style generator's tree features | 2026-12-24 | proposed | |
| [0089](0089-bound-what-a-dropped-shulker-box-carries.md) | Bound what a dropped shulker box carries, and spill the rest | 2026-12-24 | proposed | |
| [0094](0094-spawn-actors-without-a-living-body-as-projectiles.md) | Spawn actors without a living body the way projectiles are spawned | 2026-12-24 | proposed | |
| [0096](0096-show-viewers-the-servers-view-of-a-player.md) | Show viewers the server's view of a player, when its client reports a change | 2026-12-24 | accepted | |
| [0097](0097-compile-every-shipped-bedrock-feature.md) | Compile every shipped Bedrock feature, not only those the overworld reaches | 2026-12-24 | proposed | |
| [0101](0101-bound-what-a-steering-client-reports-of-its-boat.md) | Bound what a steering client reports of its boat, and move minecarts on the server alone | 2026-12-24 | superseded by 0148 | |
| [0102](0102-give-every-dimension-its-own-ecs-world.md) | Give every dimension its own ECS world, and carry the server-wide state into the one that runs | 2026-12-24 | proposed | |
| [0103](0103-know-villages-by-what-villagers-claim.md) | Know a village by the beds, job sites and bells its villagers claim | 2026-12-24 | proposed | |
| [0104](0104-step-a-driven-mount-once-a-server-tick.md) | A driven mount is stepped once a server tick, and a client that predicts it is corrected | 2026-12-24 | proposed | |
| [0109](0109-a-mounts-equipment-takes-its-first-slots.md) | A mount's equipment takes the first slots of its inventory, whatever its slots are numbered | 2026-12-24 | proposed | |
| [0110](0110-parity-first-then-speed-then-java-rules.md) | Reach BDS parity first, then optimise without changing behaviour, then add Java rules behind flags | 2026-12-24 | accepted | |
| [0111](0111-switch-exploits-off-by-default-never-allow-force-op.md) | Put each BDS exploit behind a switch that is off by default, and never offer one that gives permissions | 2026-12-24 | accepted | |
| [0112](0112-give-operator-rights-to-proven-accounts-only.md) | Give operator rights to proven accounts only, and only from the console | 2026-12-24 | proposed | |
| [0113](0113-lease-an-account-to-one-session.md) | Lease an account to one session, from before its record is read until its last save is written | 2026-12-24 | proposed | |
| [0114](0114-choose-rules-and-protection-not-single-switches.md) | Let a server choose its rules and its protection tier, not one switch per glitch | 2026-12-24 | accepted | |
| [0115](0115-hand-back-what-lies-in-a-closed-enchanting-table.md) | Hand back what lies in an enchanting table when its window closes, although BDS kept the sword | 2026-12-25 | proposed | |
| [0123](0123-draw-maps-on-the-server-from-native-colours.md) | Draw maps on the server, from the native colours of blocks | 2026-12-25 | proposed | |
| [0124](0124-give-stored-commands-a-level-of-their-own.md) | Give stored commands a level of their own, and let only operators in creative write them | 2026-12-25 | proposed | |
| [0125](0125-draw-lodestone-numbers-at-random.md) | Draw lodestone numbers at random until the world records hold the list | 2026-12-25 | proposed | |
| [0126](0126-take-old-names-from-dumps-of-the-game-upgrades.md) | Take old block and item names from dumps of the game's own upgrades | 2026-12-25 | proposed | |
| [0129](0129-let-villagers-carry-their-villages-memory.md) | Build a village from its villagers' claims, and let them carry its memory | 2026-12-25 | proposed | |
| [0131](0131-run-a-raid-in-memory-beside-its-village.md) | Run a raid in memory beside its village, with ordinary mobs as raiders | 2026-12-25 | proposed | |
| [0132](0132-the-built-exit-portal-decides-after-a-crash.md) | Let the exit portal that is built decide, when the record of the dragon fight and the chunks disagree | 2026-12-25 | proposed | |
| [0134](0134-keep-block-breaking-as-an-old-name.md) | Keep reading `block_breaking` as an old name of two exceptions | 2026-12-25 | proposed | |
| [0135](0135-bound-every-trust-by-the-copys-own-simulation.md) | Bound every trust by the copy's own simulation | 2026-12-25 | proposed | |
| [0136](0136-search-for-places-on-a-thread-of-its-own.md) | Search for structures and biomes on a thread of its own | 2026-12-25 | proposed | |
| [0138](0138-count-a-row-as-finished-only-when-it-was-checked.md) | Count a parity row as finished only when it was checked, and let a row prove that it needs no recording | 2026-12-25 | proposed | |
| [0140](0140-search-for-sky-light-from-the-side.md) | Search for sky light from the side when it is read, and store only how low each column is lit | 2026-12-25 | proposed | |
| [0148](0148-row-a-boat-on-the-server-from-its-drivers-keys.md) | Row a boat on the server from its driver's keys, and take the place its client reports only within a tenth of a block | 2026-12-25 | proposed | |
| [0143](0143-name-a-bundles-container-by-its-stack-id.md) | Keep a bundle's items in its own data and name its container by the stack ID | 2026-12-25 | proposed | |
| [0145](0145-show-forms-as-the-clients-json-and-check-the-answers.md) | Let plugins show forms as the client's own JSON, and check every answer against the form | 2026-12-25 | accepted | |
| [0149](0149-take-what-bds-does-not-ship-from-the-java-version-of-its-age.md) | Take what BDS does not ship from the Java version of its age | 2026-12-25 | proposed | |
| [0151](0151-let-each-chunk-finish-its-block-work-before-the-next.md) | Let each chunk finish its block work before the next one starts, in one order all kinds of work share | 2026-12-25 | proposed | |
| [0152](0152-number-the-blocks-of-packs-beside-the-vanilla-palette.md) | Number the blocks of packs beside the vanilla palette, and keep what no pack defines | 2026-12-25 | proposed | |
| [0153](0153-keep-villages-in-the-records-of-bds-too.md) | Keep villages in the records of BDS too, beside what their villagers carry | 2026-12-25 | proposed | |
| [0160](0160-keep-the-queue-of-waiting-blocks-as-bds-does-and-bound-its-memory.md) | Keep the queue of waiting blocks as BDS keeps it, and pack what is over a million waits | 2026-12-25 | proposed | |
| [0154](0154-let-a-world-say-which-generator-made-it.md) | Let a world say which generator made it, and which version of it | 2026-12-25 | proposed | |
| [0155](0155-count-a-hurt-window-from-when-attacks-are-carried-out.md) | Count a hurt window between the ticks attacks are carried out in | 2026-12-25 | proposed | supersedes 0046 |
| [0156](0156-upgrade-old-worlds-with-the-public-schemas.md) | Upgrade old worlds with the public schemas, and keep the blocks nobody knows | 2026-12-25 | proposed | |
| [0158](0158-keep-only-small-derived-data-between-starts.md) | Keep only small derived data between starts | 2026-12-27 | proposed | |
| [0162](0162-take-over-a-bds-players-record-once-by-a-proven-id.md) | Take over a BDS player's record once, by an id that is proven | 2026-12-25 | proposed | |

Proposed records await the owner's approval; their work is an open OpenSpec change anyone can pick up.
