# Movement differential: BDS 1.26.51, unastar, bedsim, acacia-physics

- **bds**: BDS 1.26.51, runs col-r1-0, col-r1-1, col-r1-2, cols0-r1-0, cols2-r1-0, cols3-r1-0, crawl-r1-0, crawl-r1-1, diag-r1-0, diag-r1-1, diag-r1-2, diag-r1-4, diag-r2-3, edge-r1-0, edge-r1-1, fine-r1-0, heal-r1-0, heal-r1-1, heal-r1-2, keys-r1-0, knock-r1-0, look-r1-0, more-r1-0, more-r1-1, neg0-r1-0, neg1-r1-0, neg2-r1-0, pairs-r1-0, pitch-r1-0, swim-r1-0, tunnel-r1-0, water-r1-0 (reporting 3,3,3 off; neg0-r1-0, neg1-r1-0, neg2-r1-0 -5,-5,-4 off)
- **unastar**: unastar_rules::movement

| scenario | ticks | unastar = BDS |
|---|---|---|
| column_down_40 | 150 | equal |
| column_down_40_jump | 65 | equal |
| column_down_40_sneak | 65 | equal |
| column_down_fall_12 | 60 | equal |
| column_down_fall_20 | 60 | equal |
| column_down_fall_3 | 60 | equal |
| column_down_fall_7_3 | 60 | equal |
| column_down_under_stone | 30 | equal |
| column_down_under_trapdoor_open_fall | 50 | equal |
| column_launch_deep | 70 | differs t45 position.y |
| column_launch_top | 70 | differs t45 position.y |
| column_up_40 | 160 | equal |
| column_up_40_jump | 80 | equal |
| column_up_40_sneak | 80 | equal |
| column_up_fall_12 | 70 | equal |
| column_up_fall_20 | 70 | equal |
| column_up_fall_3 | 70 | equal |
| column_up_fall_7_3 | 70 | equal |
| column_up_under_slab_bottom | 40 | equal |
| column_up_under_slab_top | 40 | equal |
| column_up_under_stone | 40 | equal |
| column_up_under_trapdoor_open | 40 | equal |
| column_up_under_trapdoor_shut_high | 40 | equal |
| column_up_under_trapdoor_shut_low | 40 | equal |
| columns_four_down | 60 | equal |
| columns_four_up | 50 | equal |
| columns_two_down | 70 | equal |
| columns_two_up | 60 | equal |
| columns_up_and_down | 50 | equal |
| crawl_block_overhead | 45 | equal |
| crawl_claimed_in_the_open | 40 | equal |
| crawl_exit_slow | 53 | differs t9 position.z |
| crawl_idle | 30 | equal |
| crawl_jump | 68 | differs t9 position.y |
| crawl_sneak_out | 73 | equal |
| crawl_sprint_out | 63 | differs t9 position.z |
| crawl_under_slab | 103 | differs t9 position.z |
| crawl_walk_in | 28 | equal |
| crawl_walk_out | 63 | differs t9 position.z |
| current_drop_air | 30 | equal |
| current_drop_air_dry | 30 | equal |
| current_drop_air_flowing | 30 | equal |
| current_drop_gate | 30 | differs t1 position.x |
| current_drop_gate_last | 30 | differs t1 position.x |
| current_drop_sign | 30 | differs t1 position.x |
| current_drop_sign_dry | 30 | equal |
| current_drop_sign_last | 30 | differs t1 position.x |
| current_drop_trapdoor | 30 | equal |
| diagonal_claimed_a_norm | 48 | equal |
| diagonal_claimed_b_analog_raw_full | 48 | equal |
| diagonal_claimed_b_raw_full | 48 | equal |
| diagonal_claimed_c_full | 48 | equal |
| diagonal_claimed_full_no_analog | 48 | equal |
| diagonal_claimed_no_analog | 48 | equal |
| diagonal_jump_a_norm | 48 | equal |
| diagonal_jump_b_analog_raw_full | 48 | equal |
| diagonal_jump_b_raw_full | 48 | equal |
| diagonal_jump_c_full | 48 | equal |
| diagonal_jump_full_no_analog | 48 | equal |
| diagonal_jump_no_analog | 48 | equal |
| diagonal_key_only_a_norm | 48 | equal |
| diagonal_key_only_b_analog_raw_full | 48 | equal |
| diagonal_key_only_b_raw_full | 48 | equal |
| diagonal_key_only_c_full | 48 | equal |
| diagonal_key_only_full_no_analog | 48 | equal |
| diagonal_key_only_no_analog | 48 | equal |
| diagonal_right_a_norm | 48 | equal |
| diagonal_swim_a_norm | 40 | equal |
| diagonal_swim_b_analog_raw_full | 40 | equal |
| diagonal_swim_b_raw_full | 40 | equal |
| diagonal_swim_c_full | 40 | equal |
| diagonal_swim_full_no_analog | 40 | equal |
| diagonal_swim_no_analog | 40 | equal |
| diagonal_swim_turn_a_norm | 52 | equal |
| diagonal_swim_turn_b_analog_raw_full | 52 | equal |
| diagonal_swim_turn_b_raw_full | 52 | equal |
| diagonal_swim_turn_c_full | 52 | equal |
| diagonal_swim_turn_full_no_analog | 52 | equal |
| diagonal_swim_turn_no_analog | 52 | equal |
| diagonal_tap_a_norm | 39 | equal |
| diagonal_tap_b_analog_raw_full | 39 | equal |
| diagonal_tap_b_raw_full | 39 | equal |
| diagonal_tap_c_full | 39 | equal |
| diagonal_tap_full_no_analog | 39 | equal |
| diagonal_tap_no_analog | 39 | equal |
| diagonal_tap_straight | 39 | equal |
| diagonal_turn_a_norm | 60 | equal |
| diagonal_turn_b_analog_raw_full | 60 | equal |
| diagonal_turn_b_raw_full | 60 | equal |
| diagonal_turn_c_full | 60 | equal |
| diagonal_turn_full_no_analog | 60 | equal |
| diagonal_turn_no_analog | 60 | equal |
| diagonal_walk_a_norm | 28 | equal |
| diagonal_walk_b_analog_raw_full | 28 | equal |
| diagonal_walk_b_raw_full | 28 | equal |
| diagonal_walk_c_full | 28 | equal |
| diagonal_walk_full_no_analog | 28 | equal |
| diagonal_walk_no_analog | 28 | equal |
| fall_bed_10 | 60 | equal |
| fall_bed_12 | 65 | equal |
| fall_bed_15 | 70 | equal |
| fall_bed_20 | 80 | equal |
| fall_bed_25 | 90 | equal |
| fall_bed_3 | 30 | equal |
| fall_bed_30 | 95 | equal |
| fall_bed_40 | 110 | equal |
| fall_bed_5 | 40 | equal |
| fall_bed_50 | 120 | equal |
| fall_bed_60 | 130 | equal |
| fall_bed_8 | 50 | equal |
| fall_hay_10 | 25 | equal |
| fall_hay_30 | 40 | equal |
| fall_hay_60 | 55 | equal |
| fall_honey_10 | 25 | equal |
| fall_honey_30 | 40 | equal |
| fall_honey_60 | 55 | equal |
| fall_slime_10 | 45 | equal |
| fall_slime_30 | 80 | equal |
| fall_slime_60 | 110 | equal |
| fall_slime_floor_19 | 60 | equal |
| fall_slime_floor_25 | 70 | equal |
| fall_slime_floor_40 | 90 | equal |
| fall_slime_under_water_1 | 50 | equal |
| fall_slime_under_water_2 | 50 | differs t26 position.y |
| fall_stone_10 | 25 | equal |
| fall_stone_20 | 35 | equal |
| fall_stone_30 | 40 | equal |
| falling_water_jump | 50 | differs t6 position.y |
| falling_water_open | 50 | differs t1 position.y |
| falling_water_sink | 60 | differs t1 position.y |
| key_left_no_analog | 28 | differs t9 position.x |
| key_left_with_analog | 28 | equal |
| key_up_down_no_analog | 28 | differs t9 position.z |
| key_up_left_no_vector | 28 | differs t9 position.x |
| key_up_no_vector | 28 | differs t9 position.z |
| lava_current_stand | 40 | differs t1 position.z |
| mixed_bed_stonecutter_off | 35 | equal |
| mixed_bed_stonecutter_on | 35 | equal |
| mixed_slime_stone_off | 35 | equal |
| mixed_slime_stone_on | 35 | equal |
| move_diagonal_no_analog_slant | 28 | differs t9 position.x |
| pitch_120_swim | 45 | equal |
| pitch_m120_swim | 45 | equal |
| share_jump_keep | 96 | equal |
| share_keep_all_0 | 104 | equal |
| share_keep_all_1 | 104 | equal |
| share_keep_analog_0 | 104 | differs t17 position.z |
| share_keep_analog_1 | 104 | differs t17 position.z |
| share_keep_move_1 | 104 | differs t17 position.z |
| share_keep_move_no_analog_0 | 104 | differs t17 position.z |
| share_keep_move_no_analog_1 | 104 | differs t17 position.z |
| share_keep_raw_1 | 104 | equal |
| share_keep_slant | 86 | equal |
| share_start_claimed_all_0 | 128 | equal |
| share_start_claimed_all_1 | 128 | equal |
| share_start_claimed_analog_0 | 128 | differs t9 position.z |
| share_start_claimed_analog_1 | 128 | differs t9 position.z |
| share_start_claimed_move_1 | 128 | differs t9 position.z |
| share_start_claimed_move_no_analog_0 | 128 | differs t9 position.z |
| share_start_claimed_move_no_analog_1 | 128 | differs t9 position.z |
| share_start_claimed_raw_1 | 128 | equal |
| share_start_claimed_slant | 128 | equal |
| share_start_key_only_all_0 | 128 | equal |
| share_start_key_only_all_1 | 128 | equal |
| share_start_key_only_analog_0 | 128 | differs t9 position.z |
| share_start_key_only_analog_1 | 128 | differs t9 position.z |
| share_start_key_only_move_1 | 128 | differs t9 position.z |
| share_start_key_only_move_no_analog_0 | 128 | differs t9 position.z |
| share_start_key_only_move_no_analog_1 | 128 | differs t9 position.z |
| share_start_key_only_raw_1 | 128 | equal |
| share_start_key_only_slant | 128 | equal |
| share_swim_keep | 85 | equal |
| share_tap_0 | 104 | equal |
| share_tap_1 | 104 | equal |
| slow_fall_bed_15 | 110 | equal |
| slow_fall_bed_5 | 60 | equal |
| slow_fall_slime_15 | 110 | equal |
| slow_fall_slime_5 | 60 | equal |
| sprint_by_claim | 40 | equal |
| sprint_by_sprinting | 40 | equal |
| sprint_never_claimed | 40 | equal |
| surface_breach_d3_then_p0 | 90 | equal |
| surface_breach_d3_then_p30 | 90 | equal |
| surface_breach_d3_then_pm70 | 90 | equal |
| surface_breach_d4_then_p0 | 90 | equal |
| surface_breach_d4_then_p30 | 90 | equal |
| surface_breach_d4_then_pm70 | 90 | equal |
| surface_edge_p20x20_p60x2 | 47 | equal |
| surface_edge_p20x20_p75x2 | 47 | equal |
| surface_edge_p20x21_p60x1 | 47 | equal |
| surface_edge_p25x16_p60x2 | 43 | equal |
| surface_edge_p25x18_p60x1 | 44 | equal |
| surface_edge_p25x18_p75x1 | 44 | equal |
| surface_edge_p30 | 42 | equal |
| surface_edge_p30_75 | 41 | equal |
| surface_edge_p31 | 41 | equal |
| surface_edge_p31_25 | 41 | equal |
| surface_edge_p31_5 | 41 | equal |
| surface_edge_p31_75 | 41 | equal |
| surface_edge_p32 | 41 | equal |
| surface_edge_p32_25 | 41 | equal |
| surface_edge_p32_5 | 41 | equal |
| surface_edge_p33_5 | 40 | equal |
| surface_edge_p33_75 | 40 | equal |
| surface_edge_p34 | 40 | equal |
| surface_edge_p34_25 | 40 | equal |
| surface_edge_p34_5 | 40 | equal |
| surface_edge_p34_75 | 40 | equal |
| surface_edge_p35 | 40 | equal |
| surface_edge_p60x6_p25x7 | 38 | equal |
| surface_edge_p60x8_p25x4 | 37 | equal |
| surface_edge_p60x9_p20x2 | 36 | equal |
| surface_edge_p75x7_p25x4 | 36 | equal |
| surface_hold_knocked | 81 | equal |
| surface_hold_then_jump | 71 | equal |
| surface_hold_then_p0 | 76 | equal |
| surface_hold_then_p30 | 76 | equal |
| surface_hold_then_p45 | 76 | equal |
| surface_hold_then_p75 | 76 | equal |
| surface_hold_then_pm10 | 76 | equal |
| surface_hold_then_pm80 | 76 | equal |
| surface_hold_then_pm90 | 76 | equal |
| surface_look_b20_p60_at0 | 49 | equal |
| surface_look_b20_p60_at1 | 43 | equal |
| surface_look_b20_p60_at12 | 48 | equal |
| surface_look_b20_p60_at2 | 48 | equal |
| surface_look_b20_p60_at23 | 42 | equal |
| surface_look_b20_p60_at3 | 48 | equal |
| surface_look_b40_p20_at0 | 34 | equal |
| surface_look_b40_p20_at1 | 34 | equal |
| surface_look_b40_p20_at12 | 40 | equal |
| surface_look_b40_p20_at2 | 34 | equal |
| surface_look_b40_p20_at23 | 40 | equal |
| surface_look_b40_p20_at3 | 40 | equal |
| surface_look_s326 | 36 | equal |
| surface_look_s327 | 36 | equal |
| surface_look_s3271 | 36 | equal |
| surface_look_s3272 | 36 | equal |
| surface_look_s3273 | 36 | equal |
| surface_look_s3274 | 36 | equal |
| surface_look_s3275 | 36 | equal |
| surface_look_s3276 | 36 | equal |
| surface_look_s3277 | 36 | equal |
| surface_look_s3278 | 36 | equal |
| surface_look_s3279 | 36 | equal |
| surface_look_s328 | 36 | equal |
| surface_look_s329 | 36 | equal |
| surface_look_s330 | 36 | equal |
| surface_look_s331 | 36 | equal |
| surface_look_s332 | 36 | equal |
| surface_look_s333 | 36 | equal |
| surface_look_s334 | 36 | equal |
| swim_jump_p0 | 60 | equal |
| swim_jump_p20 | 60 | equal |
| swim_jump_p45 | 60 | equal |
| swim_jump_p75 | 60 | equal |
| swim_jump_pm20 | 60 | equal |
| swim_jump_pm45 | 60 | equal |
| swim_jump_pm75 | 60 | equal |
| swim_sneak_p0 | 60 | equal |
| swim_sneak_p45 | 60 | equal |
| swim_sneak_p75 | 60 | equal |
| swim_sneak_pm45 | 60 | equal |
| swim_sneak_pm75 | 60 | equal |
| tunnel_swim_keys_let_go | 137 | differs t49 velocity.y |
| tunnel_swim_sprint_let_go | 114 | differs t99 position.z |
| tunnel_swim_through | 75 | differs t66 velocity.y |
| vector_analog_sideways | 28 | differs t9 position.x |
| vector_only_analog | 28 | differs t9 position.z |
| vector_only_analog_claimed | 28 | differs t9 position.z |
| vector_only_move | 28 | equal |
| vector_only_move_analog | 28 | equal |
| vector_only_move_raw | 28 | equal |
| vector_only_raw | 28 | equal |
| water_jump_held | 50 | equal |
| water_sneak_held | 50 | equal |
| **equal** | 276 | 234 |

## Divergences

- `column_launch_deep` unastar vs bds: first tick 45 position.y: 102.77501 vs 103.42001 (diff 0.645, 84542 ULP); 26 of 70 ticks differ; largest tick 49 position.y: 104.35081 vs 106.015625 (diff 1.66, 218211 ULP)
- `column_launch_top` unastar vs bds: first tick 45 position.y: 102.71501 vs 104.42001 (diff 1.71, 223478 ULP); 26 of 70 ticks differ; largest tick 61 position.y: 102.70903 vs 115.65315 (diff 12.9, 1696612 ULP)
- `crawl_exit_slow` unastar vs bds: first tick 9 position.z: 13.2098 vs 13.20294 (diff 0.00686, 7193 ULP); 45 of 53 ticks differ; largest tick 41 position.z: 13.88637 vs 13.625893 (diff 0.26, 273130 ULP)
- `crawl_jump` unastar vs bds: first tick 9 position.y: 102.02001 vs 101.62001 (diff 0.4, 52429 ULP); 54 of 68 ticks differ; largest tick 63 position.z: 19.379353 vs 14.538382 (diff 4.84, 3304372 ULP)
- `crawl_sprint_out` unastar vs bds: first tick 9 position.z: 11.3274 vs 11.2294 (diff 0.098, 102761 ULP); 55 of 63 ticks differ; largest tick 62 position.z: 25.200848 vs 17.645775 (diff 7.56, 3961034 ULP)
- `crawl_under_slab` unastar vs bds: first tick 9 position.z: 7.298 vs 7.2293997 (diff 0.0686, 143865 ULP); 95 of 103 ticks differ; largest tick 103 position.z: 17.850826 vs 14.375524 (diff 3.48, 2673753 ULP)
- `crawl_walk_out` unastar vs bds: first tick 9 position.z: 11.297999 vs 11.2294 (diff 0.0686, 71932 ULP); 55 of 63 ticks differ; largest tick 63 position.z: 21.98034 vs 16.691805 (diff 5.29, 2772715 ULP)
- `current_drop_gate` unastar vs bds: first tick 1 position.x: 0.52599734 vs 0.5 (diff 0.026, 436163 ULP); 30 of 30 ticks differ; largest tick 30 position.z: 8.7 vs 10.390259 (diff 1.69, 1772365 ULP)
- `current_drop_gate_last` unastar vs bds: first tick 1 position.x: 0.519799 vs 0.5 (diff 0.0198, 332172 ULP); 30 of 30 ticks differ; largest tick 30 position.x: 1.6094896 vs 0.5 (diff 1.11, 13501377 ULP)
- `current_drop_sign` unastar vs bds: first tick 1 position.x: 0.52599734 vs 0.5 (diff 0.026, 436163 ULP); 30 of 30 ticks differ; largest tick 30 position.z: 8.7 vs 10.390259 (diff 1.69, 1772365 ULP)
- `current_drop_sign_last` unastar vs bds: first tick 1 position.x: 0.519799 vs 0.5 (diff 0.0198, 332172 ULP); 30 of 30 ticks differ; largest tick 30 position.x: 1.6094896 vs 0.5 (diff 1.11, 13501377 ULP)
- `fall_slime_under_water_2` unastar vs bds: first tick 26 position.y: 102.62001 vs 103.82399 (diff 1.2, 157808 ULP); 24 of 50 ticks differ; largest tick 36 position.y: 102.62001 vs 108.41807 (diff 5.8, 759963 ULP)
- `falling_water_jump` unastar vs bds: first tick 6 position.y: 101.655014 vs 101.641014 (diff 0.014, 1835 ULP); 45 of 50 ticks differ; largest tick 50 position.y: 108.79504 vs 105.92505 (diff 2.87, 376175 ULP)
- `falling_water_open` unastar vs bds: first tick 1 position.y: 111.62001 vs 111.59201 (diff 0.028, 3670 ULP); 50 of 50 ticks differ; largest tick 48 position.y: 110.544975 vs 109.98503 (diff 0.56, 73393 ULP)
- `falling_water_sink` unastar vs bds: first tick 1 position.y: 109.62001 vs 109.59201 (diff 0.028, 3670 ULP); 60 of 60 ticks differ; largest tick 60 position.y: 108.24496 vs 104.255 (diff 3.99, 522972 ULP)
- `key_left_no_analog` unastar vs bds: first tick 9 position.x: -0.5 vs -0.4099146 (diff 0.0901, 3022764 ULP); 20 of 28 ticks differ; largest tick 28 position.x: -0.5 vs 3.2298863 (diff 3.73, 2135864949 ULP)
- `key_up_down_no_analog` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.5 (diff 0.127, 267177 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -2.2251441 vs -7.5 (diff 5.27, 14784317 ULP)
- `key_up_left_no_vector` unastar vs bds: first tick 9 position.x: -0.5 vs -0.4099146 (diff 0.0901, 3022764 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -7.5 vs -3.7701132 (diff 3.73, 8304247 ULP)
- `key_up_no_vector` unastar vs bds: first tick 9 position.z: -7.5 vs -7.3726 (diff 0.127, 267177 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -7.5 vs -2.2251441 (diff 5.27, 14784317 ULP)
- `lava_current_stand` unastar vs bds: first tick 1 position.z: 6.5 vs 6.507 (diff 0.007, 14680 ULP); 40 of 40 ticks differ; largest tick 40 position.z: 6.5 vs 6.779999 (diff 0.28, 587200 ULP)
- `move_diagonal_no_analog_slant` unastar vs bds: first tick 9 position.x: -0.4750148 vs -0.4099146 (diff 0.0651, 2184400 ULP); 20 of 28 ticks differ; largest tick 28 position.x: 0.53448427 vs 3.2298863 (diff 2.7, 21357183 ULP)
- `share_keep_analog_0` unastar vs bds: first tick 17 position.z: -5.3104753 vs -5.3232155 (diff 0.0127, 26718 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 19.101727 vs 15.687312 (diff 3.41, 1954075 ULP)
- `share_keep_analog_1` unastar vs bds: first tick 17 position.z: -5.3104753 vs -5.3685894 (diff 0.0581, 121874 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 19.101727 vs 11.3152275 (diff 7.79, 6538538 ULP)
- `share_keep_move_1` unastar vs bds: first tick 17 position.z: -5.3685894 vs -5.3104753 (diff 0.0581, 121874 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 11.3152275 vs 19.101727 (diff 7.79, 6538538 ULP)
- `share_keep_move_no_analog_0` unastar vs bds: first tick 17 position.z: -5.3232155 vs -5.3104753 (diff 0.0127, 26718 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 15.687312 vs 19.101727 (diff 3.41, 1954075 ULP)
- `share_keep_move_no_analog_1` unastar vs bds: first tick 17 position.z: -5.3685894 vs -5.3104753 (diff 0.0581, 121874 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 11.3152275 vs 19.101727 (diff 7.79, 6538538 ULP)
- `share_start_claimed_analog_0` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.38534 (diff 0.0127, 26718 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs 3.3877542 (diff 2.58, 6698015 ULP)
- `share_start_claimed_analog_1` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.4099145 (diff 0.0373, 78254 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs -1.7558435 (diff 7.73, 2157954193 ULP)
- `share_start_claimed_move_1` unastar vs bds: first tick 9 position.z: -7.4099145 vs -7.3726 (diff 0.0373, 78254 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -1.7558435 vs 5.969371 (diff 7.73, 2157954193 ULP)
- `share_start_claimed_move_no_analog_0` unastar vs bds: first tick 9 position.z: -7.38534 vs -7.3726 (diff 0.0127, 26718 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 3.3877542 vs 5.969371 (diff 2.58, 6698015 ULP)
- `share_start_claimed_move_no_analog_1` unastar vs bds: first tick 9 position.z: -7.4099145 vs -7.3726 (diff 0.0373, 78254 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -1.7558435 vs 5.969371 (diff 7.73, 2157954193 ULP)
- `share_start_key_only_analog_0` unastar vs bds: first tick 9 position.z: -7.402 vs -7.4118 (diff 0.0098, 20552 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 2.8610556 vs 0.87519723 (diff 1.99, 14093980 ULP)
- `share_start_key_only_analog_1` unastar vs bds: first tick 9 position.z: -7.402 vs -7.4307036 (diff 0.0287, 60196 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 2.8610556 vs -2.1221685 (diff 4.98, 2151607589 ULP)
- `share_start_key_only_move_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.402 (diff 0.0287, 60196 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -2.1221685 vs 2.8610556 (diff 4.98, 2151607589 ULP)
- `share_start_key_only_move_no_analog_0` unastar vs bds: first tick 9 position.z: -7.4118 vs -7.402 (diff 0.0098, 20552 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 0.87519723 vs 2.8610556 (diff 1.99, 14093980 ULP)
- `share_start_key_only_move_no_analog_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.402 (diff 0.0287, 60196 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -2.1221685 vs 2.8610556 (diff 4.98, 2151607589 ULP)
- `tunnel_swim_keys_let_go` unastar vs bds: first tick 49 velocity.y: -0.005 vs 0 (diff 0.005, 1000593162 ULP); 89 of 137 ticks differ; largest tick 117 position.z: 14.4557085 vs 18.699999 (diff 4.24, 3034884 ULP)
- `tunnel_swim_sprint_let_go` unastar vs bds: first tick 99 position.z: 18.7 vs 18.699999 (diff 1.91e-06, 1 ULP); 16 of 114 ticks differ; largest tick 102 velocity.y: -0.005 vs 0 (diff 0.005, 1000593162 ULP)
- `tunnel_swim_through` unastar vs bds: first tick 66 velocity.y: -0.005 vs 0 (diff 0.005, 1000593162 ULP); 9 of 75 ticks differ; largest tick 75 position.z: 13.361276 vs 13.623298 (diff 0.262, 274750 ULP)
- `vector_analog_sideways` unastar vs bds: first tick 9 position.x: -0.5 vs -0.402 (diff 0.098, 3288334 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -2.2251441 vs -7.5 (diff 5.27, 14784317 ULP)
- `vector_only_analog` unastar vs bds: first tick 9 position.z: -7.5 vs -7.402 (diff 0.098, 205521 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -7.5 vs -3.4424179 (diff 4.06, 9678701 ULP)
- `vector_only_analog_claimed` unastar vs bds: first tick 9 position.z: -7.5 vs -7.3726 (diff 0.127, 267177 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -7.5 vs -2.2251441 (diff 5.27, 14784317 ULP)
