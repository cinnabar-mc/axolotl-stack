# Mob behaviour that runs on Java Edition's or guessed numbers

The wither counted as built and fought like Java Edition's. This lists the other mobs of which that may be true: the pack gives a behaviour no
numbers, and ours are Java Edition's or chosen. By script on 2026-12-26 from the `provisional` texts of `docs/parity/entities.toml` (1,815 texts on 1,021
rows, 54 different ones name Java Edition) and from the constants that say "Java"; then read and put in order by what a player sees first.
**Nothing here is measured, and nothing is shown to be wrong.** The next step for each is a recording as in
[wither-bds-1.26.71.md](wither-bds-1.26.71.md). "Java" = the numbers are Java Edition's; "ours" = chosen or from the wiki.

## First: a whole fight or a whole way of moving

| Mob | What | Whose | Rows |
|---|---|---|---|
| ender dragon | its rounds, their points and heights, when it charges and strafes; the perch is recorded in part | Java | `ender_dragon`, `behavior.dragon*` |
| phantom | everything of its gliding: turns, speed, dives, first dive after 10 ticks | Java | `behavior.circle_around_anchor`, `swoop_attack`, `movement` |
| blaze | how it hovers and rises to its target, and sinks | Java | `blaze` |
| warden | first boom after 200 ticks, 40 after a blow; roar's target after 25; how long it remembers a place | Java | `behavior.sonic_boom`, `roar`, `investigate_suspicious_location`, `dig`, `emerge` |
| guardian, elder guardian | the beam burns 80 and 60 ticks after its sound, 4/6/9 and 5/8/12 damage | wiki | `behavior.guardian_attack` |
| shulker | its shell, where it turns and teleports | Java | `shulker` |
| breeze | where it aims; its jumps | Java, ours | `behavior.fire_at_target`, `jump_around_target` |
| evoker's fangs | bite 8 ticks after they rise, 6 damage | Java | `evocation_fang` |

## Next: seen every day

| Mob | What | Whose | Rows |
|---|---|---|---|
| horse, donkey, mule, llama | how the keys count while riding (sideways half, backwards a quarter); how often a wild one decides, 1 in 50 a tick | Java | `behavior.player_ride_tamed`, `run_around_like_crazy` |
| camel, nautilus, happy ghast | how they answer the keys and the view | Java | `behavior.player_ride_tamed`, `input_ground_controlled`, `free_camera_controlled` |
| villager | when it goes inside, looks for a mate, plays | Java | `behavior.move_indoors`, `make_love`, `play` |
| iron golem | who counts as an aggressor, where it walks | Java | `behavior.defend_village_target`, `move_through_village` |
| zombie and its kin | stomping turtle eggs, 60 ticks | Java | `behavior.stomp_turtle_egg` |
| spider and others that leap | one roll in 5 a tick, 1.2 times its speed: from one leap of one spider | ours | `behavior.leap_at_target` |
| cat, wolf, parrot | how far behind they teleport; where cats sit; what a parrot imitates | Java | `behavior.follow_owner`, `ocelot_sit_on_block`, `parrot` |
| squid, glow squid | every stroke, course and chance | Java | `behavior.squid_*` |
| all that walk | the greatest drop on a path, when one is stuck, what counts as dangerous ground, how the head turns | Java | constants at the top of `mob/constants.rs` |

## Then: seldom seen

Goat (what snaps a horn), frog (jumps, eating), turtle (eggs, panic), dolphin (breath, leaps), panda (rolls, snacks), allay (throws, dances, heals), fish on land,
piglin (what it throws back), pillager and piglin loading a crossbow, llama caravans, skeleton horse trap, ravager's roar, end crystals, ominous item spawner,
experience orbs, item pick-up range.

Marks of the same trouble to look for in new rows: `done` with a list of `provisional` numbers, tests that ask only "at least so many skulls", and
a component that has a `priority` and nothing else in the pack.
