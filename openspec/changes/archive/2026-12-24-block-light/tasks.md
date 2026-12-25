# Tasks

## 1. Data

- [x] 1.1 Embed emission and dampening of every state; verify `every_state_is_measured_and_first_states_match_the_block_rows`

## 2. Light

- [x] 2.1 Log the cells whose light changed in loaded chunks (`LightLog`)
- [x] 2.2 The light field and its reads; verify with the tests of `world/light/tests.rs`
- [x] 2.3 `light_bench` example

## 3. Readers

- [x] 3.1 Natural spawning and the native spawn check; verify `torches_keep_zombies_from_spawning_in_the_dark`
- [x] 3.2 Daylight burning and `behavior.flee_sun`
- [x] 3.3 Crops and grass; verify `crops_grow_and_grass_spreads_only_in_light`, `wheat_in_a_dark_room_grows_by_torchlight`

## 4. Record

- [x] 4.1 Decision 0076, parity rows, research table, READMEs; verify `parity check`
