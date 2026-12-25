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
| crawl_sneak_out | 73 | differs t17 position.z |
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
| diagonal_claimed_a_norm | 48 | differs t9 position.x |
| diagonal_claimed_b_analog_raw_full | 48 | differs t9 position.x |
| diagonal_claimed_b_raw_full | 48 | differs t9 position.x |
| diagonal_claimed_c_full | 48 | equal |
| diagonal_claimed_full_no_analog | 48 | equal |
| diagonal_claimed_no_analog | 48 | differs t9 position.x |
| diagonal_jump_a_norm | 48 | differs t9 position.x |
| diagonal_jump_b_analog_raw_full | 48 | differs t9 position.x |
| diagonal_jump_b_raw_full | 48 | differs t9 position.x |
| diagonal_jump_c_full | 48 | equal |
| diagonal_jump_full_no_analog | 48 | equal |
| diagonal_jump_no_analog | 48 | differs t9 position.x |
| diagonal_key_only_a_norm | 48 | equal |
| diagonal_key_only_b_analog_raw_full | 48 | equal |
| diagonal_key_only_b_raw_full | 48 | equal |
| diagonal_key_only_c_full | 48 | differs t9 position.x |
| diagonal_key_only_full_no_analog | 48 | differs t9 position.x |
| diagonal_key_only_no_analog | 48 | equal |
| diagonal_right_a_norm | 48 | differs t9 position.x |
| diagonal_swim_a_norm | 40 | differs t6 position.y |
| diagonal_swim_b_analog_raw_full | 40 | differs t6 position.y |
| diagonal_swim_b_raw_full | 40 | differs t6 position.y |
| diagonal_swim_c_full | 40 | equal |
| diagonal_swim_full_no_analog | 40 | equal |
| diagonal_swim_no_analog | 40 | differs t6 position.y |
| diagonal_swim_turn_a_norm | 52 | differs t18 position.y |
| diagonal_swim_turn_b_analog_raw_full | 52 | differs t18 position.y |
| diagonal_swim_turn_b_raw_full | 52 | differs t18 position.y |
| diagonal_swim_turn_c_full | 52 | equal |
| diagonal_swim_turn_full_no_analog | 52 | equal |
| diagonal_swim_turn_no_analog | 52 | differs t18 position.y |
| diagonal_tap_a_norm | 39 | differs t15 position.x |
| diagonal_tap_b_analog_raw_full | 39 | differs t15 position.x |
| diagonal_tap_b_raw_full | 39 | differs t15 position.x |
| diagonal_tap_c_full | 39 | equal |
| diagonal_tap_full_no_analog | 39 | equal |
| diagonal_tap_no_analog | 39 | differs t15 position.x |
| diagonal_tap_straight | 39 | equal |
| diagonal_turn_a_norm | 60 | differs t21 position.x |
| diagonal_turn_b_analog_raw_full | 60 | differs t21 position.x |
| diagonal_turn_b_raw_full | 60 | differs t21 position.x |
| diagonal_turn_c_full | 60 | equal |
| diagonal_turn_full_no_analog | 60 | equal |
| diagonal_turn_no_analog | 60 | differs t21 position.x |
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
| share_jump_keep | 96 | differs t39 position.z |
| share_keep_all_0 | 104 | differs t49 position.z |
| share_keep_all_1 | 104 | equal |
| share_keep_analog_0 | 104 | differs t17 position.z |
| share_keep_analog_1 | 104 | differs t17 position.z |
| share_keep_move_1 | 104 | differs t17 position.z |
| share_keep_move_no_analog_0 | 104 | differs t17 position.z |
| share_keep_move_no_analog_1 | 104 | differs t17 position.z |
| share_keep_raw_1 | 104 | equal |
| share_keep_slant | 86 | differs t15 position.x |
| share_start_claimed_all_0 | 128 | differs t69 position.z |
| share_start_claimed_all_1 | 128 | differs t9 position.z |
| share_start_claimed_analog_0 | 128 | differs t9 position.z |
| share_start_claimed_analog_1 | 128 | differs t9 position.z |
| share_start_claimed_move_1 | 128 | differs t9 position.z |
| share_start_claimed_move_no_analog_0 | 128 | differs t9 position.z |
| share_start_claimed_move_no_analog_1 | 128 | differs t9 position.z |
| share_start_claimed_raw_1 | 128 | equal |
| share_start_claimed_slant | 128 | differs t9 position.x |
| share_start_key_only_all_0 | 128 | differs t9 position.z |
| share_start_key_only_all_1 | 128 | equal |
| share_start_key_only_analog_0 | 128 | differs t9 position.z |
| share_start_key_only_analog_1 | 128 | differs t9 position.z |
| share_start_key_only_move_1 | 128 | differs t9 position.z |
| share_start_key_only_move_no_analog_0 | 128 | differs t9 position.z |
| share_start_key_only_move_no_analog_1 | 128 | differs t9 position.z |
| share_start_key_only_raw_1 | 128 | differs t9 position.z |
| share_start_key_only_slant | 128 | differs t9 position.x |
| share_swim_keep | 85 | differs t30 velocity.y |
| share_tap_0 | 104 | differs t47 position.z |
| share_tap_1 | 104 | equal |
| slow_fall_bed_15 | 110 | equal |
| slow_fall_bed_5 | 60 | equal |
| slow_fall_slime_15 | 110 | equal |
| slow_fall_slime_5 | 60 | equal |
| sprint_by_claim | 40 | equal |
| sprint_by_sprinting | 40 | differs t9 position.z |
| sprint_never_claimed | 40 | differs t9 position.z |
| surface_breach_d3_then_p0 | 90 | differs t52 position.y |
| surface_breach_d3_then_p30 | 90 | differs t52 position.y |
| surface_breach_d3_then_pm70 | 90 | differs t52 position.y |
| surface_breach_d4_then_p0 | 90 | equal |
| surface_breach_d4_then_p30 | 90 | equal |
| surface_breach_d4_then_pm70 | 90 | differs t57 position.y |
| surface_edge_p20x20_p60x2 | 47 | differs t47 position.y |
| surface_edge_p20x20_p75x2 | 47 | equal |
| surface_edge_p20x21_p60x1 | 47 | differs t38 position.y |
| surface_edge_p25x16_p60x2 | 43 | differs t43 position.y |
| surface_edge_p25x18_p60x1 | 44 | differs t34 position.z |
| surface_edge_p25x18_p75x1 | 44 | differs t33 position.y |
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
| surface_edge_p34_5 | 40 | differs t40 position.y |
| surface_edge_p34_75 | 40 | differs t40 position.y |
| surface_edge_p35 | 40 | differs t40 position.y |
| surface_edge_p60x6_p25x7 | 38 | equal |
| surface_edge_p60x8_p25x4 | 37 | equal |
| surface_edge_p60x9_p20x2 | 36 | differs t25 position.y |
| surface_edge_p75x7_p25x4 | 36 | differs t25 position.y |
| surface_hold_knocked | 81 | differs t59 position.y |
| surface_hold_then_jump | 71 | equal |
| surface_hold_then_p0 | 76 | equal |
| surface_hold_then_p30 | 76 | differs t52 position.y |
| surface_hold_then_p45 | 76 | differs t52 position.y |
| surface_hold_then_p75 | 76 | differs t52 position.y |
| surface_hold_then_pm10 | 76 | equal |
| surface_hold_then_pm80 | 76 | differs t54 velocity.y |
| surface_hold_then_pm90 | 76 | differs t54 velocity.y |
| surface_look_b20_p60_at0 | 49 | differs t40 position.y |
| surface_look_b20_p60_at1 | 43 | differs t33 position.y |
| surface_look_b20_p60_at12 | 48 | differs t47 position.y |
| surface_look_b20_p60_at2 | 48 | differs t36 position.y |
| surface_look_b20_p60_at23 | 42 | differs t30 position.y |
| surface_look_b20_p60_at3 | 48 | equal |
| surface_look_b40_p20_at0 | 34 | differs t34 position.y |
| surface_look_b40_p20_at1 | 34 | differs t33 position.y |
| surface_look_b40_p20_at12 | 40 | differs t30 position.z |
| surface_look_b40_p20_at2 | 34 | differs t22 position.y |
| surface_look_b40_p20_at23 | 40 | differs t30 position.y |
| surface_look_b40_p20_at3 | 40 | differs t40 position.y |
| surface_look_s326 | 36 | equal |
| surface_look_s327 | 36 | equal |
| surface_look_s3271 | 36 | equal |
| surface_look_s3272 | 36 | equal |
| surface_look_s3273 | 36 | equal |
| surface_look_s3274 | 36 | equal |
| surface_look_s3275 | 36 | equal |
| surface_look_s3276 | 36 | equal |
| surface_look_s3277 | 36 | differs t24 position.y |
| surface_look_s3278 | 36 | differs t24 position.y |
| surface_look_s3279 | 36 | differs t24 position.y |
| surface_look_s328 | 36 | differs t24 position.y |
| surface_look_s329 | 36 | differs t24 position.y |
| surface_look_s330 | 36 | differs t24 position.y |
| surface_look_s331 | 36 | differs t24 position.y |
| surface_look_s332 | 36 | differs t35 position.y |
| surface_look_s333 | 36 | equal |
| surface_look_s334 | 36 | equal |
| swim_jump_p0 | 60 | differs t27 position.y |
| swim_jump_p20 | 60 | differs t26 position.y |
| swim_jump_p45 | 60 | differs t26 position.y |
| swim_jump_p75 | 60 | differs t26 position.y |
| swim_jump_pm20 | 60 | differs t26 position.y |
| swim_jump_pm45 | 60 | differs t26 position.y |
| swim_jump_pm75 | 60 | differs t26 position.y |
| swim_sneak_p0 | 60 | differs t26 position.z |
| swim_sneak_p45 | 60 | differs t26 position.y |
| swim_sneak_p75 | 60 | differs t26 position.y |
| swim_sneak_pm45 | 60 | differs t26 position.y |
| swim_sneak_pm75 | 60 | differs t26 position.y |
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
| **equal** | 276 | 142 |

## Divergences

- `column_launch_deep` unastar vs bds: first tick 45 position.y: 102.77501 vs 103.42001 (diff 0.645, 84542 ULP); 26 of 70 ticks differ; largest tick 49 position.y: 104.35081 vs 106.015625 (diff 1.66, 218211 ULP)
- `column_launch_top` unastar vs bds: first tick 45 position.y: 102.71501 vs 104.42001 (diff 1.71, 223478 ULP); 26 of 70 ticks differ; largest tick 61 position.y: 102.70903 vs 115.65315 (diff 12.9, 1696612 ULP)
- `crawl_exit_slow` unastar vs bds: first tick 9 position.z: 13.2098 vs 13.20294 (diff 0.00686, 7193 ULP); 45 of 53 ticks differ; largest tick 41 position.z: 13.88637 vs 13.625893 (diff 0.26, 273130 ULP)
- `crawl_jump` unastar vs bds: first tick 9 position.y: 102.04001 vs 101.62001 (diff 0.42, 55050 ULP); 60 of 68 ticks differ; largest tick 68 position.z: 11.7 vs 15.534725 (diff 3.83, 4021001 ULP)
- `crawl_sneak_out` unastar vs bds: first tick 17 position.z: 11.7 vs 11.705275 (diff 0.00527, 5531 ULP); 57 of 73 ticks differ; largest tick 73 position.z: 11.7 vs 15.08167 (diff 3.38, 3545938 ULP)
- `crawl_sprint_out` unastar vs bds: first tick 9 position.z: 11.3274 vs 11.2294 (diff 0.098, 102761 ULP); 55 of 63 ticks differ; largest tick 63 position.z: 11.7 vs 17.659393 (diff 5.96, 5378877 ULP)
- `crawl_under_slab` unastar vs bds: first tick 9 position.z: 7.298 vs 7.2293997 (diff 0.0686, 143865 ULP); 95 of 103 ticks differ; largest tick 103 position.z: 7.7 vs 14.375524 (diff 6.68, 7314367 ULP)
- `crawl_walk_out` unastar vs bds: first tick 9 position.z: 11.297999 vs 11.2294 (diff 0.0686, 71932 ULP); 55 of 63 ticks differ; largest tick 63 position.z: 11.7 vs 16.691805 (diff 4.99, 4871582 ULP)
- `current_drop_gate` unastar vs bds: first tick 1 position.x: 0.52599734 vs 0.5 (diff 0.026, 436163 ULP); 30 of 30 ticks differ; largest tick 30 position.z: 8.7 vs 10.390259 (diff 1.69, 1772365 ULP)
- `current_drop_gate_last` unastar vs bds: first tick 1 position.x: 0.519799 vs 0.5 (diff 0.0198, 332172 ULP); 30 of 30 ticks differ; largest tick 30 position.x: 1.6094896 vs 0.5 (diff 1.11, 13501377 ULP)
- `current_drop_sign` unastar vs bds: first tick 1 position.x: 0.52599734 vs 0.5 (diff 0.026, 436163 ULP); 30 of 30 ticks differ; largest tick 30 position.z: 8.7 vs 10.390259 (diff 1.69, 1772365 ULP)
- `current_drop_sign_last` unastar vs bds: first tick 1 position.x: 0.519799 vs 0.5 (diff 0.0198, 332172 ULP); 30 of 30 ticks differ; largest tick 30 position.x: 1.6094896 vs 0.5 (diff 1.11, 13501377 ULP)
- `diagonal_claimed_a_norm` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_claimed_b_analog_raw_full` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_claimed_b_raw_full` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_claimed_no_analog` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_jump_a_norm` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.z: -2.721327 vs 2.6975641 (diff 5.42, 2153434909 ULP)
- `diagonal_jump_b_analog_raw_full` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.z: -2.721327 vs 2.6975641 (diff 5.42, 2153434909 ULP)
- `diagonal_jump_b_raw_full` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.z: -2.721327 vs 2.6975641 (diff 5.42, 2153434909 ULP)
- `diagonal_jump_no_analog` unastar vs bds: first tick 9 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.z: -2.721327 vs 2.6975641 (diff 5.42, 2153434909 ULP)
- `diagonal_key_only_c_full` unastar vs bds: first tick 9 position.x: -7.4099145 vs -7.4307036 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: 0.19840598 vs -1.5781499 (diff 1.78, 2115316673 ULP)
- `diagonal_key_only_full_no_analog` unastar vs bds: first tick 9 position.x: -7.4099145 vs -7.4307036 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: 0.19840598 vs -1.5781499 (diff 1.78, 2115316673 ULP)
- `diagonal_right_a_norm` unastar vs bds: first tick 9 position.x: 7.4307036 vs 7.4099145 (diff 0.0208, 43598 ULP); 40 of 48 ticks differ; largest tick 48 position.x: 1.5781499 vs -0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_swim_a_norm` unastar vs bds: first tick 6 position.y: 104.56224 vs 104.56325 (diff 0.00101, 132 ULP); 35 of 40 ticks differ; largest tick 40 position.x: -3.3516963 vs -1.8653619 (diff 1.49, 6798851 ULP)
- `diagonal_swim_b_analog_raw_full` unastar vs bds: first tick 6 position.y: 104.56224 vs 104.56325 (diff 0.00101, 132 ULP); 35 of 40 ticks differ; largest tick 40 position.x: -3.3516963 vs -1.8653619 (diff 1.49, 6798851 ULP)
- `diagonal_swim_b_raw_full` unastar vs bds: first tick 6 position.y: 104.56224 vs 104.56325 (diff 0.00101, 132 ULP); 35 of 40 ticks differ; largest tick 40 position.x: -3.3516963 vs -1.8653619 (diff 1.49, 6798851 ULP)
- `diagonal_swim_no_analog` unastar vs bds: first tick 6 position.y: 104.56224 vs 104.56325 (diff 0.00101, 132 ULP); 35 of 40 ticks differ; largest tick 40 position.x: -3.3516963 vs -1.8653619 (diff 1.49, 6798851 ULP)
- `diagonal_swim_turn_a_norm` unastar vs bds: first tick 18 position.y: 104.51687 vs 104.5169 (diff 3.05e-05, 4 ULP); 35 of 52 ticks differ; largest tick 52 position.z: 7.4373317 vs 9.454951 (diff 2.02, 2705628 ULP)
- `diagonal_swim_turn_b_analog_raw_full` unastar vs bds: first tick 18 position.y: 104.51687 vs 104.5169 (diff 3.05e-05, 4 ULP); 35 of 52 ticks differ; largest tick 52 position.z: 7.4373317 vs 9.454951 (diff 2.02, 2705628 ULP)
- `diagonal_swim_turn_b_raw_full` unastar vs bds: first tick 18 position.y: 104.51687 vs 104.5169 (diff 3.05e-05, 4 ULP); 35 of 52 ticks differ; largest tick 52 position.z: 7.4373317 vs 9.454951 (diff 2.02, 2705628 ULP)
- `diagonal_swim_turn_no_analog` unastar vs bds: first tick 18 position.y: 104.51687 vs 104.5169 (diff 3.05e-05, 4 ULP); 35 of 52 ticks differ; largest tick 52 position.z: 7.4373317 vs 9.454951 (diff 2.02, 2705628 ULP)
- `diagonal_tap_a_norm` unastar vs bds: first tick 15 position.x: -6.986456 vs -6.965667 (diff 0.0208, 43598 ULP); 25 of 39 ticks differ; largest tick 39 position.x: -3.4097743 vs -2.320078 (diff 1.09, 4570518 ULP)
- `diagonal_tap_b_analog_raw_full` unastar vs bds: first tick 15 position.x: -6.986456 vs -6.965667 (diff 0.0208, 43598 ULP); 25 of 39 ticks differ; largest tick 39 position.x: -3.4097743 vs -2.320078 (diff 1.09, 4570518 ULP)
- `diagonal_tap_b_raw_full` unastar vs bds: first tick 15 position.x: -6.986456 vs -6.965667 (diff 0.0208, 43598 ULP); 25 of 39 ticks differ; largest tick 39 position.x: -3.4097743 vs -2.320078 (diff 1.09, 4570518 ULP)
- `diagonal_tap_no_analog` unastar vs bds: first tick 15 position.x: -6.986456 vs -6.965667 (diff 0.0208, 43598 ULP); 25 of 39 ticks differ; largest tick 39 position.x: -3.4097743 vs -2.320078 (diff 1.09, 4570518 ULP)
- `diagonal_turn_a_norm` unastar vs bds: first tick 21 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 60 ticks differ; largest tick 60 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_turn_b_analog_raw_full` unastar vs bds: first tick 21 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 60 ticks differ; largest tick 60 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_turn_b_raw_full` unastar vs bds: first tick 21 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 60 ticks differ; largest tick 60 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
- `diagonal_turn_no_analog` unastar vs bds: first tick 21 position.x: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 40 of 60 ticks differ; largest tick 60 position.x: -1.5781499 vs 0.19840598 (diff 1.78, 2115316673 ULP)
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
- `share_jump_keep` unastar vs bds: first tick 39 position.z: 1.1513622 vs 1.15552 (diff 0.00416, 34878 ULP); 58 of 96 ticks differ; largest tick 96 position.z: 11.735842 vs 13.234775 (diff 1.5, 1571745 ULP)
- `share_keep_all_0` unastar vs bds: first tick 49 position.z: 2.9407141 vs 2.962764 (diff 0.022, 92484 ULP); 56 of 104 ticks differ; largest tick 104 position.z: 14.564622 vs 15.687312 (diff 1.12, 1177226 ULP)
- `share_keep_analog_0` unastar vs bds: first tick 17 position.z: -5.3104753 vs -5.3232155 (diff 0.0127, 26718 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 19.101727 vs 15.687312 (diff 3.41, 1954075 ULP)
- `share_keep_analog_1` unastar vs bds: first tick 17 position.z: -5.3104753 vs -5.3685894 (diff 0.0581, 121874 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 19.101727 vs 11.3152275 (diff 7.79, 6538538 ULP)
- `share_keep_move_1` unastar vs bds: first tick 17 position.z: -5.3685894 vs -5.3104753 (diff 0.0581, 121874 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 11.3152275 vs 19.101727 (diff 7.79, 6538538 ULP)
- `share_keep_move_no_analog_0` unastar vs bds: first tick 17 position.z: -5.3232155 vs -5.3104753 (diff 0.0127, 26718 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 14.564622 vs 19.101727 (diff 4.54, 3131301 ULP)
- `share_keep_move_no_analog_1` unastar vs bds: first tick 17 position.z: -5.3685894 vs -5.3104753 (diff 0.0581, 121874 ULP); 88 of 104 ticks differ; largest tick 104 position.z: 11.3152275 vs 19.101727 (diff 7.79, 6538538 ULP)
- `share_keep_slant` unastar vs bds: first tick 15 position.x: -7.407635 vs -7.42895 (diff 0.0213, 44700 ULP); 72 of 86 ticks differ; largest tick 59 position.x: -2.6557496 vs -3.338366 (diff 0.683, 2863101 ULP)
- `share_start_claimed_all_0` unastar vs bds: first tick 69 position.z: -1.786918 vs -1.763398 (diff 0.0235, 197300 ULP); 60 of 128 ticks differ; largest tick 128 position.z: 2.1755307 vs 3.3877542 (diff 1.21, 5084434 ULP)
- `share_start_claimed_all_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.4099145 (diff 0.0208, 43598 ULP); 120 of 128 ticks differ; largest tick 100 position.z: -2.3017044 vs -1.9353794 (diff 0.366, 1807517 ULP)
- `share_start_claimed_analog_0` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.38534 (diff 0.0127, 26718 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs 3.3877542 (diff 2.58, 6698015 ULP)
- `share_start_claimed_analog_1` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.4099145 (diff 0.0373, 78254 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs -1.7558435 (diff 7.73, 2157954193 ULP)
- `share_start_claimed_move_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.3726 (diff 0.0581, 121852 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -2.1221685 vs 5.969371 (diff 8.09, 2160514738 ULP)
- `share_start_claimed_move_no_analog_0` unastar vs bds: first tick 9 position.z: -7.38534 vs -7.3726 (diff 0.0127, 26718 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 2.1755307 vs 5.969371 (diff 3.79, 11782449 ULP)
- `share_start_claimed_move_no_analog_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.3726 (diff 0.0581, 121852 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -2.1221685 vs 5.969371 (diff 8.09, 2160514738 ULP)
- `share_start_claimed_slant` unastar vs bds: first tick 9 position.x: -7.407635 vs -7.42895 (diff 0.0213, 44700 ULP); 120 of 128 ticks differ; largest tick 59 position.x: -2.7714658 vs -3.5515945 (diff 0.78, 3272097 ULP)
- `share_start_key_only_all_0` unastar vs bds: first tick 9 position.z: -7.38534 vs -7.4118 (diff 0.0265, 55490 ULP); 120 of 128 ticks differ; largest tick 116 position.z: 1.982502 vs 0.6821683 (diff 1.3, 13574155 ULP)
- `share_start_key_only_analog_0` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.4118 (diff 0.0392, 82208 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs 0.87519723 (diff 5.09, 23001129 ULP)
- `share_start_key_only_analog_1` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.4307036 (diff 0.0581, 121852 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs -2.1221685 (diff 8.09, 2160514738 ULP)
- `share_start_key_only_move_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.402 (diff 0.0287, 60196 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -2.1221685 vs 2.8610556 (diff 4.98, 2151607589 ULP)
- `share_start_key_only_move_no_analog_0` unastar vs bds: first tick 9 position.z: -7.38534 vs -7.402 (diff 0.0167, 34938 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 2.1755307 vs 2.8610556 (diff 0.686, 2875300 ULP)
- `share_start_key_only_move_no_analog_1` unastar vs bds: first tick 9 position.z: -7.4307036 vs -7.402 (diff 0.0287, 60196 ULP); 120 of 128 ticks differ; largest tick 128 position.z: -2.1221685 vs 2.8610556 (diff 4.98, 2151607589 ULP)
- `share_start_key_only_raw_1` unastar vs bds: first tick 9 position.z: -7.3726 vs -7.402 (diff 0.0294, 61656 ULP); 120 of 128 ticks differ; largest tick 128 position.z: 5.969371 vs 2.8610556 (diff 3.11, 8907149 ULP)
- `share_start_key_only_slant` unastar vs bds: first tick 9 position.x: -7.407635 vs -7.42895 (diff 0.0213, 44700 ULP); 120 of 128 ticks differ; largest tick 103 position.z: -0.42697307 vs -1.5218673 (diff 1.09, 15216725 ULP)
- `share_swim_keep` unastar vs bds: first tick 30 velocity.y: -0.0050143823 vs -1.3519544e-05 (diff 0.005, 71400880 ULP); 56 of 85 ticks differ; largest tick 85 position.z: 13.000771 vs 13.759424 (diff 0.759, 795506 ULP)
- `share_tap_0` unastar vs bds: first tick 47 position.z: -3.7433224 vs -3.7212722 (diff 0.0221, 92485 ULP); 58 of 104 ticks differ; largest tick 104 position.z: 0.42989016 vs 1.5621856 (diff 1.13, 15457059 ULP)
- `sprint_by_sprinting` unastar vs bds: first tick 9 position.z: -7.402 vs -7.3726 (diff 0.0294, 61656 ULP); 32 of 40 ticks differ; largest tick 40 position.z: -1.5427878 vs -0.06642905 (diff 1.48, 37580318 ULP)
- `sprint_never_claimed` unastar vs bds: first tick 9 position.z: -7.402 vs -7.3726 (diff 0.0294, 61656 ULP); 32 of 40 ticks differ; largest tick 40 position.z: -1.5427878 vs -0.06642905 (diff 1.48, 37580318 ULP)
- `surface_breach_d3_then_p0` unastar vs bds: first tick 52 position.y: 102.69475 vs 102.68499 (diff 0.00976, 1279 ULP); 39 of 90 ticks differ; largest tick 81 position.y: 102.231026 vs 102.17272 (diff 0.0583, 7642 ULP)
- `surface_breach_d3_then_p30` unastar vs bds: first tick 52 position.y: 102.65632 vs 102.68499 (diff 0.0287, 3758 ULP); 7 of 90 ticks differ; largest tick 58 position.y: 101.62901 vs 101.70951 (diff 0.0805, 10551 ULP)
- `surface_breach_d3_then_pm70` unastar vs bds: first tick 52 position.y: 102.75114 vs 102.68499 (diff 0.0661, 8670 ULP); 39 of 90 ticks differ; largest tick 86 position.y: 104.321884 vs 103.546875 (diff 0.775, 101582 ULP)
- `surface_breach_d4_then_pm70` unastar vs bds: first tick 57 position.y: 103.89957 vs 103.835815 (diff 0.0638, 8356 ULP); 34 of 90 ticks differ; largest tick 76 position.y: 104.43063 vs 105.49574 (diff 1.07, 139606 ULP)
- `surface_edge_p20x20_p60x2` unastar vs bds: first tick 47 position.y: 101.9058 vs 101.8469 (diff 0.0589, 7720 ULP); 1 of 47 ticks differ; largest tick 47 position.y: 101.9058 vs 101.8469 (diff 0.0589, 7720 ULP)
- `surface_edge_p20x21_p60x1` unastar vs bds: first tick 38 position.y: 103.221085 vs 103.21609 (diff 0.005, 655 ULP); 10 of 47 ticks differ; largest tick 47 position.y: 103.221085 vs 102.738716 (diff 0.482, 63225 ULP)
- `surface_edge_p25x16_p60x2` unastar vs bds: first tick 43 position.y: 101.918564 vs 101.85979 (diff 0.0588, 7704 ULP); 1 of 43 ticks differ; largest tick 43 position.y: 101.918564 vs 101.85979 (diff 0.0588, 7704 ULP)
- `surface_edge_p25x18_p60x1` unastar vs bds: first tick 34 position.z: 7.503086 vs 7.5030866 (diff 4.77e-07, 1 ULP); 11 of 44 ticks differ; largest tick 44 position.y: 103.28061 vs 102.43042 (diff 0.85, 111436 ULP)
- `surface_edge_p25x18_p75x1` unastar vs bds: first tick 33 position.y: 103.39411 vs 103.2866 (diff 0.108, 14092 ULP); 12 of 44 ticks differ; largest tick 43 position.y: 101.95391 vs 102.48973 (diff 0.536, 70231 ULP)
- `surface_edge_p34_5` unastar vs bds: first tick 40 position.y: 101.86206 vs 101.82111 (diff 0.0409, 5367 ULP); 1 of 40 ticks differ; largest tick 40 position.y: 101.86206 vs 101.82111 (diff 0.0409, 5367 ULP)
- `surface_edge_p34_75` unastar vs bds: first tick 40 position.y: 101.87804 vs 101.836876 (diff 0.0412, 5395 ULP); 1 of 40 ticks differ; largest tick 40 position.y: 101.87804 vs 101.836876 (diff 0.0412, 5395 ULP)
- `surface_edge_p35` unastar vs bds: first tick 40 position.y: 101.89355 vs 101.85219 (diff 0.0414, 5421 ULP); 1 of 40 ticks differ; largest tick 40 position.y: 101.89355 vs 101.85219 (diff 0.0414, 5421 ULP)
- `surface_edge_p60x9_p20x2` unastar vs bds: first tick 25 position.y: 103.34671 vs 103.23046 (diff 0.116, 15237 ULP); 12 of 36 ticks differ; largest tick 36 position.y: 101.87456 vs 103.23046 (diff 1.36, 177721 ULP)
- `surface_edge_p75x7_p25x4` unastar vs bds: first tick 25 position.y: 103.36544 vs 103.25815 (diff 0.107, 14063 ULP); 12 of 36 ticks differ; largest tick 36 position.y: 102.23096 vs 103.25815 (diff 1.03, 134636 ULP)
- `surface_hold_knocked` unastar vs bds: first tick 59 position.y: 102.75133 vs 102.70672 (diff 0.0446, 5847 ULP); 23 of 81 ticks differ; largest tick 80 position.y: 104.32419 vs 104.12573 (diff 0.198, 26012 ULP)
- `surface_hold_then_p30` unastar vs bds: first tick 52 position.y: 103.31244 vs 103.26994 (diff 0.0425, 5570 ULP); 25 of 76 ticks differ; largest tick 65 position.y: 103.31244 vs 101.62001 (diff 1.69, 221830 ULP)
- `surface_hold_then_p45` unastar vs bds: first tick 52 position.y: 103.31244 vs 103.252335 (diff 0.0601, 7878 ULP); 25 of 76 ticks differ; largest tick 62 position.y: 103.31244 vs 101.62001 (diff 1.69, 221830 ULP)
- `surface_hold_then_p75` unastar vs bds: first tick 52 position.y: 103.31244 vs 103.23034 (diff 0.0821, 10761 ULP); 25 of 76 ticks differ; largest tick 60 position.y: 103.31244 vs 101.62001 (diff 1.69, 221830 ULP)
- `surface_hold_then_pm80` unastar vs bds: first tick 54 velocity.y: 0 vs -0.005 (diff 0.005, 1000593162 ULP); 23 of 76 ticks differ; largest tick 71 position.y: 103.31244 vs 101.709175 (diff 1.6, 210143 ULP)
- `surface_hold_then_pm90` unastar vs bds: first tick 54 velocity.y: 0 vs -0.005 (diff 0.005, 1000593162 ULP); 23 of 76 ticks differ; largest tick 71 position.y: 103.31244 vs 101.709175 (diff 1.6, 210143 ULP)
- `surface_look_b20_p60_at0` unastar vs bds: first tick 40 position.y: 103.272255 vs 103.26726 (diff 0.005, 655 ULP); 10 of 49 ticks differ; largest tick 49 position.y: 103.272255 vs 102.422066 (diff 0.85, 111436 ULP)
- `surface_look_b20_p60_at1` unastar vs bds: first tick 33 position.y: 103.25696 vs 103.25196 (diff 0.005, 655 ULP); 11 of 43 ticks differ; largest tick 43 position.y: 103.25696 vs 102.359116 (diff 0.898, 117682 ULP)
- `surface_look_b20_p60_at12` unastar vs bds: first tick 47 position.y: 101.87435 vs 101.8469 (diff 0.0275, 3598 ULP); 2 of 48 ticks differ; largest tick 48 position.y: 101.828575 vs 101.74941 (diff 0.0792, 10376 ULP)
- `surface_look_b20_p60_at2` unastar vs bds: first tick 36 position.y: 103.24473 vs 103.329704 (diff 0.085, 11138 ULP); 13 of 48 ticks differ; largest tick 48 position.y: 103.24473 vs 101.98945 (diff 1.26, 164532 ULP)
- `surface_look_b20_p60_at23` unastar vs bds: first tick 30 position.y: 103.27089 vs 103.370056 (diff 0.0992, 12998 ULP); 13 of 42 ticks differ; largest tick 42 position.y: 103.27089 vs 102.11745 (diff 1.15, 151184 ULP)
- `surface_look_b40_p20_at0` unastar vs bds: first tick 34 position.y: 101.89589 vs 101.85161 (diff 0.0443, 5804 ULP); 1 of 34 ticks differ; largest tick 34 position.y: 101.89589 vs 101.85161 (diff 0.0443, 5804 ULP)
- `surface_look_b40_p20_at1` unastar vs bds: first tick 33 position.y: 101.86593 vs 101.82039 (diff 0.0455, 5969 ULP); 2 of 34 ticks differ; largest tick 34 position.y: 101.8513 vs 101.722374 (diff 0.129, 16899 ULP)
- `surface_look_b40_p20_at12` unastar vs bds: first tick 30 position.z: 6.762637 vs 6.7626367 (diff 4.77e-07, 1 ULP); 11 of 40 ticks differ; largest tick 40 position.y: 103.284546 vs 102.43436 (diff 0.85, 111436 ULP)
- `surface_look_b40_p20_at2` unastar vs bds: first tick 22 position.y: 103.36787 vs 103.256935 (diff 0.111, 14540 ULP); 13 of 34 ticks differ; largest tick 33 position.y: 101.87919 vs 102.406746 (diff 0.528, 69148 ULP)
- `surface_look_b40_p20_at23` unastar vs bds: first tick 30 position.y: 103.26077 vs 103.255775 (diff 0.005, 655 ULP); 11 of 40 ticks differ; largest tick 40 position.y: 103.26077 vs 102.36293 (diff 0.898, 117682 ULP)
- `surface_look_b40_p20_at3` unastar vs bds: first tick 40 position.y: 101.83932 vs 101.79495 (diff 0.0444, 5815 ULP); 1 of 40 ticks differ; largest tick 40 position.y: 101.83932 vs 101.79495 (diff 0.0444, 5815 ULP)
- `surface_look_s3277` unastar vs bds: first tick 24 position.y: 103.276 vs 103.37948 (diff 0.103, 13563 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.276 vs 102.1535 (diff 1.12, 147128 ULP)
- `surface_look_s3278` unastar vs bds: first tick 24 position.y: 103.276505 vs 103.38001 (diff 0.104, 13567 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.276505 vs 102.15424 (diff 1.12, 147097 ULP)
- `surface_look_s3279` unastar vs bds: first tick 24 position.y: 103.27701 vs 103.380554 (diff 0.104, 13572 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.27701 vs 102.154976 (diff 1.12, 147067 ULP)
- `surface_look_s328` unastar vs bds: first tick 24 position.y: 103.27753 vs 103.3811 (diff 0.104, 13576 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.27753 vs 101.7003 (diff 1.58, 206730 ULP)
- `surface_look_s329` unastar vs bds: first tick 24 position.y: 103.28206 vs 103.38591 (diff 0.104, 13612 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.28206 vs 101.70696 (diff 1.58, 206451 ULP)
- `surface_look_s330` unastar vs bds: first tick 24 position.y: 103.28663 vs 103.390755 (diff 0.104, 13648 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.28663 vs 101.71368 (diff 1.57, 206170 ULP)
- `surface_look_s331` unastar vs bds: first tick 24 position.y: 103.29118 vs 103.39559 (diff 0.104, 13685 ULP); 13 of 36 ticks differ; largest tick 36 position.y: 103.29118 vs 101.72037 (diff 1.57, 205890 ULP)
- `surface_look_s332` unastar vs bds: first tick 35 position.y: 101.86543 vs 101.82557 (diff 0.0399, 5225 ULP); 2 of 36 ticks differ; largest tick 36 position.y: 101.840355 vs 101.72705 (diff 0.113, 14851 ULP)
- `swim_jump_p0` unastar vs bds: first tick 27 position.y: 105.625534 vs 105.62745 (diff 0.00191, 251 ULP); 34 of 60 ticks differ; largest tick 60 position.y: 109.519325 vs 110.28752 (diff 0.768, 100689 ULP)
- `swim_jump_p20` unastar vs bds: first tick 26 position.y: 116.58006 vs 116.60177 (diff 0.0217, 2845 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 116.56641 vs 120.137665 (diff 3.57, 468092 ULP)
- `swim_jump_p45` unastar vs bds: first tick 26 position.y: 114.46379 vs 114.50867 (diff 0.0449, 5882 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 110.51282 vs 116.81944 (diff 6.31, 826622 ULP)
- `swim_jump_p75` unastar vs bds: first tick 26 position.y: 112.963875 vs 113.025185 (diff 0.0613, 8036 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 106.22228 vs 114.4677 (diff 8.25, 1080743 ULP)
- `swim_jump_pm20` unastar vs bds: first tick 26 position.y: 104.042564 vs 104.026 (diff 0.0166, 2171 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 110.818504 vs 109.61244 (diff 1.21, 158081 ULP)
- `swim_jump_pm45` unastar vs bds: first tick 26 position.y: 105.63062 vs 105.596375 (diff 0.0342, 4489 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 115.40968 vs 112.09525 (diff 3.31, 434429 ULP)
- `swim_jump_pm75` unastar vs bds: first tick 26 position.y: 106.75616 vs 106.70938 (diff 0.0468, 6131 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 118.663666 vs 113.85498 (diff 4.81, 630284 ULP)
- `swim_sneak_p0` unastar vs bds: first tick 26 position.z: 6.0312953 vs 6.0450153 (diff 0.0137, 28773 ULP); 35 of 60 ticks differ; largest tick 60 position.z: 8.200451 vs 12.521369 (diff 4.32, 4530811 ULP)
- `swim_sneak_p45` unastar vs bds: first tick 26 position.y: 114.468666 vs 114.42379 (diff 0.0449, 5882 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 111.705086 vs 106.79949 (diff 4.91, 642986 ULP)
- `swim_sneak_p75` unastar vs bds: first tick 26 position.y: 112.98518 vs 112.923874 (diff 0.0613, 8036 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 109.431694 vs 102.509 (diff 6.92, 907371 ULP)
- `swim_sneak_pm45` unastar vs bds: first tick 26 position.y: 105.55637 vs 105.59062 (diff 0.0342, 4489 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 106.54936 vs 111.40568 (diff 4.86, 636527 ULP)
- `swim_sneak_pm75` unastar vs bds: first tick 26 position.y: 106.66938 vs 106.716156 (diff 0.0468, 6131 ULP); 35 of 60 ticks differ; largest tick 60 position.y: 108.250145 vs 114.65966 (diff 6.41, 840108 ULP)
- `tunnel_swim_keys_let_go` unastar vs bds: first tick 49 velocity.y: -0.005 vs 0 (diff 0.005, 1000593162 ULP); 89 of 137 ticks differ; largest tick 117 position.z: 9.7 vs 18.699999 (diff 9, 8021606 ULP)
- `tunnel_swim_sprint_let_go` unastar vs bds: first tick 99 position.z: 18.7 vs 18.699999 (diff 1.91e-06, 1 ULP); 16 of 114 ticks differ; largest tick 102 velocity.y: -0.005 vs 0 (diff 0.005, 1000593162 ULP)
- `tunnel_swim_through` unastar vs bds: first tick 66 velocity.y: -0.005 vs 0 (diff 0.005, 1000593162 ULP); 9 of 75 ticks differ; largest tick 75 position.z: 13.361276 vs 13.623298 (diff 0.262, 274750 ULP)
- `vector_analog_sideways` unastar vs bds: first tick 9 position.x: -0.5 vs -0.402 (diff 0.098, 3288334 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -2.2251441 vs -7.5 (diff 5.27, 14784317 ULP)
- `vector_only_analog` unastar vs bds: first tick 9 position.z: -7.5 vs -7.402 (diff 0.098, 205521 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -7.5 vs -3.4424179 (diff 4.06, 9678701 ULP)
- `vector_only_analog_claimed` unastar vs bds: first tick 9 position.z: -7.5 vs -7.3726 (diff 0.127, 267177 ULP); 20 of 28 ticks differ; largest tick 28 position.z: -7.5 vs -2.2251441 (diff 5.27, 14784317 ULP)
