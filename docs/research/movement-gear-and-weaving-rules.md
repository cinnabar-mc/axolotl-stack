# Depth Strider, Soul Speed, Swift Sneak and Weaving: rules for the server's copy of a player

A note for the movement lane, 2026-12-25. Nothing here is built. **No BDS 1.26.51 recording has any of these four**: the
movement harness could not give a player enchanted gear
([player-movement-measurements](player-movement-measurements-bds-1.26.51.md), "Not measured"; session X6 of the
[backlog](verification-backlog.md)). Every rule below is a public reference, not a measurement.

Today the three enchantments make the server trust the client where they act (`Trust::Gear` in
`crates/unastar/src/entity/player_life/authority.rs`), and Weaving changes nothing: a client that walks through a cobweb at its
speed is corrected as one without the effect.

## The rules

| | Rule | Source | Says it holds on Bedrock |
|---|---|---|---|
| **Weaving** | in a cobweb the move is scaled by 0.5 along the ground instead of 0.25 | Minecraft Wiki, "Weaving" | yes, both editions |
| | the height: 0.25 instead of 0.05 | Java Edition, from memory, not looked up | no |
| **Swift Sneak** | the sneak's factor on the move vector is 0.3 + 0.15 a level (0.45, 0.6, 0.75), never over 1 | Minecraft Wiki, "Swift Sneak" | the page does not separate the editions |
| | every level lets a sneaking player sprint and sprint-jump | same page | yes, Bedrock only; the page asks for more information |
| **Soul Speed** | on soul sand and soul soil the walking speed is times 1.3 + 0.105 a level (1.405, 1.51, 1.615) | Minecraft Wiki, "Soul Speed" | the page does not separate the editions |
| | the same as a sum: `minecraft:movement` + 0.0405, 0.051, 0.0615 | the page's enchantment definition, Java data | no |
| | it stays while jumping, and when a block that is not full lies on the soul block | same page, a Java 1.16.2 change | no |
| **Depth Strider** | each level gives a third of "water movement efficiency"; level III walks under water as fast as on land, more adds nothing | Minecraft Wiki, "Depth Strider", Java data | no |
| | with `h` = level / 3, halved off the ground: drag = 0.8 + (0.546 - 0.8) x h, acceleration = 0.02 + (movement - 0.02) x h | Java Edition, from memory, not looked up | no |

The wiki pages were read through a web tool that summarises them, on 2026-12-25; the numbers are as it quoted them.

## What our simulation has at those places

All in `crates/unastar-rules/src/movement/mod.rs`:

- `stuck` returns `[0.25, 0.05, 0.25]` for a cobweb, measured on BDS (scenarios `cobweb_*`). `Body` carries `slow_falling` and
  `jump_boost` the same way Weaving would have to come in.
- `SNEAK_IMPULSE` (0.3) scales the move vector of `sneak_slowed`, measured.
- `land_tick` slows soul sand by `SOUL_SAND_ACCELERATION`, measured without Soul Speed. Whether Soul Speed lifts that slowing or only
  multiplies what is left is the largest unknown: the two give very different speeds on soul sand and the same on soul soil.
- `water_tick` uses `WATER_SPEED` (0.02), `WATER_DRAG` (0.8) and `WATER_DRAG_SPRINTING` (0.9), measured. How Depth Strider mixes with the
  sprinting drag and with a swim is in none of the sources.

The effect exists as `EffectType::WEAVING`, and `affects_movement` lists it already: BDS sends it with the player's input tick, which
fits an effect the client's movement uses.

## What to do with it

1. **Do not correct a client by these numbers.** An unproven rule that corrects pulls honest players back. Weaving needs a trust like the gear's
   first: inside a cobweb, up to the 0.5 and 0.25 above.
2. The numbers can bound the trust in the meantime: a client in Swift Sneak III needs no more than 0.75 of its walk.
3. To measure, in session X6, each at levels I to III, walking, sprinting, jumping and stopping, 40 inputs a scenario:
   - Weaving in one cobweb and in a row of five, a fall and a jump into one (`/effect` works in the harness today);
   - Swift Sneak on stone and off a ledge, with the sprint key held;
   - Soul Speed on soul sand, soul soil, from one onto stone, a jump off it, a carpet and a slab on it;
   - Depth Strider on the floor of a pool, off it, at the surface, sprinting, swimming, and with Speed II.
