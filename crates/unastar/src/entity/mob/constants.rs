//! Built-in mob behaviour constants that behaviour-pack data does not carry.
//!
//! Every value here describes how the Bedrock Dedicated Server behaves; the
//! `docs/research/mob-runtime-constants.md` lists each one with its status ("confirmed
//! against BDS" or "provisional" with a public source). Keep the two in sync.

use crate::registry::block::BlockId;

// --- Move control -----------------------------------------------------------

/// Current speed rises by this fraction of the target speed per tick (a lower
/// target is taken immediately).
pub const MOVE_SPEED_RAMP: f32 = 0.1;
/// Squared 3D distance at which the move control drops its target.
pub const MOVE_ARRIVE_DIST_SQ: f64 = 0.1;
/// Height above the feet below which an arrived target counts as reached.
pub const MOVE_ARRIVE_HEIGHT: f64 = 0.25;
/// Floor of the final-node slow-down: `max(target * d², ARRIVAL_FLOOR * target)`.
pub const MOVE_ARRIVAL_FLOOR: f32 = 0.5;
/// Speed cap while the wanted position is below the feet; a faster mob drops
/// to it at once (a tempted cow at 0.3125, also with Speed II at 0.4375,
/// accelerates at the capped speed from its first tick above a step it jumps
/// onto, and a panicking cow from its first tick in the air after a
/// knockback: BDS 1.26.51 knockback captures).
pub const MOVE_DESCEND_CAP: f32 = 0.25;
/// The travel step's forward input is the move control's speed × this
/// (BDS 1.26.51: a walking cow at speed `s` gains `0.98 s²` per tick on
/// grass, through every step of its 10 %/tick speed ramp). Measured on
/// land and in the air only; it is applied in liquids too, unmeasured.
pub const MOVE_INPUT_DECAY: f32 = 0.98;
/// Vertical velocity of a living mob with gravity when it spawns or is born
/// (80 of the 112 BDS 1.26.51 summon captures: every living actor with
/// gravity except the shulker; without gravity, or not living, 0). It is the
/// `AddActor` velocity and the mob's first move.
pub const MOB_SPAWN_VELOCITY_Y: f64 = -1.0e-5;
/// Acceleration per unit of forward input of a mob in the air (BDS 1.26.51:
/// a cow at speed `s` gains `0.02 × 0.98 s` per tick in the air, not the
/// ground acceleration).
pub const MOB_AIR_ACCELERATION: f64 = 0.02;
/// Land mobs step up this high without jumping.
pub const MOB_STEP_HEIGHT: f64 = 0.5625;
/// Target height difference that triggers a jump of a mob in water, or in a
/// block it climbs.
pub const MOVE_JUMP_HEIGHT_IN_WATER: f64 = 0.009;
/// Minimum ticks between two jumps.
pub const JUMP_COOLDOWN_TICKS: u32 = 10;
/// Upward velocity added per tick while jumping in liquid.
pub const LIQUID_JUMP_IMPULSE: f64 = 0.04;
/// Ground jump velocity when the mob has no `minecraft:jump.static`.
pub const DEFAULT_JUMP_POWER: f32 = 0.42;
/// `movement.basic` `max_turn` when the component is absent (degrees/tick;
/// the published schema default).
pub const DEFAULT_MAX_TURN: f32 = 30.0;
/// Head yaw returns toward the body yaw at this rate (degrees/tick) while no
/// goal looks anywhere; provisional: Java Edition `LookControl`.
pub const LOOK_IDLE_HEAD_TURN: f32 = 10.0;

// --- Navigation -----------------------------------------------------------------

/// Path search range around the mob; provisional: Microsoft Learn
/// `minecraft:follow_range` default (16).
pub const PATH_MAX_RANGE: f64 = 16.0;
/// Highest drop a walk path takes; provisional: Java Edition mob maximum
/// fall distance (3).
pub const PATH_MAX_DROP: f64 = 3.0;
/// A waypoint on the mob's block level counts as reached once the feet are
/// horizontally closer to it than `max(width / 2, PATH_WAYPOINT_REACH)`; the
/// follower then moves past every reached waypoint of that level ahead of
/// the current one. Confirmed against BDS (26.30).
pub const PATH_WAYPOINT_REACH: f64 = 0.6;
/// Walk path search order: an open node's estimate is the distance walked
/// to it plus this multiple of its straight distance to the goal, over side
/// and diagonal steps (a diagonal only between two sides reachable without
/// climbing). Confirmed against BDS (26.30).
pub const PATH_ESTIMATE_WEIGHT: f64 = 1.5;
/// Every this many ticks of path following the mob must have moved at least
/// `speed' × 100 × PATH_STUCK_DISTANCE_FACTOR` blocks (`speed'` = speed when
/// ≥ 1, else speed²), or the path is dropped as stuck; provisional: Java
/// Edition `PathNavigation` stuck detection.
pub const PATH_STUCK_CHECK_TICKS: u32 = 100;
pub const PATH_STUCK_DISTANCE_FACTOR: f32 = 0.25;
/// Blocks a walk path avoids when `avoid_damage_blocks` is set; provisional:
/// Java Edition walk-node danger classes (fire, lava, magma, cactus, berry
/// bush, wither rose, lit campfires).
pub const PATH_DAMAGING_BLOCKS: &[BlockId] = &[
    BlockId::FIRE,
    BlockId::SOUL_FIRE,
    BlockId::LAVA,
    BlockId::FLOWING_LAVA,
    BlockId::MAGMA,
    BlockId::CACTUS,
    BlockId::SWEET_BERRY_BUSH,
    BlockId::WITHER_ROSE,
    BlockId::CAMPFIRE,
    BlockId::SOUL_CAMPFIRE,
];
/// Walk-target score of a stroll candidate standing on grass (others score
/// 0, so the first candidate on grass wins); provisional: Java Edition
/// animal walk-target value.
pub const GRASS_WALK_TARGET_SCORE: f32 = 10.0;

// --- Living physics -----------------------------------------------------------

pub const LIVING_GRAVITY: f64 = 0.08;
pub const LIVING_VERTICAL_DRAG: f64 = 0.98;
/// Horizontal multiplier per tick: block friction × this (air: this alone).
pub const LIVING_FRICTION_FACTOR: f64 = 0.91;
/// How high a step a driven horse walks up (Minecraft Wiki "Horse": one
/// block). Mojang's note on `minecraft:input_ground_controlled` says half a
/// block for ridden mobs in general: provisional.
pub const HORSE_DRIVEN_STEP: f64 = 1.0;
/// Block friction used when the sampled support block is air.
pub const DEFAULT_BLOCK_FRICTION: f64 = 0.6;
/// Ground acceleration is `speed × (NORMAL_GROUND_FRICTION / friction)³`.
pub const NORMAL_GROUND_FRICTION: f64 = 0.546;
/// Support block is sampled this far below the feet.
pub const FRICTION_SAMPLE_DEPTH: f64 = 0.1;
pub const WATER_DRAG: f64 = 0.8;
pub const LIQUID_GRAVITY: f64 = 0.02;
/// Lava drag; provisional (the Java Edition value).
pub const LAVA_DRAG: f64 = 0.5;
/// ... and one that lava carries (BDS 1.26.71: a steered strider's first steps on lava
/// are 0.0742, 0.1187, 0.1452).
pub const LAVA_WALKER_DRAG: f64 = 0.6;
/// Push per unit of forward input in water of a mob without an
/// `minecraft:underwater_movement` attribute row (the native default).
pub const WATER_MOVE_SPEED: f32 = 0.02;
/// Native chicken wing-flap drag: travelling through air with a negative
/// vertical velocity after gravity and drag, that velocity is multiplied by
/// `1 - WING_FLAP_VERTICAL_DRAG` each tick.
pub const WING_FLAP_VERTICAL_DRAG: f64 = 0.4;
/// `FALL_DAMAGE_MULTIPLIER` actor data of the native chicken class: the
/// native adult chicken summon carries 0 where the cow's carries 1, so a
/// chicken's fall damage is always 0 before its damage sensor is consulted.
pub const CHICKEN_FALL_DAMAGE_MULTIPLIER: f32 = 0.0;
/// Ticks of a mob's life between two looks for the name of its ambient sound, for
/// each second of its `ambient_sound_interval`, the first one this long after it
/// spawned: babies of six animals (6 seconds) were told after 60 ticks, 54 of 54
/// on BDS 1.26.71, a drowned under water (8) after 80 on 1.26.51. That it is a
/// period is ours.
pub const AMBIENT_NAME_TICKS_PER_SECOND: f32 = 10.0;
/// `AMBIENT_SOUND_INTERVAL` actor data (seconds) of a mob without
/// `minecraft:ambient_sound_interval`: the native animal classes start at
/// 6, every other class at 8 (measured from the retained 1.26.51 summons).
pub const ANIMAL_AMBIENT_SOUND_INTERVAL: f32 = 6.0;
pub const DEFAULT_AMBIENT_SOUND_INTERVAL: f32 = 8.0;
/// The ghast class starts at 4 (its retained 1.26.51 summon).
pub const GHAST_AMBIENT_SOUND_INTERVAL: f32 = 4.0;
/// `FALL_DAMAGE_MULTIPLIER` actor data of the snow golem, iron golem, blaze
/// and ghast classes (their retained 1.26.51 summons; their definitions' fall
/// damage sensors deal none either way).
pub const NO_FALL_DAMAGE_MULTIPLIER: f32 = 0.0;

// --- Goals --------------------------------------------------------------------

/// Random target candidates tried per stroll/panic activation.
pub const RANDOM_POS_ATTEMPTS: u32 = 10;
/// Panic runs only within this many ticks of the last damage.
pub const PANIC_RECENT_HURT_TICKS: u64 = 40;
pub const PANIC_RANGE_XZ: i32 = 5;
pub const PANIC_RANGE_Y: i32 = 4;
pub const PANIC_REPATH_TICKS: u32 = 8;
/// Tempt search radius when `within_radius` is not positive.
pub const TEMPT_DEFAULT_RADIUS: f32 = 16.0;
/// Tempt stop distance when the authored value is negative.
pub const TEMPT_DEFAULT_STOP_DISTANCE: f32 = 1.5;
pub const TEMPT_COOLDOWN_TICKS: u32 = 100;
/// Re-path every `TEMPT_REPATH_TICKS + random(0..=3)` ticks.
pub const TEMPT_REPATH_TICKS: u32 = 8;
pub const TEMPT_HEAD_TURN: f32 = 30.0;
/// `can_get_scared`: player within this distance moving/turning stops tempt.
pub const TEMPT_SCARE_DISTANCE: f64 = 6.0;
pub const TEMPT_SCARE_MOVE: f64 = 0.1;
pub const TEMPT_SCARE_TURN: f32 = 5.0;
/// Follow-parent search box half extents.
pub const FOLLOW_PARENT_SEARCH: (f64, f64, f64) = (8.0, 4.0, 8.0);
pub const FOLLOW_PARENT_MIN_DIST: f64 = 3.0;
pub const FOLLOW_PARENT_MAX_DIST: f64 = 16.0;
pub const FOLLOW_PARENT_REPATH_TICKS: u32 = 10;
pub const LOOK_AT_PLAYER_HEAD_TURN: f32 = 10.0;
pub const BREED_SEARCH: f64 = 8.0;
pub const BREED_CHECK_TICKS: u32 = 60;
/// Partners mate when their boxes are within this distance.
pub const BREED_TOUCH_DIST: f64 = 0.4;
pub const BREED_MAX_PARTNER_DIST: f64 = 3.0;
/// Head turn toward the breeding partner, degrees/tick.
pub const BREED_HEAD_TURN: f32 = 10.0;

// --- Hostile mobs (target goals, melee) -------------------------------------------

/// Follow range of a mob without `behavior.nearest_attackable_target`'s
/// `within_radius` (confirmed).
pub const DEFAULT_FOLLOW_RANGE: f32 = 16.0;
/// `behavior.hurt_by_target` reacts to an attacker that hurt the mob within
/// this many ticks (confirmed).
pub const HURT_BY_TARGET_MEMORY_TICKS: u64 = 60;
/// Each melee tick the path to the target is recalculated early with this
/// probability (confirmed).
pub const MELEE_REPATH_CHANCE: f32 = 0.05;
/// A mob's pitch turns to what it looks at by this much a tick, and back to
/// level by [`LOOK_IDLE_PITCH_TURN`] when it looks at nothing (BDS 1.26.51's
/// vex and polar bear, `mob/ai/testdata`).
pub const LOOK_PITCH_TURN: f32 = 40.0;
pub const LOOK_IDLE_PITCH_TURN: f32 = 10.0;
/// The same for a mob that looks at another one (the idle vexes).
pub const LOOK_ENTITY_PITCH_TURN: f32 = 20.0;
/// Where the vex looks from, in its height (its recording, to a thousandth; its
/// eyes are at [`MOB_EYE_HEIGHT_RATIO`] otherwise).
pub const VEX_LOOK_HEIGHT_RATIO: f64 = 0.9;
/// It looks this far under a player's eyes (the same recordings: 1.52 above the
/// feet, from its own eyes at [`MOB_EYE_HEIGHT_RATIO`]). That it does so with
/// anything else it looks at is provisional.
pub const LOOK_AIM_DROP: f64 = 0.1;
/// A mob's eye sits at this fraction of its box height, for line-of-sight
/// checks; provisional: Java Edition default eye height. It explains every
/// hit BDS 1.26.51's zombie, wither skeleton and spider landed or not past
/// blocks (`bds-1.26.51-melee-sight.json`: 1.44 or more, 1.43 or more, 0.26
/// to 1.31 blocks up) …
pub const MOB_EYE_HEIGHT_RATIO: f64 = 0.85;
/// … but not the silverfish's, whose eye sat 0.09 to 0.23 up its 0.3 blocks.
/// Provisional: Java Edition's 0.13, for the endermite too.
pub const CRAWLER_EYE_HEIGHT_RATIO: f64 = 0.13 / 0.3;
/// `must_reach` re-checks reachability every `BASE + random(0..SPREAD)`
/// ticks (confirmed) …
pub const TARGET_REACH_CHECK_BASE: i32 = 10;
pub const TARGET_REACH_CHECK_SPREAD: i32 = 5;
/// … and counts the target reachable when the path ends within this squared
/// horizontal block distance of it (confirmed).
pub const TARGET_REACH_DIST_SQ: f64 = 3.0;
/// An invisible target is seen within the entry's distance × the goal's
/// `target_invisible_multiplier` × the fraction of its armour slots worn,
/// that fraction being at least this (confirmed).
pub const INVISIBLE_MIN_ARMOR_COVER: f32 = 0.1;
/// A player wearing the head of the targeting mob's kind is seen within
/// this fraction of the entry's distance (confirmed; wither skeletons are
/// not fooled, confirmed) …
pub const DISGUISED_PLAYER_RANGE_FACTOR: f32 = 0.5;
/// … the head worn for each mob (provisional: Java Edition
/// `LivingEntity.getVisibilityPercent`).
pub const MOB_HEAD_DISGUISES: [(&str, &str); 5] = [
    ("minecraft:zombie", "minecraft:zombie_head"),
    ("minecraft:skeleton", "minecraft:skeleton_skull"),
    ("minecraft:creeper", "minecraft:creeper_head"),
    ("minecraft:piglin", "minecraft:piglin_head"),
    ("minecraft:piglin_brute", "minecraft:piglin_head"),
];
/// `behavior.stomp_attack`: the mob rears up (`STANDING`) this many ticks
/// before its cooldown runs out while its target is in the no-damage range
/// (measured: BDS 1.26.51 polar bears stood ten ticks before every hit).
pub const STOMP_WARNING_TICKS: i32 = 10;

/// The swell goal's tick on which the mob hisses (`fuse`), counting its
/// start tick (the tick the fuse lights) as 1; the sound goes out with the
/// next tick's sounds. BDS 1.26.51's creepers sent it two ticks after they
/// lit (`sweep.py creeper`).
pub const SWELL_HISS_TICK: u32 = 2;

/// `behavior.melee_box_attack` `can_spread_on_fire`: a burning attacker with
/// an empty main hand sets the target alight with probability
/// `U(0, 1) < this[difficulty]` (peaceful, easy, normal, hard) for
/// `2 × (int)this[difficulty]` seconds (confirmed).
pub const MELEE_FIRE_SPREAD_CHANCE: [f32; 4] = [0.0, 0.42, 1.14, 1.92];
/// A melee hit's damage is raised once per Strength level by
/// `d × SCALE + ADD` … (confirmed)
pub const STRENGTH_DAMAGE_SCALE: f32 = 1.3;
pub const STRENGTH_DAMAGE_ADD: f32 = 1.0;
/// … and lowered once per Weakness level by `d × SCALE + ADD`, a negative
/// result dealing nothing (confirmed).
pub const WEAKNESS_DAMAGE_SCALE: f32 = 0.8;
pub const WEAKNESS_DAMAGE_ADD: f32 = -0.5;

/// How far below the surface `behavior.rise_to_liquid_level` keeps the feet of
/// the strider, whose authored `liquid_y_offset` is 0.25 (BDS 1.26.71: 0.4 over
/// the bottom of the lava's top block, to the hundredth its last step went past).
pub const AFLOAT_DEPTH: f64 = 0.6;
/// From there it steps up to a shore level with the lava (BDS 1.26.71: a steered
/// strider did without slowing down; a block higher it did not).
pub const AFLOAT_STEP: f64 = 0.61;

// --- Hoglins and piglins (`mob::ai::{group, avoid_block, admire, barter, go_home}`)

/// A mob with `minecraft:group_size` counts its group every this many
/// ticks; provisional, unmeasured.
pub const GROUP_SIZE_INTERVAL_TICKS: u64 = 20;
/// `behavior.avoid_block` flees to a random position up to this far away
/// across and up or down; provisional: the published `avoid_target_xz` and
/// `avoid_target_y` of `behavior.avoid_mob_type`.
pub const AVOID_BLOCK_FLEE_XZ: i32 = 16;
pub const AVOID_BLOCK_FLEE_Y: i32 = 7;
/// ... and runs while the block is closer than this (BDS 1.26.71: piglins slowed
/// down 8 to 8.9 blocks from soul fire, lanterns, torches and campfires; both
/// vanilla mobs with the goal search 8 blocks, so it may be that number).
pub const AVOID_BLOCK_SPRINT_DISTANCE: f64 = 8.0;
/// One leg of a walk home reaches this far; provisional, below the
/// [`PATH_MAX_RANGE`] a path search covers.
pub const GO_HOME_LEG: f64 = 12.0;
/// A traded item leaves this far over the piglin's feet, at this speed up and at
/// most this speed across, to the nearest player within this range (BDS 1.26.71,
/// `mob::ai::barter`: one 10 blocks away got it, none 11 blocks away).
pub const BARTER_THROW_HEIGHT: f64 = 1.0;
pub const BARTER_THROW_RISE: f64 = 0.3;
pub const BARTER_THROW_ACROSS: f64 = 0.2;
pub const BARTER_REACH: f64 = 10.0;
/// A gift (a cat's, a villager's) leaves this far below the mob's eyes, at this
/// speed; provisional: Java Edition's item throw.
pub const GIFT_THROW_DROP: f64 = 0.3;
pub const GIFT_THROW_SPEED: f64 = 0.3;

// --- Fire (`mob::combat::fire`) ---------------------------------------------------

/// `minecraft:burns_in_daylight` is checked on every tick that is a
/// multiple of this (confirmed).
pub const DAYLIGHT_BURN_CHECK_TICKS: u64 = 2;
/// Mobs only catch fire in daylight while the sky darkening is at most this
/// (confirmed).
pub const DAYLIGHT_BURN_MAX_SKY_DARKEN: u8 = 3;
/// The light deciding daylight burning is read at this fraction of the
/// mob's height above its feet … (confirmed)
pub const DAYLIGHT_BURN_LIGHT_HEIGHT: f64 = 0.66;
/// … and its brightness ([`OVERWORLD_BRIGHTNESS_RAMP`]) must exceed this
/// (confirmed; raw light 12 is the first level above it).
pub const DAYLIGHT_BURN_MIN_BRIGHTNESS: f32 = 0.5;
/// A mob catching fire in daylight burns this long (8 s, confirmed).
pub const DAYLIGHT_BURN_TICKS: u64 = 160;
/// A mob whose box touches this block does not catch fire in daylight
/// (the check is confirmed; the block is provisional: Java Edition, where
/// powder snow keeps undead from burning).
pub const DAYLIGHT_BURN_BLOCKER: &str = "minecraft:powder_snow";
/// The damage causes an actor with the `FIRE_IMMUNE` flag
/// (`minecraft:fire_immune`) does not take (measured: `/damage` with these
/// fails on the fire-immune zombie pigman and wither skeleton and succeeds on
/// the zombie and skeleton; every other cause, campfire and soul campfire
/// included, hurts all four; `testdata/bds-1.26.51-fire-immune-causes.json`).
pub const FIRE_IMMUNE_CAUSES: &[unastar_data::actor_components::body::ActorDamageCause] = {
    use unastar_data::actor_components::body::ActorDamageCause as Cause;
    &[Cause::Fire, Cause::FireTick, Cause::Lava, Cause::Magma]
};

// --- Entity pushing ---------------------------------------------------------------

/// A pushed actor moves this much per tick along the vector away from its
/// pusher, scaled by `1 / sqrt(max(|dx|, |dz|))` capped at 1.
pub const ENTITY_PUSH_STRENGTH: f64 = 0.05;
/// An actor pushes the actors whose boxes touch its own box grown by this
/// much on x and z (not on y).
pub const ENTITY_PUSH_REACH: f64 = 0.2;
/// Actors whose positions are closer than this on both horizontal axes do
/// not push each other.
pub const ENTITY_PUSH_MIN_DISTANCE: f64 = 0.1;
/// Player collision box (blocks), for pushing and tempt stop distance.
pub const PLAYER_BOX_WIDTH: f64 = 0.6;
pub const PLAYER_BOX_HEIGHT: f64 = 1.8;

// --- Combat and death ---------------------------------------------------------

/// Ticks after a hit during which only greater damage applies.
pub const HURT_TICKS: u32 = 10;
pub const KNOCKBACK_HORIZONTAL: f64 = 0.4;
pub const KNOCKBACK_VERTICAL: f64 = 0.4;
pub const KNOCKBACK_VERTICAL_CAP: f64 = 0.4;
/// Existing velocity is multiplied by this before knockback is added.
pub const KNOCKBACK_RETAIN: f64 = 0.5;
/// A native zombie spawns with a knockback resistance drawn uniformly from
/// `[0, this)`, which scales the push and the lift of every knockback it
/// takes (five BDS 1.26.51 zombies: 0.0150, 0.0306, 0.0434, 0.0472, 0.0493;
/// the 1,160 zombies, husks, drowned and zombified piglins of the spawn-bonus
/// sweep all saved one in `[0.0001, 0.0499]`).
pub const ZOMBIE_KNOCKBACK_RESISTANCE_BONUS: f64 = 0.05;
/// A husk's own armour points (BDS 1.26.51
/// `data/measured/explosions/tnt_knock.json`: a bare husk takes what 2 points
/// let through, one in two pieces of netherite what 13 do).
pub const HUSK_ARMOUR_POINTS: f32 = 2.0;
/// The most armour points that count (the same husks: four pieces of
/// netherite and the husk's own make 22 and let through what 20 do).
pub const MAX_ARMOUR_POINTS: f32 = 20.0;
/// The zombie classes' follow-range bonus draw: uniform below this, kept
/// only above [`FOLLOW_RANGE_BONUS_THRESHOLD`] (BDS 1.26.51 spawn-bonus
/// sweep: 403 of 1,160 saved one, amounts 1.0014 to 1.4997;
/// `mob::attributes`).
pub const FOLLOW_RANGE_BONUS_DRAW_MAX: f32 = 1.5;
/// See [`FOLLOW_RANGE_BONUS_DRAW_MAX`].
pub const FOLLOW_RANGE_BONUS_THRESHOLD: f32 = 1.0;
/// The body is removed (and XP spawned) this many ticks after death.
pub const DEATH_TICKS: u32 = 20;
/// Experience orb sizes, largest first.
pub const XP_ORB_SIZES: [u32; 11] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];
/// Knockback adds `KNOCKBACK_VERTICAL × this` to the vertical velocity
/// (before the cap), so a grounded mob leaves at the 0.4 cap.
pub const KNOCKBACK_VERTICAL_SCALE: f64 = 1.2;
/// Farthest a player's eye may be from a painting or a projectile to hit it; ours.
/// Mobs are reached by where they stand (`mob::interaction::interact::reach`).
pub const MELEE_REACH: f64 = 6.0;
/// A mob counts as "last hit by a player" (loot `killed_by_player`,
/// `query.last_hit_by_player`) for this many ticks after a player's hit, or its
/// pet's: on BDS 1.26.71 a cow that fell to its death up to 360 ticks after
/// gave experience (38 of 38), one after 400 did not (4 of 4).
pub const LAST_HIT_BY_PLAYER_TICKS: u64 = 400;

// --- Fall damage --------------------------------------------------------------

/// Blocks a mob falls without damage (also the ground-dust threshold).
pub const FALL_SAFE_DISTANCE: f64 = 3.0;
/// ... and this much farther for the horses and llamas, which take half of the
/// rest (BDS 1.26.51, `mobs/census.json`: 0, 1, 8 and 9 from 4, 8, 23 and 24
/// blocks, where others take 1, 5, 19 and 21).
pub const HORSE_SAFE_FALL_BONUS: f64 = 3.0;
pub const HORSE_FALL_DAMAGE_SHARE: f64 = 0.5;
/// ... and this much farther for a fox that comes down from its pounce, which
/// lifts it 4.17 blocks: none of 21 pounces hurt a fox on BDS 1.26.51
/// (`measured/mobs/hands.json`), which without a pounce it hurts like others.
/// How much farther it could fall is the Minecraft Wiki's (five blocks in all).
pub const POUNCE_SAFE_FALL_BONUS: f64 = 2.0;
/// The landing block is the one this far below the feet.
pub const FALL_LANDING_PROBE: f64 = 0.2;
/// Fall damage above this plays `fall.big`, else `fall.small`.
pub const FALL_BIG_SOUND_DAMAGE: f64 = 4.0;
/// Landing blocks that scale the fall distance before the damage formula
/// (the stored fall distance resets after every landing either way).
pub const FALL_LANDING_DISTANCE_SCALES: [(&str, f64); 6] = [
    ("minecraft:hay_block", 0.2),
    ("minecraft:honey_block", 0.5),
    ("minecraft:bed", 0.5),
    ("minecraft:slime", 0.0),
    ("minecraft:powder_snow", 0.0),
    ("minecraft:end_portal", 0.0),
];
/// Landing on an upward pointed dripstone tip adds this to the distance …
pub const STALAGMITE_EXTRA_DISTANCE: f64 = 2.0;
/// … and multiplies the damage (cause stalagmite).
pub const STALAGMITE_MULTIPLIER: f64 = 2.0;
/// Landing blocks that raise no ground dust.
pub const FALL_DUSTLESS_BLOCKS: [&str; 3] = [
    "minecraft:air",
    "minecraft:barrier",
    "minecraft:invisible_bedrock",
];

// --- Projectiles (`minecraft:projectile`) ---------------------------------------

/// Each tick a projectile's rotation moves this fraction of the way to the
/// direction of its velocity.
pub const PROJECTILE_ROTATION_SMOOTHING: f32 = 0.2;
/// Target boxes grow by `(ticks in flight - DELAY) × STEP`, clamped to
/// `[0, MAX]`, for the entity hit test. The delay is read from the 497 mob
/// arrows BDS 1.26.51 hit a player with (`combat/testdata/
/// bds-1.26.51-ranged.json`): with 3 the rule hits 493 of them, each on
/// BDS's tick; with 2 it hits 20 a tick early.
pub const PROJECTILE_HIT_INFLATE_DELAY: f64 = 3.0;
pub const PROJECTILE_HIT_INFLATE_STEP: f64 = 0.05;
pub const PROJECTILE_HIT_INFLATE_MAX: f64 = 0.3;
/// A projectile is spawned invisible and becomes visible at the end of this
/// tick of its flight (the first being 1).
pub const PROJECTILE_VISIBLE_TICK: u64 = 2;
/// Synchronised level sounds of an actor turning invisible and visible
/// again, played at the centre of its box with data -1 (BDS 1.26.51 sends
/// them for every projectile; only the wandering trader's sound set gives
/// them a sound).
pub const DISAPPEARED_SOUND: &str = "disappeared";
pub const REAPPEARED_SOUND: &str = "reappeared";
/// Level event of a splash where a potion, a lingering potion or an
/// experience bottle breaks (`grant_xp` at the hit), its data the colour …
pub const POTION_SPLASH_LEVEL_EVENT: i32 = 2002;
/// … with the default potion colour (ARGB `0xFF385DC6`) as its data: BDS
/// 1.26.51 sends data -13083194 where an xp bottle breaks.
pub const DEFAULT_POTION_COLOUR_ARGB: i32 = 0xFF38_5DC6_u32 as i32;
/// Level event of one particle (data = the particle id): a projectile's
/// `particle_on_hit`, an interaction's `particle_on_start`.
pub const PROJECTILE_PARTICLE_LEVEL_EVENT: i32 = 2009;
/// Particle id of `iconcrack`; its level event data also carries the item's
/// network id shifted left by [`ICONCRACK_ITEM_SHIFT`].
pub const ICONCRACK_PARTICLE: i32 = 14;
/// The `crit` particle id (Mojang's published particle types).
pub const CRIT_PARTICLE: i32 = 3;
/// The `snowballpoof` particle id: BDS 1.26.51 sends six
/// `LevelEvent(2009, data 15)` where a snowball hits (client-diff capture
/// `item-use-20261029`).
pub const SNOWBALLPOOF_PARTICLE: i32 = 15;
pub const ICONCRACK_ITEM_SHIFT: u32 = 16;
/// Level sound of a player throwing a projectile item.
pub const THROW_SOUND: &str = "throw";
/// The throw sound plays this far below the eyes and [`THROW_SOUND_AHEAD`]
/// ahead along the yaw, whatever the pitch (BDS 1.26.51 capture of
/// `tools/bds-sweep/scripts/throwables.txt`: thrown level and straight
/// down, facing east, it played at the eyes - 0.3 and + 0.15 east).
pub const THROW_SOUND_EYE_DROP: f64 = 0.3;
pub const THROW_SOUND_AHEAD: f64 = 0.15;
/// How many item-crack particles of the splash potion item a splash
/// potion makes where it breaks (BDS 1.26.51 throwables capture: five,
/// though its definition has no `particle_on_hit`).
pub const SPLASH_POTION_ICONCRACKS: u32 = 5;
/// Items that throw a `minecraft:egg` actor when used (a native item
/// class, not item components), with the egg's climate variant.
pub const THROWN_EGG_ITEMS: [(&str, &str); 3] = [
    ("minecraft:egg", "temperate"),
    ("minecraft:brown_egg", "warm"),
    ("minecraft:blue_egg", "cold"),
];
/// The egg actor property the thrown item sets.
pub const CLIMATE_VARIANT_PROPERTY: &str = "minecraft:climate_variant";

// --- Experience orbs (provisional: Java Edition `ExperienceOrb`; the spawn
// velocity range is consistent with the native summon capture) -------------

/// Orbs are removed this many ticks after spawning.
pub const XP_ORB_LIFETIME_TICKS: u64 = 6000;
/// Gravity subtracted before the move (BDS 1.26.51: an orb summoned with an
/// upward velocity of 0.1204 rose 0.0804 in its first tick, then
/// `0.0804 × 0.98 − 0.04`; `net/testdata/bds-1.26.51-replication.json`,
/// trial `xp_orb|fall-32|natural`).
pub const XP_ORB_GRAVITY: f64 = 0.04;
/// Per-tick velocity multiplier (block friction also applies on the ground).
pub const XP_ORB_DRAG: f64 = 0.98;
/// Spawn velocity: x/z uniform in `±XP_ORB_SPAWN_HORIZONTAL`, y uniform in
/// `[0, XP_ORB_SPAWN_VERTICAL)`.
pub const XP_ORB_SPAWN_HORIZONTAL: f64 = 0.2;
pub const XP_ORB_SPAWN_VERTICAL: f64 = 0.4;
/// Orbs fly towards the nearest player within this distance …
pub const XP_ORB_FOLLOW_RANGE: f64 = 8.0;
/// … accelerating by `(1 − distance / range)² × this` per tick.
pub const XP_ORB_FOLLOW_ACCELERATION: f64 = 0.1;

// --- Breeding / ageing --------------------------------------------------------

pub const LOVE_TICKS: u32 = 600;
/// `ActorEvent` Feed data: the fed item's network id shifted left by this,
/// over its aux value.
pub const FEED_EVENT_ITEM_SHIFT: u32 = 16;
/// Growth fraction per feed when `feed_items` gives none (provisional:
/// Microsoft Learn `minecraft:ageable`).
pub const AGEABLE_FEED_GROWTH: f32 = 0.1;
/// Authored `ageable.duration` and `breedable.breed_cooldown` are seconds;
/// the runtime counters are ticks at this rate.
pub const TICKS_PER_SECOND: f32 = 20.0;

// --- Legacy item names --------------------------------------------------------

/// Modern item behind a legacy `bucket:<aux>` name in behaviour-pack data
/// (the cow's milking row turns `bucket:0` into `bucket:1`). Provisional:
/// Minecraft Wiki "Bucket" Bedrock data values, which pmmp's
/// BedrockItemUpgradeSchema maps to the same flattened identifiers.
pub const LEGACY_BUCKET_ITEMS: [(i16, &str); 11] = [
    (0, "minecraft:bucket"),
    (1, "minecraft:milk_bucket"),
    (2, "minecraft:cod_bucket"),
    (3, "minecraft:salmon_bucket"),
    (4, "minecraft:tropical_fish_bucket"),
    (5, "minecraft:pufferfish_bucket"),
    (8, "minecraft:water_bucket"),
    (10, "minecraft:lava_bucket"),
    (11, "minecraft:powder_snow_bucket"),
    (12, "minecraft:axolotl_bucket"),
    (13, "minecraft:tadpole_bucket"),
];
/// Legacy item names of loot tables and mob definitions that stand for one
/// modern item; matched without regard to case, as item names are.
/// Provisional: pmmp's BedrockItemUpgradeSchema, which agrees with the identity BDS reports for
/// its own `muttonRaw` furnace recipe input.
pub const LEGACY_ITEM_NAMES: [(&str, &str); 6] = [
    // The pig's `item_controllable` and `boostable`.
    ("minecraft:carrotOnAStick", "minecraft:carrot_on_a_stick"),
    ("minecraft:muttonRaw", "minecraft:mutton"),
    // `entities/wither_boss` (measured: `/loot … loot "entities/wither_boss"`
    // drops a nether star).
    ("minecraft:netherStar", "minecraft:nether_star"),
    // The wolf's `healable` items.
    ("minecraft:clownfish", "minecraft:tropical_fish"),
    // The horse's `equippable` slot (the item's own description id names it).
    (
        "minecraft:horsearmordiamond",
        "minecraft:diamond_horse_armor",
    ),
    // What lights the sulfur cube.
    ("minecraft:fireball", "minecraft:fire_charge"),
];
/// Items that were one item in sixteen colours and that the packs still name
/// so (the llama's carpet).
pub const DYED_FAMILIES: [&str; 1] = ["minecraft:carpet"];
/// The legacy loot item name that picks its wool item by data value
/// (the palette colour): `minecraft:wool` with data 14 is red wool.
pub const LEGACY_WOOL: &str = "minecraft:wool";
/// The legacy loot item name that picks its head item by data value: the
/// vanilla wither skeleton table drops `minecraft:skull` with data 1.
pub const LEGACY_SKULL: &str = "minecraft:skull";
/// Head item of each legacy skull data value. Provisional: pmmp's
/// BedrockItemUpgradeSchema, as for [`LEGACY_ITEM_NAMES`].
pub const SKULL_ITEMS: [&str; 7] = [
    "minecraft:skeleton_skull",
    "minecraft:wither_skeleton_skull",
    "minecraft:zombie_head",
    "minecraft:player_head",
    "minecraft:creeper_head",
    "minecraft:dragon_head",
    "minecraft:piglin_head",
];

// --- Palette colours ------------------------------------------------------------

/// Wool item of each palette colour, by colour index (0 white … 15 black).
/// Indices 0, 1, 3, 4, 6, 7, 8, 9, 11, 12, 14 and 15 follow from the colour
/// the vanilla sheep definition gives each named colour group; 2 (magenta),
/// 5 (lime), 10 (purple) and 13 (green) are provisional: Minecraft Wiki
/// "Wool" Bedrock data values.
pub const WOOL_ITEMS: [&str; 16] = [
    "minecraft:white_wool",
    "minecraft:orange_wool",
    "minecraft:magenta_wool",
    "minecraft:light_blue_wool",
    "minecraft:yellow_wool",
    "minecraft:lime_wool",
    "minecraft:pink_wool",
    "minecraft:gray_wool",
    "minecraft:light_gray_wool",
    "minecraft:cyan_wool",
    "minecraft:purple_wool",
    "minecraft:blue_wool",
    "minecraft:brown_wool",
    "minecraft:green_wool",
    "minecraft:red_wool",
    "minecraft:black_wool",
];
/// Dye item of each palette colour, by colour index. Using a dye on an
/// `is_dyeable` actor sets its colour to `15 − the dye's item colour`, which
/// is the index of the colour the dye is named after (the dye item colours
/// follow the legacy dye data values, provisional: Minecraft Wiki "Dye").
/// Ink sacs, lapis lazuli, cocoa beans and bone meal only count as dyes when
/// a world feature this server does not enable is on, so they do not dye.
pub const DYE_ITEMS: [&str; 16] = [
    "minecraft:white_dye",
    "minecraft:orange_dye",
    "minecraft:magenta_dye",
    "minecraft:light_blue_dye",
    "minecraft:yellow_dye",
    "minecraft:lime_dye",
    "minecraft:pink_dye",
    "minecraft:gray_dye",
    "minecraft:light_gray_dye",
    "minecraft:cyan_dye",
    "minecraft:purple_dye",
    "minecraft:blue_dye",
    "minecraft:brown_dye",
    "minecraft:green_dye",
    "minecraft:red_dye",
    "minecraft:black_dye",
];

// --- Interaction ----------------------------------------------------------------

/// An interaction row's `spawn_items` drop at the mob's feet raised by the
/// row's `y_offset`, with the pop velocity of a dropped item plus
/// `U(0, 1) × LIFT` upwards and `(U − U) × SPREAD` on x and z.
pub const INTERACT_SPAWN_ITEM_LIFT: f64 = 0.05;
pub const INTERACT_SPAWN_ITEM_SPREAD: f64 = 0.1;

/// `particle_on_start` particle ids: BDS 1.26.51 sends
/// `LevelEvent(2009, data 5)` when a brown mooshroom eats a flower
/// (`smoke`) and data 16 when a mooshroom is sheared (`largeexplode`)
/// (`sweep.py mooshroom`).
pub const SMOKE_PARTICLE: i32 = 5;
pub const LARGEEXPLODE_PARTICLE: i32 = 16;
/// `food`: provisional, from the particle enumeration of the pinned
/// `bedrock-data`, which has the two measured ids right.
pub const FOOD_PARTICLE: i32 = 52;
/// An interaction's particle appears at the middle of the mob's box raised
/// by the row's `particle_y_offset`. With `particle_offset_towards_interactor`
/// it moves this far towards the interacting player's eyes, along the
/// direction from [`INTERACT_PARTICLE_AIM_LIFT`] above that point. Measured
/// on BDS 1.26.51 mooshrooms (y offset 0.25) within 1e-5: an adult level
/// with the player, an adult two blocks diagonally below a raised player
/// and a baby.
pub const INTERACT_PARTICLE_TOWARDS: f64 = 1.0;
pub const INTERACT_PARTICLE_AIM_LIFT: f64 = 0.1;

// --- Eating blocks (`minecraft:behavior.eat_block`) -----------------------------

/// Level event the eaten block's destroy particles use (at the block centre,
/// data = the eaten block's runtime id).
pub const LEVEL_EVENT_PARTICLES_DESTROY_BLOCK: i32 = 2001;
/// Legacy block names in `eat_and_replace_block_pairs` and `avoid_block`,
/// resolved to the block they name today. Provisional: pmmp's BedrockBlockUpgradeSchema
/// (`grass` was renamed `grass_block`; `tallgrass` split into `short_grass`
/// and `fern`, its default state being short grass).
pub const LEGACY_BLOCK_NAMES: [(&str, &str); 3] = [
    ("minecraft:grass", "minecraft:grass_block"),
    ("minecraft:tallgrass", "minecraft:short_grass"),
    // The piglin's `avoid_block` names the block by its block item.
    ("minecraft:item.soul_campfire", "minecraft:soul_campfire"),
];
/// Controls `behavior.eat_block` holds when it authors no `control_flags`:
/// move, look and jump.
pub(crate) const EAT_BLOCK_DEFAULT_CONTROLS: crate::entity::goal_selector::GoalControls =
    crate::entity::goal_selector::GoalControls::MOVE
        .union(crate::entity::goal_selector::GoalControls::LOOK)
        .union(crate::entity::goal_selector::GoalControls::JUMP);

// --- Wax and copper (axes and honeycomb on blocks) --------------------------------

/// Level events of a copper block or sign waxed with honeycomb, and of a
/// copper block unwaxed and scraped one oxidation stage by an axe, at the
/// block centre with data 0 and no sound event (BDS 1.26.51 tool-use
/// capture, `tools/bds-sweep/scripts/tool-use.txt`; signs: the `signs` group
/// of `tools/bds-sweep/placements.py`).
pub const LEVEL_EVENT_WAX_ON: i32 = 2030;
pub const LEVEL_EVENT_WAX_OFF: i32 = 2031;
pub const LEVEL_EVENT_COPPER_SCRAPE: i32 = 2032;

// --- Growing blocks ---------------------------------------------------------------

/// Level event of a block that grew by hand: BDS 1.26.51 sends it at the
/// block's corner for a turtle egg added to a clutch (placement captures).
/// That bone meal sends it too is provisional (public protocol documentation
/// names it for crop growth).
pub const LEVEL_EVENT_PARTICLES_CROP_GROWTH: i32 = 2005;

// --- Doors (`minecraft:annotation.break_door`, door path nodes) ------------------

/// A block state with this property is a door half (wooden, copper or iron).
pub const DOOR_HINGE_STATE: &str = "door_hinge_bit";
/// The door state property that holds whether the door is open.
pub const DOOR_OPEN_STATE: &str = "open_bit";
/// The door state property set on the upper half.
pub const DOOR_UPPER_STATE: &str = "upper_block_bit";
/// While remembering a door it is not breaking, a breaker restarts with
/// probability 1 in this per tick (confirmed).
pub const BREAK_DOOR_RESTART_ROLL: u32 = 7;
/// Each breaking tick plays the door bash sound with probability 1 in this
/// (confirmed).
pub const BREAK_DOOR_BASH_ROLL: u32 = 20;
/// `LevelEvent` StartBlockCracking data is `(1 / break ticks) × this`,
/// truncated (confirmed).
pub const BLOCK_CRACK_DATA_SCALE: f32 = 65535.0;
/// `LevelEvent` ids the door breaker sends at the door cell's centre
/// (confirmed values; names provisional: gophertunnel `packet.LevelEvent*`).
pub const LEVEL_EVENT_START_BLOCK_CRACKING: i32 = 3600;
pub const LEVEL_EVENT_STOP_BLOCK_CRACKING: i32 = 3601;
pub const LEVEL_EVENT_SOUND_ZOMBIE_WOODEN_DOOR: i32 = 1010;
pub const LEVEL_EVENT_SOUND_ZOMBIE_DOOR_CRASH: i32 = 1012;
/// Destroy particles without the break sound; data is the broken block's
/// default state runtime ID.
pub const LEVEL_EVENT_PARTICLES_DESTROY_BLOCK_NO_SOUND: i32 = 2021;

// --- Despawn ------------------------------------------------------------------

/// A chunk tick range (simulation distance, chunks) below this caps the
/// instant-despawn distance at [`DESPAWN_SHORT_TICK_RANGE_DISTANCE`].
pub const DESPAWN_SHORT_TICK_RANGE: i32 = 5;
/// Instant-despawn distance when the chunk tick range is below 5.
pub const DESPAWN_SHORT_TICK_RANGE_DISTANCE: f64 = 44.0;

// --- Replication --------------------------------------------------------------

/// No move packet while summed rotation change is at most this (degrees) …
pub const NET_ROTATION_THRESHOLD: f32 = 4.0;
/// … and squared position change is at most this.
pub const NET_POSITION_THRESHOLD_SQ: f64 = 1.0e-4;
/// A motion packet is sent when velocity changed by more than this (squared).
pub const NET_VELOCITY_THRESHOLD_SQ: f64 = 0.04;

// --- Natural spawning (`entity::spawning`) --------------------------------------

/// Each tick every ticking chunk rolls `nextInt(SPAWN_TICK_ROLL)`; a spawn
/// attempt runs when the roll is at most [`SPAWN_TICK_ROLL_MAX`] (11 in 2000).
pub const SPAWN_TICK_ROLL: i32 = 2000;
pub const SPAWN_TICK_ROLL_MAX: i32 = 10;
/// Mobs are counted for the population caps in the square of chunks within
/// this many chunks of the spawning chunk (9 × 9).
pub const SPAWN_CENSUS_RADIUS_CHUNKS: i32 = 4;
/// A cluster never takes the spawnable mob count past this many.
pub const SPAWN_GLOBAL_MOB_LIMIT: u32 = 200;
/// Population cap per category in the census area for mobs spawned on the
/// surface, indexed by [`crate::entity::spawning::Category`] (animal,
/// monster, water_animal, villager, ambient, cat, pillager). A cap of 0
/// never spawns.
pub const MOBS_PER_CHUNK_SURFACE: [f32; 7] = [4.0, 8.0, 36.0, 0.0, 0.0, 4.0, 8.0];
/// The same caps for mobs spawned underground.
pub const MOBS_PER_CHUNK_UNDERGROUND: [f32; 7] = [4.0, 16.0, 36.0, 0.0, 2.0, 0.0, 8.0];
/// Naturally spawned mobs stand at the spawn block's corner plus this on x
/// and z (worlds of base game version 1.21.0 or later).
pub const SPAWN_POSITION_OFFSET: f64 = 0.49;
/// `minecraft:weight` when a condition has none.
pub const DEFAULT_SPAWN_WEIGHT: u32 = 100;
/// `minecraft:distance_filter` when a condition has none: no player closer
/// than `min`, the nearest player within `max` blocks.
pub const DEFAULT_SPAWN_DISTANCE_MIN: i32 = 24;
pub const DEFAULT_SPAWN_DISTANCE_MAX: i32 = 128;
/// An authored `distance_filter.max` is clamped to this (`min` to ≥ 0).
pub const SPAWN_DISTANCE_CAP: i32 = 128;
/// From this chunk tick range up, a spawn needs its chunk and the 8 around
/// it ticking. With exactly [`SPAWN_SHORT_TICK_RANGE`] the neighbours are not
/// checked but the player distance is capped at
/// [`SPAWN_SHORT_TICK_RANGE_DISTANCE`]; below that nothing spawns.
pub const SPAWN_FULL_TICK_RANGE: i32 = 5;
pub const SPAWN_SHORT_TICK_RANGE: i32 = 4;
pub const SPAWN_SHORT_TICK_RANGE_DISTANCE: i32 = 44;
/// Block material ordinals (`material.type`) the spawn block search treats
/// as open space: air, water, lava and bubble columns.
pub const SPAWN_OPEN_MATERIALS: [u8; 4] = [0, 5, 6, 18];
/// Material ordinals of water and lava (in-liquid spawn conditions).
pub const MATERIAL_WATER: u8 = 5;
pub const MATERIAL_LAVA: u8 = 6;
/// The bubble column's alone.
pub const MATERIAL_BUBBLES: u8 = 18;
/// Material ordinal of ice, which counts as a spawn block although it is not
/// a solid block.
pub const MATERIAL_ICE: u8 = 13;
/// Material ordinal of leaves: a spawn column whose top spawn block is
/// leaves keeps its next spawn block below on the surface.
pub const MATERIAL_LEAVES: u8 = 7;
// --- Flee sun (`behavior.flee_sun`, confirmed) --------------------------------

/// Candidate cover blocks drawn per attempt to start …
pub const FLEE_SUN_ATTEMPTS: u32 = 10;
/// … each `random(2 × range) - range` from the feet block on x/z and y.
pub const FLEE_SUN_RANGE_XZ: i32 = 10;
pub const FLEE_SUN_RANGE_Y: i32 = 3;

/// The overworld brightness ramp: the brightness each raw light level
/// `0..=15` stands for, `(1 - f) / (3f + 1)` with `f = 1 - level / 15`, as
/// the f32 values the game stores (confirmed).
pub const OVERWORLD_BRIGHTNESS_RAMP: [f32; 16] = [
    f32::from_bits(0x0000_0000),
    f32::from_bits(0x3c8f_b823),
    f32::from_bits(0x3d17_b426),
    f32::from_bits(0x3d70_f0f0),
    f32::from_bits(0x3daa_aaaa),
    f32::from_bits(0x3de3_8e3b),
    f32::from_bits(0x3e12_4923),
    f32::from_bits(0x3e37_cb7e),
    f32::from_bits(0x3e63_8e3b),
    f32::from_bits(0x3e8b_a2ea),
    f32::from_bits(0x3eaa_aaab),
    f32::from_bits(0x3ed0_97b5),
    f32::from_bits(0x3f00_0001),
    f32::from_bits(0x3f1e_79e8),
    f32::from_bits(0x3f47_1c71),
    f32::from_bits(0x3f80_0000),
];
/// A plain mob's walk-target value everywhere (confirmed). A naturally
/// spawned mob whose walk-target value at its feet is negative is refused.
pub const MOB_WALK_TARGET: f32 = 0.0;
/// A monster's walk-target value is this minus the brightness ramp at the
/// block (confirmed).
pub const MONSTER_WALK_TARGET_BASE: f32 = 0.5;
/// An animal's walk-target value with a grass block below (confirmed).
pub const ANIMAL_GRASS_WALK_TARGET: f32 = 10.0;
/// An animal's walk-target value elsewhere is the brightness ramp at the
/// block plus this (confirmed).
pub const ANIMAL_WALK_TARGET_OFFSET: f32 = -0.5;
/// An animal's or monster's walk-target value above a magma block, unless
/// it is fire immune (a grass block below an animal wins; confirmed).
pub const MAGMA_WALK_TARGET: f32 = -0.5;
/// A naturally spawned monster needs raw brightness below this at its feet
/// (confirmed).
pub const MONSTER_SPAWN_BRIGHTNESS_LIMIT: u8 = 8;
/// Ground no mob without fire immunity spawns on (confirmed).
pub const SPAWN_UNSAFE_GROUND: [&str; 3] = [
    "minecraft:magma",
    "minecraft:campfire",
    "minecraft:soul_campfire",
];
/// Blocks no mob spawns with its feet in: rails, buttons, pressure plates,
/// levers, tripwire hooks, campfires and the redstone components refuse
/// spawns (confirmed).
pub const SPAWN_REFUSING_BLOCKS: [&str; 48] = [
    "minecraft:acacia_button",
    "minecraft:acacia_pressure_plate",
    "minecraft:activator_rail",
    "minecraft:bamboo_button",
    "minecraft:bamboo_pressure_plate",
    "minecraft:birch_button",
    "minecraft:birch_pressure_plate",
    "minecraft:campfire",
    "minecraft:cherry_button",
    "minecraft:cherry_pressure_plate",
    "minecraft:crimson_button",
    "minecraft:crimson_pressure_plate",
    "minecraft:dark_oak_button",
    "minecraft:dark_oak_pressure_plate",
    "minecraft:detector_rail",
    "minecraft:golden_rail",
    "minecraft:heavy_weighted_pressure_plate",
    "minecraft:jungle_button",
    "minecraft:jungle_pressure_plate",
    "minecraft:lever",
    "minecraft:light_weighted_pressure_plate",
    "minecraft:mangrove_button",
    "minecraft:mangrove_pressure_plate",
    "minecraft:pale_oak_button",
    "minecraft:pale_oak_pressure_plate",
    "minecraft:polished_blackstone_button",
    "minecraft:polished_blackstone_pressure_plate",
    "minecraft:poplar_button",
    "minecraft:poplar_pressure_plate",
    "minecraft:powered_comparator",
    "minecraft:powered_repeater",
    "minecraft:rail",
    "minecraft:redstone_block",
    "minecraft:redstone_torch",
    "minecraft:redstone_wire",
    "minecraft:soul_campfire",
    "minecraft:spruce_button",
    "minecraft:spruce_pressure_plate",
    "minecraft:stone_button",
    "minecraft:stone_pressure_plate",
    "minecraft:tripwire_hook",
    "minecraft:unlit_redstone_torch",
    "minecraft:unpowered_comparator",
    "minecraft:unpowered_repeater",
    "minecraft:warped_button",
    "minecraft:warped_pressure_plate",
    "minecraft:wooden_button",
    "minecraft:wooden_pressure_plate",
];
/// A mob that the wither effect can affect does not spawn with its feet in
/// this block (confirmed).
pub const SPAWN_WITHER_ROSE: &str = "minecraft:wither_rose";

// --- Environment filters (`mob::events`) ---------------------------------------

/// `is_underwater`: the actor's breathing point (a mob's sits at
/// [`MOB_EYE_HEIGHT_RATIO`] of its height above the feet, a player's at the
/// eye) is under water when the block holding it is water and the point is
/// below `block_y + 1 - (level - 1) / UNDERWATER_LEVEL_STEPS`, where `level`
/// is `liquid_depth + 1` (falling water, depth 8 and up, counts as level 1,
/// a full block) (confirmed; the mob breathing-point height is provisional,
/// see [`MOB_EYE_HEIGHT_RATIO`]).
pub const UNDERWATER_LEVEL_STEPS: f64 = 9.0;

// --- Equipment (`mob::gear`, `minecraft:behavior.pickup_items`) -----------------

/// The only item a mob holds in the off hand when it equips a picked-up
/// item; every other held item goes to the main hand (confirmed).
pub const SHIELD_ITEM: &str = "minecraft:shield";
/// The item tag of every banner.
pub const BANNER_TAG: &str = "minecraft:banner";
/// Death drop chance of an equipment slot without an authored
/// `slot_drop_chance` (confirmed).
pub const GEAR_DEFAULT_DROP_CHANCE: f32 = 0.25;
/// Drop chance added per Looting level of the killer's weapon (confirmed).
pub const GEAR_LOOTING_DROP_BONUS: f32 = 0.01;
/// A non-guaranteed damageable equipment drop is worn down to wear
/// (`Damage`) `max_damage - r`, `r` uniform in `0..=k` with `k` uniform in
/// `0..max(max_damage, this) - 3`, so it keeps `r` durability (confirmed).
pub const GEAR_DROP_MIN_MAX_DAMAGE: i32 = 4;
/// `MobEquipment` container id of a mob's off hand in the inventory send
/// (confirmed).
pub const GEAR_OFFHAND_CONTAINER: u8 = 119;
/// `MobEquipment` container id of an armour slot equipped by
/// `behavior.equip_item` (confirmed; its selected-slot field, sent equal to
/// the slot, is provisional: no capture of the packet was retained).
pub const GEAR_ARMOUR_CONTAINER: u8 = 120;
/// `pickup_based_on_chance`: the mob may pick items up when a spawn-time
/// roll is below this times the clamped regional difficulty (confirmed).
pub const PICKUP_LOOT_CHANCE: f32 = 0.55;
/// Ticks before `behavior.pickup_items` first re-paths (confirmed).
pub const PICKUP_REPATH_START_TICKS: i32 = 10;
/// Re-path delay: uniform `0..PICKUP_REPATH_RANDOM` plus a base by the
/// squared distance to the item (confirmed).
pub const PICKUP_REPATH_RANDOM: i32 = 7;
pub const PICKUP_REPATH_NEAR_TICKS: i32 = 4;
pub const PICKUP_REPATH_MID_TICKS: i32 = 9;
pub const PICKUP_REPATH_FAR_TICKS: i32 = 14;
/// Squared distances beyond which the mid / far bases apply (confirmed).
pub const PICKUP_REPATH_MID_DIST_SQ: f64 = 256.0;
pub const PICKUP_REPATH_FAR_DIST_SQ: f64 = 1024.0;
/// Extra delay after a failed re-path (confirmed).
pub const PICKUP_REPATH_FAIL_TICKS: i32 = 15;
/// Head turn speed toward the item, degrees per tick (confirmed: 30, the
/// same both axes).
pub const PICKUP_HEAD_TURN: f32 = 30.0;

// --- Ranged attacks (`mob::ai::ranged`, `mob::combat::ranged`) ---------------------

/// Held items `has_ranged_weapon` counts (measured: a BDS 1.26.51 skeleton
/// whose hand is replaced keeps shooting with a bow only; with a crossbow,
/// trident, snowball, stick or nothing it never shoots and its ranged goal
/// never raises `FACING_TARGET_TO_RANGE_ATTACK`, `sweep.py ranged --items
/// weapon`).
pub const RANGED_WEAPONS: [&str; 1] = ["minecraft:bow"];
/// A shot waits one tick more than its `attack_interval`: BDS 1.26.51
/// skeletons, strays, bogged and parched shoot every 61 / 71 ticks on easy
/// and normal and every 41 / 51 on hard (intervals 3 / 3.5 / 2 / 2.5 s),
/// the first shot one tick later still after the target is taken
/// (measured: `sweep.py ranged`, every difficulty).
pub const RANGED_RELOAD_EXTRA_TICKS: i32 = 1;
/// The projectile starts this far from the shooter's feet, horizontally,
/// toward the target's feet (measured: the BDS 1.26.51 off-axis, diagonal
/// and raised shots land on it to 1e-6) …
pub const RANGED_SHOT_FORWARD: f64 = 1.0;
/// … at this fraction of the shooter's height above its feet, plus the
/// projectile's own `offset` (measured: arrows of the 1.9-tall skeleton
/// family start 1.61 above the feet with the arrow's -0.1 offset).
pub const RANGED_SHOT_EYE_RATIO: f64 = 0.9;
/// The projectile is created at the shooter's feet with the centre of its
/// box this far up, and only then moved to its start: its `disappeared`
/// sound plays there (measured on the 1.9-tall skeleton family).
pub const RANGED_SHOT_CREATED_CENTRE: f64 = 0.9;
// A shot aims at the centre of the target's box along the drag-free
// parabola of the projectile's power and gravity, measured from the
// shooter's horizontal position (`combat::ranged::aim_direction`; measured:
// BDS 1.26.51 hard shots at a pinned player 4 to 12 blocks away and up to 6
// blocks above or below the skeleton fit it with chi²/dof 0.44 over 8
// geometries and 121 shots).
/// Each axis of a shot's unit direction gets a gaussian times this times
/// the projectile's uncertainty (measured: the BDS 1.26.51 spread is
/// 0.0070 to 0.0080 per uncertainty on easy, normal and hard, gaussian:
/// kurtosis 3.2 over 91 shots, past the bound of a triangle draw).
pub const RANGED_SPREAD_SCALE: f64 = 0.0075;
/// `difficulty_randomization: multiplicative` (a mob's arrows): the speed
/// damage multiplier is scaled by `1 + this × difficulty` (easy 1 … hard
/// 3) …
pub const SHOT_DAMAGE_PER_DIFFICULTY: f32 = 0.05;
/// … plus a uniform draw within ± this (measured: 291 BDS 1.26.51 skeleton
/// arrow hits on a pinned player, the hit damage `ceil(speed × 2 × f)`
/// fitted by maximum likelihood: mean factor 1.035 / 1.095 / 1.155 on easy
/// / normal / hard, uniform width 0.45; a gaussian of sd 0.13 fits 1.5 log
/// units worse, so the shape of the draw is provisional).
pub const SHOT_DAMAGE_SPREAD: f32 = 0.225;
/// The tipped arrows mobs shoot whose hit was measured, by aux value
/// (potion data value + 1): long slowness (stray), poison (bogged) and
/// weakness (parched). Their effects are the potion's
/// ([`potion_effects`](crate::server::game::item_use::food::potion_effects))
/// for a [`TIPPED_ARROW_DURATION_DIVISOR`]th of its duration; a shooter
/// with any other aux is refused.
pub const MEASURED_TIPPED_ARROWS: [u8; 3] = [19, 26, 35];
/// A tipped arrow's hit lasts this fraction of its potion's duration
/// (measured: BDS 1.26.51 stray, bogged and parched hits on the sweep
/// player sent `MobEffect` adds of 600, 112 and 225 ticks on every
/// difficulty: 4800, 900 and 1800 divided by 8, rounded down).
pub const TIPPED_ARROW_DURATION_DIVISOR: u32 = 8;
/// A shot plays this unnamed sound (no actor) at the centre of the
/// shooter's box, before the shooter's own `sound` (measured: BDS 1.26.51
/// sends `undefined` with an empty actor identifier on every shot).
pub const RANGED_SHOT_SOUND: &str = "undefined";

/// How far up the shooter's box a projectile anchored to its `middle`
/// starts, plus the projectile's `offset` (the fireballs); provisional: the
/// published meaning of the anchor, no such shot is captured.
pub const RANGED_SHOT_MIDDLE_RATIO: f64 = 0.5;
/// The actor sound events of a mob whose `minecraft:shooter` names no sound:
/// as it shoots (the blaze, the ghast and the snow golem), and as the ghast
/// starts showing its charge (BDS 1.26.71 sent them for the blaze and the ghast,
/// `mob/testdata/bds-1.26.71-nether.json`; the snow golem's is provisional).
pub const MOB_SHOOT_SOUND: &str = "shoot";
pub const MOB_CHARGE_SOUND: &str = "warn";
/// The actor sound event of the iron golem as it hits; provisional as
/// [`MOB_SHOOT_SOUND`].
pub const MOB_THROW_SOUND: &str = "throw";

// --- The blaze and the iron golem (`mob::ai::{hover, golem}`) ------------------

/// The hovering of the blaze class (`mob::ai::hover`; BDS 1.26.71: 533 heights
/// over cows and chickens, the offset's mean 0.71 and deviation 2.8, both to
/// about 0.12; provisional: that the draw is gaussian, a triangular one as Java
/// Edition's fits no worse but would have to end at 7.4 and 8.2 was drawn).
pub const BLAZE_HOVER: super::native::HoverClass = super::native::HoverClass {
    offset: 0.7,
    offset_deviation: 2.8,
    redraw_ticks: 100,
    speed: 0.1,
};
/// A blaze without a target loses this share of its fall each tick (BDS
/// 1.26.71: it falls at 0.1142 blocks a tick in the end, (v + 0.08) × 0.98 × 0.6).
pub const BLAZE_FALL_DRAG: f64 = 0.4;
/// `behavior.move_towards_target` walks to a random point this many blocks
/// off on x and z, and on y; provisional: Java Edition's goal.
pub const MOVE_TOWARDS_TARGET_XZ: i32 = 16;
pub const MOVE_TOWARDS_TARGET_Y: i32 = 7;

// --- Potion drinking (`mob::ai::potion`) ------------------------------------------

/// A drinking mob holds the potion for this many ticks (BDS 1.26.51 witch
/// sweep, `docs/research/witch-bds-1.26.51.md`).
pub const DRINK_TICKS: u32 = 33;
/// It looks for a potion to drink every so many ticks of its age, on the
/// ticks that leave [`DRINK_SEARCH_PHASE`]: the sweep's first drinks began
/// at ticks 17, 23, 29 and 191.
pub const DRINK_SEARCH_INTERVAL_TICKS: u64 = 6;
pub const DRINK_SEARCH_PHASE: u64 = 4;
/// What it holds while it drinks.
pub const POTION_ITEM: &str = "minecraft:potion";
/// Played as it starts; the client has it for the witch alone. When BDS
/// plays it is not measured.
pub const DRINK_SOUND: &str = "drink";
/// A mob's milk and its sound (`behavior.drink_milk`).
pub const MILK_ITEM: &str = "minecraft:milk_bucket";
pub const MILK_SOUND: &str = "drink.milk";
/// The wandering trader's sounds as it turns invisible and visible; provisional:
/// the vanilla resource pack defines them, no capture shows them sent.
pub const VANISH_SOUND: &str = "disappeared";
pub const APPEAR_SOUND: &str = "reappeared";
/// The chance that a trader killed as it drinks drops the drink; provisional:
/// the Minecraft Wiki's for Bedrock.
pub const TRADER_DRINK_DROP: f32 = 0.25;
/// The share of magic damage a witch takes (BDS 1.26.51: `/damage` 20 magic
/// took 3 health, Instant Damage II 1.8 and each poison hit 0.15, while 5
/// `entity_attack` and 10 `wither` landed in full).
pub const WITCH_MAGIC_DAMAGE_SHARE: f32 = 0.15;
/// How fast a caster turns its head to its target, degrees a tick (the
/// published `y_max_head_rotation` of the attack goals).
pub const SPELL_HEAD_TURN: f32 = 30.0;
/// A mob's crossbow shot, in place of the shooter's own sound (BDS 1.26.71: piglin and
/// pillager, `mob/testdata/bds-1.26.71-nether.json`).
pub const CROSSBOW_SHOT_SOUND: &str = "shoot";

// --- Silverfish (`mob::ai::silverfish`, `mob::life::infested`) ---------------------

/// The merge goal tries to merge on one roll in this many per tick it may
/// start, then draws one of the feet block's six faces (BDS 1.26.51: 101
/// silverfish in 1 × 1 pits with five host faces waited 8.9 ticks on
/// average; the most likely whole roll is 8, with 9 close and 10 about two
/// standard errors off).
pub const SILVERFISH_MERGE_ROLL: u32 = 8;
/// Ticks from the wake-up goal's start to its first scan, and between
/// scans (BDS 1.26.51: hurt on tick 40, blocks broke on 60, 80, 100, …).
pub const SILVERFISH_WAKE_INTERVAL_TICKS: u32 = 20;
/// How far the wake-up scan reaches along x and z (BDS 1.26.51: blocks 10
/// away broke, 11 and 12 away never did).
pub const SILVERFISH_WAKE_RANGE_XZ: i32 = 10;
/// How far the wake-up scan reaches along y (BDS 1.26.51: 5 above broke, 6
/// above never did).
pub const SILVERFISH_WAKE_RANGE_Y: i32 = 5;
/// Half a silverfish's width: how far it is pushed out of the infested block
/// that lets it out (BDS 1.26.51: every released silverfish's `AddActor`;
/// `mob::life::infested::released_at`).
pub const SILVERFISH_RELEASE_PUSH: f32 = 0.2;

// --- Wall climbing (`minecraft:navigation.climb`, `systems::physics`) ---------------

/// A climbing wall climber whose move is blocked horizontally leaves the move
/// rising at this speed, with no gravity or drag that tick (BDS 1.26.51: a
/// spider walking into a wall rises exactly 0.2 a tick from its second tick
/// against it, and 0.1176 = (0.2 − 0.08) × 0.98 on the tick after it clears
/// the top).
pub const CLIMB_SPEED: f64 = 0.2;

// --- Filters -----------------------------------------------------------------------

/// `is_snow_covered` holds in a biome colder than this: where the weather's
/// snow falls ([`crate::world::weather::sky`]). It also decides where white
/// rabbits spawn, which coat a rabbit wears and the rider of a spider jockey
/// (a stray where snow falls); every biome the vanilla pack tags
/// `spawns_white_rabbits` is colder.
pub const SNOW_TEMPERATURE: f32 = crate::world::weather::sky::FREEZE_TEMPERATURE;
/// `was_last_hurt_by` remembers a hurt this many ticks: BDS 1.26.71's armadillo
/// uncurled beside the player who had hit it 402 ticks before, on a look it
/// takes every 4.
pub const LAST_HURT_BY_TICKS: u64 = 400;

// --- Hopping walkers (`mob::ai::skip`, the rabbit) ---------------------------------

/// A mob with `minecraft:jump.dynamic` sets out with its fast hop when its
/// goal's speed multiplier is above this: on BDS 1.26.71 rabbits did at 0.75
/// (to a mate), 1 and 2.2, and not at 0.6 (strolling).
pub const SKIP_FAST_MULTIPLIER: f32 = 0.6;
/// A hop's speed is the movement speed times its distance scale times this
/// (BDS 1.26.71: first steps of 0.608 and 0.127 blocks, for scales of 1.75
/// and 0.8).
pub const SKIP_SPEED_SCALE: f32 = 1.5;
/// The jump of such a mob onto a block (BDS 1.26.71: 1.153 blocks high).
pub const SKIP_STEP_POWER: f32 = 0.4;

// --- Raiding gardens (`mob::ai::raid_garden`) ---------------------------------------

/// How high the eating mob looks above the crop's block.
pub const RAID_HEAD_TURN: f32 = 10.0;

// --- Ramming (`mob::ai::ram`, `mob::combat::ram`, the goat) --------------------------

/// Ticks a goat stands with its head lowered before it charges. BDS 1.26.51
/// raised `RAM_ATTACK` 34 ticks before every hit; the walk from the ram
/// distance (7 blocks) takes the other 14 (research note
/// `tadpole-and-vex-bds-1.26.51.md`; BDS 1.26.71's stand as long).
pub const RAM_WINDUP_TICKS: u32 = 20;
/// A charge runs this far past the point its target stood at when it began.
/// Provisional: not measured.
pub const RAM_OVERRUN: f64 = 1.0;
/// A charge that meets nothing ends after this many ticks. A bound of ours.
pub const RAM_MAX_CHARGE_TICKS: u32 = 60;
/// While running closer, a new path every this many ticks.
pub const RAM_REPATH_TICKS: u32 = 10;
/// A charging mob looks this far ahead for a wall.
pub const RAM_WALL_PROBE: f64 = 0.1;
/// ... and hops a block it will reach within this many ticks.
pub const RAM_HOP_TICKS: f64 = 4.0;
/// The horizontal speed a ram gives its target is this times the authored
/// `knockback_force`: BDS 1.26.51 threw the player about 2 blocks a tick with
/// force 2.5. Provisional: read off a moving player, and one force only.
pub const RAM_KNOCKBACK_SPEED: f64 = 0.8;
/// The horns a goat spawns with (`GOAT_HORN_COUNT` of the BDS 1.26.51
/// summon).
pub const GOAT_HORNS: i32 = 2;
/// The goat's `VARIANT` when it screams (`goat_screamer`).
pub const SCREAMING_GOAT_VARIANT: i32 = 1;
/// The goat horn item data a ram drops, for a goat that does not scream and
/// for one that does. Provisional: Java Edition's regular and screaming
/// horns, in the order of the horn's data values.
pub const GOAT_HORN_DATA: std::ops::RangeInclusive<i16> = 0..=3;
pub const SCREAMING_GOAT_HORN_DATA: std::ops::RangeInclusive<i16> = 4..=7;
/// Blocks that snap a horn off a goat ramming them. Provisional: Java
/// Edition's `snaps_goat_horn` block tag.
pub const HORN_BREAKING_BLOCKS: [&str; 15] = [
    "minecraft:stone",
    "minecraft:packed_ice",
    "minecraft:coal_ore",
    "minecraft:iron_ore",
    "minecraft:copper_ore",
    "minecraft:emerald_ore",
    "minecraft:oak_log",
    "minecraft:spruce_log",
    "minecraft:birch_log",
    "minecraft:jungle_log",
    "minecraft:acacia_log",
    "minecraft:dark_oak_log",
    "minecraft:mangrove_log",
    "minecraft:cherry_log",
    "minecraft:pale_oak_log",
];

// --- Jumping to blocks (`mob::ai::jump_to_block`, the goat) --------------------------

/// Blocks tried, one a tick, before the goal waits out another cooldown.
/// Provisional: Java Edition's long jump.
pub const JUMP_TO_BLOCK_TRIES: u32 = 20;
/// Random spots looked at to find one block to try.
pub const JUMP_TO_BLOCK_SAMPLES: u32 = 10;
/// How steep a goat jumps, degrees above the horizon: each of four jumps on BDS
/// 1.26.71, two of them 6 blocks across and 3 up, was within half a degree of
/// this. What it does when that angle leads nowhere is not measured.
pub const JUMP_TO_BLOCK_ANGLE: f64 = 80.0;
/// Ticks a goat stands before it jumps: BDS 1.26.71's came to a halt 46 and 47
/// ticks before their jumps.
pub const JUMP_TO_BLOCK_WINDUP_TICKS: u32 = 46;
/// A jump clears its target's height by this much.
pub const JUMP_TO_BLOCK_CLEARANCE: f64 = 0.1;
/// The level sounds of a goat's long jump and of a horn breaking off; the
/// names are the published ones, that BDS sends them is not measured.
pub const JUMP_TO_BLOCK_SOUND: &str = "jump_to_block";
pub const HORN_BREAK_SOUND: &str = "horn_break";
/// A flight is worked out for at most this many ticks.
pub const JUMP_TO_BLOCK_MAX_TICKS: u32 = 80;

// --- Leaping (`behavior.leap_at_target`, `mob::ai::leap`) --------------------------

/// A leap starts with the target at least this far (squared, from the mob's
/// feet to a player's eyes) ...; provisional within the measured bracket:
/// a BDS 1.26.51 spider leapt at 2.4 (`approach-4`), and another did not in
/// five ticks from 0.9 to 1.9 (`approach-1`).
pub const LEAP_MIN_DISTANCE_SQ: f64 = 2.25;
/// ... and at most this; provisional within the measured bracket: BDS
/// 1.26.51 spiders 3.9 from the player's eyes (squared 14.9) leapt, 4.8 and
/// 5.7 away (squared 22.9 and 32.9) never did in 40 cycles.
pub const LEAP_MAX_DISTANCE_SQ: f64 = 16.0;
/// One roll in this many per tick starts a leap; provisional: the six
/// leaps of the sweeps came within a few ticks after they could, too few
/// to fit a rate.
pub const LEAP_CHANCE: u32 = 5;
/// A leap's horizontal speed toward the target (BDS 1.26.51: exactly 0.4
/// from a standing start).
pub const LEAP_HORIZONTAL_SPEED: f64 = 0.4;
/// ... to which the mob's own horizontal velocity is added this many times
/// (BDS 1.26.51: 1.2 on both axes of the leap `approach-1` made in mid-air).
/// One leap of one spider: provisional for every other mob that leaps.
pub const LEAP_KEEPS: f64 = 1.2;

// --- Teleporting (`minecraft:teleport`, `mob::life::teleport`) ---------------------

/// The level event a teleport sends at the old and at the new feet, data 0
/// (BDS 1.26.51: every enderman teleport of `sweep.py enderman`).
pub const TELEPORT_LEVEL_EVENT: i32 = 1018;
/// The generic level event of a teleport's trail particles (BDS 1.26.51).
pub const TELEPORT_TRAIL_EVENT: i32 = 2023;
/// The trail's particle `Count` (BDS 1.26.51).
pub const TELEPORT_TRAIL_COUNT: i32 = 128;
/// The trail's `DirScale` (BDS 1.26.51).
pub const TELEPORT_TRAIL_SCALE: f32 = 0.2;
/// A spot is bright for a teleporting mob from this light at its feet on, and
/// dark below it; provisional, unmeasured threshold: the daylight-burning
/// brightness (above 0.5 on the ramp). BDS 1.26.51's rates at light 12 to 15
/// (light blocks three over the feet, the sky at noon) and at 0 to 4 (a roof,
/// midnight) fit either side of it.
pub const TELEPORT_LIGHT_BRIGHTNESS: u8 = 12;

// --- Looked at (`minecraft:looked_at`, `mob::life::looked_at`) ----------------------

/// A looking player's sight line aims this far up the mob's box, as a
/// fraction of its height (BDS 1.26.51, `sweep.py enderman --items look`:
/// 2.545 to 2.6 above the 2.9-tall enderman's feet fit every look, not its
/// 2.465 eye; 2.55, Java Edition's enderman eye height, is the value chosen
/// inside that range).
pub const LOOKED_AT_POINT_RATIO: f64 = 2.55 / 2.9;

/// A hurt makes this many teleport attempts in its tick (BDS 1.26.51,
/// `sweep.py enderman --items hurtnear`: 64, 120 and 54 of 240 hurts on the
/// superflat moved the enderman 0, 1 and 2 times, where half the targets
/// fail).
pub const HURT_TELEPORT_ATTEMPTS: u32 = 2;

/// A projectile about to hit a mob with `teleports_on_projectile_hit` makes
/// it try this many teleports. BDS 1.26.51's enderman dodged 166 of 300 and
/// 171 of 179 arrows where one attempt landed 1.3 and 4.8 % of the time, which
/// 63 attempts (50 to 77) explain (`bds-1.26.51-enderman-more.json`), and none
/// in the sealed room of `sweep.py enderman --items dodgesealed`.
pub const PROJECTILE_DODGE_ATTEMPTS: u32 = 64;

/// A teleport toward a far target lands up to this far off its aim on each
/// axis; provisional: Java Edition's enderman (4, 8 and 4). BDS 1.26.51
/// landed its six aimed teleports within 3.4 blocks of the aim sideways.
pub const TELEPORT_TOWARD_JITTER: glam::DVec3 = glam::DVec3::new(4.0, 8.0, 4.0);

// --- Slimes and magma cubes (`mob::ai::hop`, `mob::life::split`) ------------------

/// A dying slime or magma cube bigger than the smallest size leaves this
/// many children at least and at most (BDS 1.26.51, `sweep.py slime
/// --items split`: 18, 26 and 16 of 60 splits left 2, 3 and 4 children, and
/// none any other number).
pub const SPLIT_MIN_CHILDREN: u32 = 2;
pub const SPLIT_MAX_CHILDREN: u32 = 4;
/// Split children stand this far above the floor of the block the body
/// ended in, at its centre on x and z (BDS 1.26.51: every child `AddActor`
/// of the split sweeps).
pub const SPLIT_CHILD_RISE: f64 = 0.5;
/// A chunk's slime-chunk generator is seeded with
/// `chunk_x × SLIME_CHUNK_SEED_MULTIPLIER ^ chunk_z`, and the chunk is a
/// slime chunk when its first output is a multiple of
/// [`SLIME_CHUNK_CHANCE`] (`entity::spawning::slime_chunk`; every slime of
/// the BDS 1.26.51 `sweep.py slime-spawn` runs stood in such a chunk).
pub const SLIME_CHUNK_SEED_MULTIPLIER: u32 = 0x1f1f_1f1f;
pub const SLIME_CHUNK_CHANCE: u32 = 10;
/// The slime's native spawn check passes in a slime chunk only for feet
/// below this height (provisional: the superflat floor the spawn sweep
/// measured is far below it; the bound itself is not measured).
pub const SLIME_CHUNK_MAX_FEET_Y: i32 = 40;
/// A magma cube's jump impulse grows by this per size step (`VARIANT`) above
/// the authored `jump.static` power (BDS 1.26.51, `sweep.py slime --items
/// hop`: first-tick rises 0.52, 0.62 and 0.82 for sizes 1, 2 and 4).
pub const MAGMA_CUBE_JUMP_PER_SIZE: f64 = 0.1;
/// `CLIENT_EVENT` values a slime class sends: on the tick it leaves the
/// ground, and on the tick it lands (BDS 1.26.51: every hop of the hop
/// sweeps; 0 in the summon).
pub const SLIME_CLIENT_EVENT_LEFT_GROUND: i8 = 2;
pub const SLIME_CLIENT_EVENT_LANDED: i8 = 1;
/// The magma cube class starts with this `FALL_DAMAGE_MULTIPLIER` (BDS
/// 1.26.51: the native magma cube summon; its definition's fall damage
/// sensor deals none either way).
pub const MAGMA_CUBE_FALL_DAMAGE_MULTIPLIER: f32 = 0.0;

// --- Flyers (`mob::ai::fly`, the bat) -------------------------------------------

/// The bat class's vertical air drag is this times the 0.91 every axis of a
/// float-navigating flyer keeps (BDS 1.26.51, `sweep.py bat`: the bat's
/// vertical motion kept 0.546 a tick on every tick it did not push).
pub const BAT_FLIGHT_VERTICAL_FACTOR: f64 = 0.6;
/// The chance per tick that a flying bat under a solid block starts resting
/// (BDS 1.26.51, `sweep.py bat --items low`: 21 bats in a room one block
/// tall settled after 3 to 288 ticks, and two had not after 280; the rate
/// they fit is about 1 in 90).
pub const BAT_REST_CHANCE: f32 = 0.01;
/// A resting bat wakes when a player's eyes come closer than this to its
/// feet (BDS 1.26.51, `sweep.py bat --items wake,canopy`).
pub const BAT_WAKE_RANGE: f64 = 4.0;
// --- The vex (`mob::ai::vex`) -----------------------------------------------
/// The vex's move control pushes movement x speed multiplier x this a tick
/// toward its point (BDS 1.26.51, `sweep.py vex`: 0.0125 while it wanders,
/// 0.05 while it charges, with `minecraft:movement` 1).
pub const VEX_PUSH_SCALE: f64 = 0.05;
/// The speed multiplier of the vex's native wander (0.0125 / 0.05).
pub const VEX_WANDER_SPEED: f64 = 0.25;
/// The chance per tick that a vex with no point starts a wander (BDS
/// 1.26.51: 44 waits after an arrival averaged 7.6 samples, from 1 to 35).
pub const VEX_WANDER_CHANCE: f32 = 1.0 / 7.0;
/// A wander point is the centre of a block within this many blocks of the
/// vex's block on x and z (BDS 1.26.51: every measured point within 7).
pub const VEX_WANDER_XZ: i32 = 7;
/// ... and on y (every measured point within 5).
pub const VEX_WANDER_Y: i32 = 5;
/// The vex's move control lets its velocity drop to this share on the tick
/// it arrives (BDS 1.26.51: 0.455 = 0.5 x 0.91 of the last move).
pub const VEX_ARRIVAL_SLOWDOWN: f64 = 0.5;
/// A charging vex steers again at its target's eyes while their feet are
/// within this distance (3 blocks).
pub const VEX_CHARGE_STEER_DIST: f64 = 3.0;
/// A charging vex flies at this far below its target's eyes (BDS 1.26.51:
/// 1.52 above a player's feet in 33 charges, `sweep.py vex --items charge`).
pub const VEX_CHARGE_AIM_DROP: f64 = 0.1;

// --- Pets (`mob::life::pets`, `mob::ai::{owner, beg, ocelot_attack}`) -------
//
// Measured on BDS 1.26.71 (`docs/research/animals-bds-1.26.71.md`).

/// A pet farther from its owner than this, cell to cell, looks for no way and
/// teleports: from 16.2 blocks off (16 cells) it walked, from 16.5 (17 cells)
/// it did not, nor from 12 on both axes.
pub const PET_WALKS_WITHIN: f64 = 16.0;
/// A following pet's teleport lands this many blocks beyond where it stops
/// following: 4 off for wolves and cats, which stop at 2, 3 for parrots.
pub const PET_LANDS_BEYOND_STOP: i32 = 2;
/// How far from the owner `behavior.teleport_to_owner` lands (44 teleports).
pub const PET_FLEES_TO_WITHIN: i32 = 2;
/// How far off the middle of its block a teleport lands at most.
pub const PET_LANDS_BESIDE: f64 = 0.05;
/// Upper bound of the authored teleport distance, so a pack cannot make a
/// pet land in chunks far from its owner. Ours.
pub const PET_TELEPORT_MAX_RING: i32 = 16;
/// Ticks a pet walking to its owner waits between two path searches: one every
/// 11 (16 turns of an owner that jumped aside). A cat after its prey is taken
/// to do the same.
pub const PET_REPATH_TICKS: u32 = 10;
/// Head turn of a pet looking at its owner or at food, degrees per tick.
/// Provisional: Java Edition's 10.
pub const PET_HEAD_TURN: f32 = 10.0;
/// Mobs a pet leaves alone although they hurt its owner.
pub const PET_NEVER_FIGHTS: [unastar_data::actor_identifiers::ActorType; 1] =
    [unastar_data::actor_identifiers::ActorType::Ghast];
/// Mobs a pet leaves alone although its owner hits them. A creeper that hurt
/// the owner it does attack.
pub const PET_NEVER_JOINS_AGAINST: [unastar_data::actor_identifiers::ActorType; 2] = [
    unastar_data::actor_identifiers::ActorType::Creeper,
    unastar_data::actor_identifiers::ActorType::Ghast,
];
/// Mobs that stay on their feet when they are tamed: wolves and parrots do,
/// where a cat sits down (BDS 1.26.71: 9, 3 and 8 of them).
pub const PET_STANDS_WHEN_TAMED: [unastar_data::actor_identifiers::ActorType; 2] = [
    unastar_data::actor_identifiers::ActorType::Wolf,
    unastar_data::actor_identifiers::ActorType::Parrot,
];

/// The cat and ocelot classes start with this `FALL_DAMAGE_MULTIPLIER` (BDS
/// 1.26.51: their native summons).
pub const CAT_FALL_DAMAGE_MULTIPLIER: f32 = 0.0;

/// The bat class starts with this `FALL_DAMAGE_MULTIPLIER` (BDS 1.26.51:
/// the native bat summon; its definition's fall damage sensor deals none
/// either way).
pub const BAT_FALL_DAMAGE_MULTIPLIER: f32 = 0.0;

// --- Blocks acting on mobs (`systems::physics::contact`, `mob::environment`) --------
//
// A mob is held, slowed and carried by blocks as BDS 1.26.51 holds, slows and
// carries a player, whose rules the movement differential confirmed bit for
// bit (`unastar_rules::movement`, `tools/movement-diff`); no capture has a mob
// in these blocks, so each one is provisional for mobs. The tests of
// `systems::physics::contact` move a mob and the player's simulation side by
// side.

/// The share of its velocity a body keeps in a cobweb, x, y and z; the
/// velocity is 0 after the move.
pub const COBWEB_HOLD: [f64; 3] = [0.25, 0.05, 0.25];
/// ... with powder snow in the block its feet are in ...
pub const POWDER_SNOW_HOLD: [f64; 3] = [0.9, 1.5, 0.9];
/// ... and in a sweet berry bush.
pub const SWEET_BERRY_HOLD: [f64; 3] = [0.8, 0.75, 0.8];
/// A body that has fallen farther than this lands on powder snow, at
/// [`POWDER_SNOW_LANDING_TOP`] of the block, before it sinks in.
pub const POWDER_SNOW_LANDING_FALL: f64 = 2.5;
pub const POWDER_SNOW_LANDING_TOP: f64 = 0.9;
/// A jump inside scaffolding climbs at this speed.
pub const SCAFFOLDING_CLIMB_SPEED: f64 = 0.15;
/// Soul sand's friction is this much higher for the acceleration only.
pub const SOUL_SAND_ACCELERATION: f64 = 1.225;
/// Standing on slime or honey keeps `STICKY_GROUND_KEEP + |v.y| ×
/// STICKY_GROUND_VERTICAL` of the horizontal velocity while `|v.y|` is below
/// [`STICKY_GROUND_MAX_VERTICAL`].
pub const STICKY_GROUND_KEEP: f64 = 0.4;
pub const STICKY_GROUND_VERTICAL: f64 = 0.2;
pub const STICKY_GROUND_MAX_VERTICAL: f64 = 0.1;
/// Beside a honey block's side a body keeps this much of its horizontal
/// velocity and slides down no faster than [`HONEY_SLIDE_SPEED`].
pub const HONEY_SIDE_KEEP: f64 = 0.4;
pub const HONEY_SLIDE_SPEED: f64 = 0.12;
/// A jump from honey is this much of a jump.
pub const HONEY_JUMP: f64 = 0.6;

/// What a tick in powder snow adds to a mob's freezing strength (actor data
/// `FREEZING_EFFECT_STRENGTH`, 1 at most): 1/140, added up as a float (BDS
/// 1.26.51, a player, 41 ticks to the last bit;
/// `player_life/testdata/bds-1.26.51-movement.json`, phase `powder_snow_10`).
pub const FREEZE_PER_TICK: f32 = 1.0 / 140.0;
/// The modifier freezing puts on `minecraft:movement`: this times the
/// strength is taken off the speed (same capture).
pub use unastar_rules::movement::FREEZE_SLOWDOWN;
pub const FREEZE_MODIFIER: (&str, &str) = ("Freeze effect", "f1800c58-22ab-11eb-adc1-0242ac120002");
/// The strength lost a tick out of the snow; provisional: Java Edition (two
/// ticks of freezing).
pub const THAW_PER_TICK: f32 = 2.0 / 140.0;
/// A frozen mob is hurt by this every [`FREEZE_DAMAGE_INTERVAL`] ticks of
/// its age; provisional: Minecraft Wiki "Damage" (1 every 40 ticks).
pub const FREEZE_DAMAGE: f32 = 1.0;
pub const FREEZE_DAMAGE_INTERVAL: u64 = 40;
/// ... times this with `minecraft:freezing_vulnerable`; provisional:
/// Minecraft Wiki "Damage" (blazes, magma cubes and striders take 5).
pub const FREEZE_VULNERABLE_FACTOR: f32 = 5.0;
/// The item tag of the armour that keeps its wearer from freezing.
pub const FREEZE_PROOF_ARMOUR_TAG: &str = "minecraft:leather_tier";

/// Damage of a tick in a block a mob cannot breathe in, under the hurt
/// timer (so every 10 ticks; BDS 1.26.71, `mob/testdata/bds-1.26.71-nether.json`).
pub const SUFFOCATION_DAMAGE: f32 = 2.0;

/// Damage of a tick moving inside a grown sweet berry bush, under the hurt
/// timer; provisional: Minecraft Wiki "Damage" (1 every half second).
pub const SWEET_BERRY_DAMAGE: f32 = 1.0;
/// A mob moves in the bush when a move takes it at least this far on x or z;
/// provisional: Java Edition.
pub const SWEET_BERRY_MIN_MOVE: f64 = 0.003;

// --- Swimmers (`mob::ai::swim`) ---------------------------------------------

/// A swimmer's push up or down is its forward push x this x the height left
/// to its point (at most [`SWIM_LIFT_REACH`]). BDS 1.26.51's tadpole pushed
/// 0.049 per block with a forward push of 0.0098
/// (`docs/research/tadpole-and-vex-bds-1.26.51.md`); that the factor follows
/// the forward push for faster fish is provisional.
pub const SWIM_LIFT_FACTOR: f64 = 5.0;
/// The height difference past which that push no longer grows (same runs).
pub const SWIM_LIFT_REACH: f64 = 0.25;
/// A swimmer searches at most one path in this many ticks and, with no one
/// near, looks for actors to avoid once in as many. A bound on search work, not
/// a behaviour value.
pub const SWIM_SEARCH_TICKS: u64 = 4;
/// ... and waits this long after a search that found nothing.
pub const SWIM_RETRY_TICKS: u64 = 20;
/// Upward speed of a fish, a dolphin or a guardian that hops out of the water
/// (BDS 1.26.51, `mobs/census.json`).
pub const FLOP_JUMP: f64 = 0.5;
/// A tadpole's.
pub const TADPOLE_FLOP_JUMP: f64 = 0.8;
/// The speed a fish, tadpole or dolphin loses out of the water each tick on top
/// of what its physics takes; fish have no gravity and no drag of their own.
pub const BEACHED_PULL: f64 = 0.1;
/// Largest sideways speed a flop adds on each axis; provisional: as above.
pub const FLOP_DRIFT: f64 = 0.05;
/// A swimmer looks for its school again every this many ticks, on its own turn.
/// A bound on search work, not a behaviour value.
pub const FLOCK_SENSE_TICKS: u64 = 10;
/// An effect aura (`minecraft:mob_effect`) renews an effect that has lost
/// this many ticks; provisional: how often BDS renews one without a cooldown is
/// not measured.
pub const AURA_RENEW_TICKS: u32 = 20;

// --- Squids (`mob::ai::swim_squid`) -----------------------------------------
// Provisional throughout: BDS's squids are not measured; the values are Java
// Edition's squid.

/// Chance per tick that a drifting squid picks a new course.
pub const SQUID_TURN_CHANCE: f32 = 1.0 / 50.0;
/// Chance that a squid's stroke rate changes after a full stroke.
pub const SQUID_RATE_CHANGE_CHANCE: f32 = 0.1;
/// The fastest stroke, radians a tick (drawn between half of it and this).
pub const SQUID_STROKE_RATE: f32 = 0.2;
/// The share of the closing half stroke after which the squid shoots off.
pub const SQUID_THRUST_POINT: f32 = 0.75;
/// The thrust kept per tick while the tentacles open.
pub const SQUID_THRUST_DECAY: f64 = 0.9;
/// The share of the way to its course a squid's body turns per tick.
pub const SQUID_TURN_SHARE: f32 = 0.1;
/// A hurt squid flees for this many ticks after the hit...
pub const SQUID_FLEE_TICKS: u64 = 100;
/// ... while its attacker is within this many blocks.
pub const SQUID_FLEE_RANGE: f64 = 10.0;

// --- Guardians (`mob::ai::guardian`, `mob::combat::beam`) --------------------
// Provisional throughout: no capture shows a guardian do any of it.

/// Ticks a guardian's beam burns until it hurts, and an elder's: the Minecraft
/// Wiki's 4 and 3 seconds.
pub const BEAM_TICKS: u32 = 80;
pub const ELDER_BEAM_TICKS: u32 = 60;
/// Ticks after a beam in which a guardian takes no new target. With the
/// one-in-20 draw a tick its definition gives the target goal, about the 3
/// seconds the wiki gives between two beams.
pub const BEAM_REST_TICKS: u64 = 40;
/// What the spikes of a guardian do to whoever hits it by hand; the wiki's.
pub const SPIKES_DAMAGE: f32 = 2.0;
/// The sideways speed of a guardian's hop on land; Java Edition's.
pub const GUARDIAN_HOP_DRIFT: f64 = 0.4;
/// The elder's curse: Mining Fatigue III for five minutes, on every player
/// within this many blocks that does not have it, looked for this often (the
/// wiki: at once, for players that lost it too).
pub const CURSE_RANGE: f64 = 50.0;
pub const CURSE_CHECK_TICKS: u64 = 20;
pub const CURSE_LEVEL: u8 = 2;
pub const CURSE_TICKS: u32 = 6_000;
/// `movement.sway` also sways up and down: this many times as fast as sideways,
/// with this share of its strength; Java Edition's guardian.
pub const SWAY_LIFT_FREQUENCY: f64 = 1.5;
pub const SWAY_LIFT_SHARE: f64 = 0.25;

// --- Shore animals (`mob::ai::{shore, dolphin, frog}`, `server::game::eggs`) ----

/// Most random blocks a goal that looks for water, land or a nest looks at in
/// one tick, whatever `search_count` its definition gives: the frog's 80. A
/// bound on search work, not a behaviour value.
pub const SEEK_MAX_BLOCKS_A_TICK: u32 = 80;
/// A mob that `behavior.move_to_water` or `behavior.move_to_land` brought
/// across the shore looks for the way back after this many ticks, plus up to
/// as many again; provisional: Java Edition's pause between two such trips.
pub const SEEK_REST_TICKS: u64 = 200;
/// Ticks until a search whose block had no path starts again. A bound on
/// search work, not a behaviour value.
pub const SEEK_RETRY_TICKS: u64 = 20;
/// Ticks a mob with `behavior.stomp_turtle_egg` tramples a clutch until it
/// breaks, and between two of its sounds; provisional: Java Edition's zombie.
pub const STOMP_TICKS: u32 = 60;
pub const STOMP_SOUND_TICKS: u32 = 6;
/// `behavior.swim_up_for_breath` starts with less air than this left …
/// provisional: Java Edition's dolphin.
pub const BREATH_ALARM_TICKS: i32 = 140;
/// … and gives up after this many ticks, to look for air anew.
pub const BREATH_MAX_TICKS: u64 = 200;
/// A dolphin leaves the water at this forward speed; provisional: Java
/// Edition's. The upward speed is the pack's `jump.static`.
pub const BREACH_PUSH: f64 = 0.6;
/// Blocks of open water ahead without which it does not leap; ours, so that a
/// leap does not end on the beach.
pub const BREACH_RUN: i32 = 6;
/// The longest a breach rises and flies, in ticks.
pub const BREACH_RISE_TICKS: u64 = 200;
pub const BREACH_MAX_TICKS: u32 = 60;
/// A frog looks for a new path to its prey every this many ticks.
pub const EAT_MOB_REPATH_TICKS: u32 = 10;
/// A panicking mob with `prefer_water` looks this far across and up or down
/// for water; provisional: Java Edition's panic.
pub const PANIC_WATER_RANGE: (i32, i32) = (5, 4);
/// The time of day at which every random tick brings a clutch on sand a stage
/// further; provisional: Java Edition's turtle egg.
pub const EGG_HATCH_HOURS: std::ops::RangeInclusive<i64> = 21_062..=21_904;
/// At any other time one random tick in this many does; provisional: as above.
pub const EGG_CRACK_ROLL: u32 = 500;
/// A mob or player standing on turtle eggs breaks one with this 1-in-N chance
/// a tick, and one landing on them with this one; provisional: Java Edition.
pub const EGG_STEP_ROLL: u32 = 100;
pub const EGG_LAND_ROLL: u32 = 3;
/// One random tick in this many hatches frog spawn: at the default
/// `randomtickspeed` in 8,192 ticks on average, inside the 3,600 to 12,000
/// Java Edition waits; provisional.
pub const FROG_SPAWN_HATCH_ROLL: u32 = 4;
/// Tadpoles from one block of frog spawn; provisional: Java Edition.
pub const FROG_SPAWN_TADPOLES: std::ops::RangeInclusive<u32> = 2..=5;

// --- Flyers (`mob::ai::flight`) ---------------------------------------------

/// Search nodes of one flying path. A bound on search work, not a behaviour
/// value: in open air a flyer needs none (`mob::ai::flight`).
pub const FLY_NODE_BUDGET: usize = 1024;
/// Search nodes all flyers of a tick share; a mob that gets none asks again.
/// A bound on search work, not a behaviour value.
pub const FLY_NODES_PER_TICK: usize = 8 * FLY_NODE_BUDGET;
/// A flyer searches at most one path in this many ticks...
pub const FLY_SEARCH_TICKS: u64 = 4;
/// ... and waits this long after a search that found nothing.
pub const FLY_RETRY_TICKS: u64 = 20;
/// How close to the end of its path a flyer comes, and where its move control
/// stops pushing. Ours: close enough that a bee in the middle of the cell
/// beside its hive is within the 0.633 blocks its definition asks for.
pub const FLY_END_REACH: f64 = 0.1;
pub const FLY_STOP_DIST: f64 = 0.08;
/// A flyer slows down to this share of the way left per tick, so that it
/// stops where it is going instead of circling it. Ours: BDS's hovering mobs
/// are not measured.
pub const FLY_SLOWDOWN: f64 = 0.15;
/// The share of its speed it keeps past a waypoint it only turns at; ours, as
/// above.
pub const FLY_TURN_SPEED: f64 = 0.5;
/// How far below a place the ground is looked for.
pub const FLY_GROUND_SEARCH: i32 = 16;
/// 1-in-N chance per tick that `behavior.random_fly`, which authors none,
/// starts; provisional: Java Edition's random strolls.
pub const RANDOM_FLY_INTERVAL: i32 = 120;
/// The share of its fall a mob coming down on its wings keeps; provisional:
/// Java Edition's parrot.
pub const FLY_DESCENT_KEPT: f64 = 0.6;
/// A mob that seeks blocks (`mob::ai::move_to_block`) looks for one at most
/// once in this many ticks. A bound on search work, not a behaviour value.
pub const BLOCK_SEARCH_TICKS: u64 = 20;

// --- Gliders (`mob::ai::glide`) ---------------------------------------------
// Provisional throughout: BDS's phantom is not measured; the values are Java
// Edition's phantom, whose other numbers its definition repeats.

/// The most a glider turns, degrees a tick.
pub const GLIDE_TURN: f32 = 4.0;
/// A turn below this many degrees a tick counts as straight on.
pub const GLIDE_STEADY_TURN: f32 = 3.0;
/// Its speed gained a tick going straight, times its top speed over its
/// speed...
pub const GLIDE_GAIN: f64 = 0.005;
/// ... and lost a tick in a turn.
pub const GLIDE_SLOWING: f64 = 0.025;
/// The share of the way up or down that is taken off the way across.
pub const GLIDE_STEEPNESS: f64 = 0.7;
/// The share of the difference to its heading its motion makes up a tick.
pub const GLIDE_FOLLOW: f64 = 0.2;
/// Chance per tick that a circling mob goes on at another angle.
pub const GLIDE_REANGLE_CHANCE: f64 = 1.0 / 450.0;
/// Ticks from finding a target to the first dive.
pub const SWOOP_FIRST_TICKS: u32 = 10;
/// Ticks between two looks for cats while diving; ours, often enough that no
/// dive passes one unseen (Java Edition looks every 20).
pub const SWOOP_CAT_TICKS: u64 = 5;

// --- Dancers (`mob::life::dancing`) -----------------------------------------

/// The allay's; provisional: Java Edition's.
pub const ALLAY_DANCE: super::native::DanceClass = super::native::DanceClass {
    range: 10.0,
    joins_late: true,
};
/// The parrot's; provisional: the Minecraft Wiki's for both editions.
pub const PARROT_DANCE: super::native::DanceClass = super::native::DanceClass {
    range: 3.0,
    joins_late: false,
};

// --- The wither, the breeze and the creaking (`mob::boss`, `mob::ai::{wither, breeze}`,
// `server::game::creaking_heart`) ------------------------------------------------------

/// Ticks a new wither grows (BDS 1.26.51's wither summon: `INV` and
/// `SPAWNING_FRAMES` 200, health 1).
pub const WITHER_GROWING_TICKS: u32 = 200;
/// What the native wither adds to its definition's box height: the summon
/// shows 3.5 where the definition says 3. BDS's is 3 again a tick later; ours is
/// for the blocks it breaks only.
pub const WITHER_EXTRA_HEIGHT: f32 = 0.5;
/// The share of its definition's health a wither has at each difficulty:
/// 300, 450 and 600 of 600 on easy, normal and hard. What follows about the
/// wither is recorded from BDS 1.26.71 unless it says otherwise
/// (`docs/research/wither-bds-1.26.71.md`).
pub const WITHER_HEALTH_SHARE: [f32; 4] = [0.5, 0.5, 0.75, 1.0];
/// Its own armour points: 20 damage cost it 19.36, 3 cost 2.7, 1 costs 0.86.
pub const WITHER_ARMOUR_POINTS: f32 = 4.0;
/// Its movement once it is grown, whatever its definition says.
pub const WITHER_MOVEMENT: f32 = 0.6;
/// The bursts that end its growth and its fall at half its health, and how far
/// over its feet they are.
pub const WITHER_BURST_POWER: f32 = 7.0;
pub const WITHER_BURST_UP: f64 = 2.7;
pub const WITHER_CRASH_BURST_UP: f64 = 3.0;
/// The ticks of its growth in which every player hears it.
pub const WITHER_GROWTH_SOUNDS: [u32; 17] = [
    17, 40, 58, 74, 88, 100, 112, 123, 133, 143, 152, 161, 169, 177, 185, 193, 200,
];
/// Ticks from a hurt to the breaking of the blocks around it, and how far
/// around its box it breaks them then and in a dash.
pub const WITHER_BREAK_DELAY: u32 = 20;
pub const WITHER_BREAK_REACH: f64 = 1.0;
pub const WITHER_DASH_BREAK_REACH: f64 = 2.0;
/// How far it keeps a target, blocks: as far as its target goal looks.
pub const WITHER_FOLLOW_RANGE: f32 = 70.0;
/// Its feet stay this far over its target's eye until half its health, and at
/// the eye after that. The share of its rise or fall it keeps a tick on top of
/// any body's drag, and the rise it is pushed to.
pub const WITHER_HOVER_ABOVE: f64 = 5.0;
pub const WITHER_FLIGHT_DRAG: f64 = 0.6;
pub const WITHER_LIFT: f64 = 0.3;
/// How far from its target the places it flies to are, its push towards one a
/// tick, the ticks until that push is whole, and how near it has arrived.
pub const WITHER_RING: f64 = 10.0;
pub const WITHER_FLIGHT_THRUST: f64 = 0.1764;
pub const WITHER_FLIGHT_EASE_TICKS: u32 = 10;
pub const WITHER_ARRIVED: f64 = 0.316;
/// Ticks between two skulls of a volley; [`WITHER_QUICKER`] halves them.
pub const WITHER_SKULL_GAP: u32 = 20;
/// The sixths of its health at which a hurt halves the ticks between skulls, on
/// normal and hard: before half its health, and after it, where they start anew.
pub const WITHER_QUICKER: [[f32; 2]; 2] = [[5.0, 4.0], [2.0, 1.0]];
/// Ticks from a volley's last skull until it moves, from there to the next skull
/// when it stays, and to its dash; from its arrival to the next skull.
pub const WITHER_REST_TICKS: u64 = 40;
pub const WITHER_STAY_TICKS: u64 = 20;
pub const WITHER_DASH_WAIT_TICKS: u64 = 59;
pub const WITHER_SETTLE_TICKS: u64 = 21;
/// The dash: how long before it the wither aims, how long it takes, how fast it
/// is in blocks a tick, and its damage.
pub const WITHER_DASH_AIM_TICKS: u64 = 20;
pub const WITHER_DASH_TICKS: u32 = 9;
pub const WITHER_DASH_SPEED: f64 = 2.0;
pub const WITHER_DASH_DAMAGE: f32 = 15.0;
/// Its fall at half its health: what it gains in speed a tick, and the ticks it
/// lies on the ground after its burst.
pub const WITHER_CRASH_SPEED: f64 = 1.0;
pub const WITHER_LIE_TICKS: u32 = 80;
/// Where skulls start: over its feet and ahead of the head. They are aimed from
/// the head's height at a point this far under the target's eye. The side heads
/// stand out this far.
pub const WITHER_SKULL_HEIGHT: f64 = 2.6;
pub const WITHER_SKULL_AHEAD: f64 = 1.0;
pub const WITHER_HEAD_HEIGHT: f64 = 3.0;
pub const WITHER_AIM_BELOW_EYE: f64 = 0.1;
pub const WITHER_SIDE_HEAD_ASIDE: f64 = 1.3;
/// Looks of the idle head to a stray blue skull, and the ticks from one to the next.
/// They count only while the wither may shoot. So strays come 514 ticks apart while it
/// flies about, 533 while it dashes and 247 without a target; BDS's came after 510, 529
/// and 251.
pub const WITHER_LOOKS_TO_STRAY: u32 = 17;
pub const WITHER_LOOK_TICKS: (u64, u64) = (10, 19);
/// Ticks between two skulls of the side head that keeps an earlier target.
pub const WITHER_SIDE_RELOAD_TICKS: (u64, u64) = (40, 59);
/// How far across and up or down of its feet a stray skull aims, at most.
pub const WITHER_RANDOM_AIM: (f64, f64) = (10.0, 5.0);
/// Wither skeletons that come from its burst at half its health on normal and
/// hard.
pub const WITHER_GUARDS: u32 = 3;
/// The `creakingcrumble` particle, as the public protocol documentation
/// numbers it.
pub const CREAKING_CRUMBLE_PARTICLE: i32 = 94;
/// Degrees a breeze turns its head a tick while it aims a jump.
pub const BREEZE_HEAD_TURN: f32 = 30.0;
/// The breeze's actor sounds; provisional: the vanilla resource pack defines
/// them, no capture shows them sent.
pub const BREEZE_INHALE_SOUND: &str = "charge";
pub const BREEZE_JUMP_SOUND: &str = "jump";
pub const BREEZE_LAND_SOUND: &str = "land";
/// The sound of a creaking and of a ravager as they hit: measured for the
/// ravager, provisional like [`MOB_SHOOT_SOUND`] for the creaking.
pub const MOB_ATTACK_SOUND: &str = "attack";

// --- Foxes, pandas and sniffers (`mob::ai::{fox, pounce, panda, dig}`) -------
// No BDS capture has one of them beyond its summon.

/// A sleepy or napping fox looks for actors near it once in this many ticks.
/// A bound on search work, not a behaviour value.
pub const NAP_LOOK_TICKS: u64 = 10;
/// Ticks between two tries to find cover. A bound on search work: the vanilla
/// fox may try every tick in a thunderstorm (`cooldown_time` 0).
pub const FIND_COVER_RETRY_TICKS: u64 = 20;
/// Ticks a fox chews before its food is gone: with the 28 before it begins
/// (`delay_before_eating`) the 70 every one of 27 foxes of BDS 1.26.71 had it.
pub const CHEW_TICKS: u64 = 42;
/// Ticks between two chews of a fox or a panda, the first in the tick after it
/// begins (BDS 1.26.71).
pub const CHEW_EVERY: u64 = 5;
/// Ticks between two path searches to a stalked target; provisional.
pub const POUNCE_REPATH_TICKS: u32 = 10;
/// A stalking fox's head turn, degrees a tick; provisional.
pub const POUNCE_HEAD_TURN: f32 = 60.0;
/// A leap is over after this many ticks, landed or not. The fox's takes 23.
pub const POUNCE_MAX_AIR_TICKS: u32 = 100;
/// A panda sits down again after its goal's cooldown and up to this share of it
/// more. The law is not known, the draw is: 81 pandas of BDS 1.26.71 first sat
/// down after 646 to 1816 ticks, half of them after 1200, and again 709 to 1344
/// after they got up; the cooldown is 600 and the chance a tick then 1 in 100.
pub const SITS_LATER: f64 = 1.35;
/// A panda sitting with a snack begins to eat one tick in this many: after 2,
/// 7, 15, 40, 41, 43, 71, 121, 124, 163 and 195 ticks on BDS 1.26.71.
pub const EATS_ONE_IN: u32 = 80;
/// It eats at least this many ticks ...
pub const EATS_AT_LEAST: u64 = 100;
/// ... and from then on is done one tick in this many: 2, 3, 6, 8, 8, 13, 14,
/// 17, 20, 24 and 37 ticks later on BDS 1.26.71. What its pack calls the chance
/// (`snacking_stop_chance`, 0.0013) is not it.
pub const DONE_ONE_IN: u32 = 14;
/// How far a panda looks for a snack, blocks: on BDS 1.26.71 it fetched one 5.3
/// blocks away, and not one 6.4.
pub const SNACK_SEARCH: f64 = 6.0;
/// It looks once in this many ticks: a bound on search work.
pub const SNACK_SEARCH_TICKS: u64 = 10;
/// It takes a snack this close to its feet; provisional.
pub const SNACK_REACH: f64 = 1.5;
/// Ticks after which a snack somebody else took is given up.
pub const SNACK_TAKE_TICKS: u64 = 3;
/// The most mobs one sneeze startles: a safety limit.
pub const SNEEZE_MOST_STARTLED: usize = 32;
/// A roll's length: the client turns the panda by `roll_counter / 32`.
pub const ROLL_TICKS: u32 = 32;
/// The ticks of a roll it stands still and hops from the ground, the hop's speed
/// up and the roll's along the ground: 199 rolls of grown pandas on BDS 1.26.71.
/// That a baby rolls half as fast is provisional.
pub const ROLL_HOP_TICKS: [u32; 4] = [1, 7, 15, 23];
pub const ROLL_HOP: f64 = 0.27;
pub const ROLL_SPEED: f64 = 0.2;
/// The digs a sniffer remembers (Minecraft Wiki).
pub const DIG_MEMORY: usize = 20;
/// A search that has not arrived after this many ticks has failed: a safety
/// limit for a sniffer that is held up.
pub const DIG_SEARCH_MOST_TICKS: u64 = 1200;
/// A mob looks at its `minecraft:scheduler` once in this many ticks: a bound
/// on work.
pub const SCHEDULE_LOOK_TICKS: u64 = 10;
