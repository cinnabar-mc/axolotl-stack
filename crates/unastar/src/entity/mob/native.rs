//! Behaviour of native actor classes that behaviour-pack definitions do not
//! describe, keyed by [`ActorType`] and resolved once per archetype.

use crate::entity::components::WingFlap;
use unastar_data::actor_identifiers::ActorType;

use super::constants::{
    ALLAY_DANCE, ANIMAL_AMBIENT_SOUND_INTERVAL, BAT_FALL_DAMAGE_MULTIPLIER,
    BAT_FLIGHT_VERTICAL_FACTOR, BAT_REST_CHANCE, BAT_WAKE_RANGE, BEACHED_PULL, BEAM_TICKS,
    BLAZE_FALL_DRAG, BLAZE_HOVER, CAT_FALL_DAMAGE_MULTIPLIER, CHICKEN_FALL_DAMAGE_MULTIPLIER,
    CRAWLER_EYE_HEIGHT_RATIO, DEFAULT_AMBIENT_SOUND_INTERVAL, ELDER_BEAM_TICKS, FLOP_DRIFT,
    FLOP_JUMP, GHAST_AMBIENT_SOUND_INTERVAL, GOAT_HORNS, GUARDIAN_HOP_DRIFT,
    HORSE_FALL_DAMAGE_SHARE, HORSE_SAFE_FALL_BONUS, HUSK_ARMOUR_POINTS,
    MAGMA_CUBE_FALL_DAMAGE_MULTIPLIER, MAGMA_CUBE_JUMP_PER_SIZE, MOB_ATTACK_SOUND,
    MOB_CHARGE_SOUND, MOB_EYE_HEIGHT_RATIO, MOB_SHOOT_SOUND, MOB_THROW_SOUND,
    NO_FALL_DAMAGE_MULTIPLIER, PARROT_DANCE, SPLIT_MAX_CHILDREN, SPLIT_MIN_CHILDREN,
    TADPOLE_FLOP_JUMP, VEX_ARRIVAL_SLOWDOWN, VEX_PUSH_SCALE, VEX_WANDER_CHANCE, VEX_WANDER_SPEED,
    VEX_WANDER_XZ, VEX_WANDER_Y, WING_FLAP_VERTICAL_DRAG, WITCH_MAGIC_DAMAGE_SHARE,
    ZOMBIE_KNOCKBACK_RESISTANCE_BONUS,
};

/// What a class that swims does out of the water. BDS 1.26.51 let each go 20
/// blocks up (`mobs/census.json`, `falls`): it hops at once, and those with a
/// `pull` fall faster than their physics has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beached {
    /// How far aside, at most, and up it hops.
    pub aside: f64,
    pub up: f64,
    /// The speed it loses each tick it does not hop.
    pub pull: f64,
}

const FISH_OUT_OF_WATER: Beached = Beached {
    aside: FLOP_DRIFT,
    up: FLOP_JUMP,
    pull: BEACHED_PULL,
};

/// The native traits of one actor class.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NativeTraits {
    /// Wing-flap vertical drag of the living physics step (the chicken
    /// glides down instead of falling); see `PhysicsBody::wing_flap_drag`.
    /// The flap animation is client-side: no actor data carries it.
    pub wing_flap_drag: Option<WingFlap>,
    /// The `FALL_DAMAGE_MULTIPLIER` actor data the class starts with (the
    /// fall damage formula's multiplier).
    pub fall_damage_multiplier: f32,
    /// The class's natural-spawn check (`entity::spawning::spawn_check`);
    /// `None` when the class's check is not modelled.
    pub spawn_class: Option<SpawnClass>,
    /// The wither effect cannot affect the class (the wither skeleton's
    /// skeleton variant, the wither); such a mob may spawn inside a wither rose.
    pub immune_to_wither: bool,
    /// The `AMBIENT_SOUND_INTERVAL` actor data before any
    /// `minecraft:ambient_sound_interval` (seconds).
    pub ambient_sound_interval: f32,
    /// The `AUX_VALUE_DATA` actor data the class sends, if any: the native
    /// zombie classes number their kind (zombie 0, zombie villager 1, husk 2,
    /// zombie pigman 3, drowned 4).
    pub aux_value: Option<i16>,
    /// The class spawns with a random knockback resistance below this
    /// (`mob::attributes::KnockbackResistance`); `None` for no bonus.
    pub knockback_resistance_bonus: Option<f64>,
    /// The class rolls a follow-range bonus at spawn and saves its
    /// `minecraft:follow_range` (`mob::attributes::FollowRange`).
    pub follow_range_bonus: bool,
    /// The class sends the deprecated carried-block actor data, always air
    /// (the enderman: BDS 1.26.51's summon carries air's network hash, and a
    /// taken block shows as the main-hand item instead).
    pub carried_block_data: bool,
    /// The `VARIANT` actor data the class starts with, if it sets one: the
    /// native skeleton classes number their kind there (skeleton 0, wither
    /// skeleton 1, stray 2, bogged 3, parched 4) although their definitions
    /// declare no `minecraft:variant`.
    pub variant: Option<i32>,
    /// The `GOAT_HORN_COUNT` actor data the class starts with: the horns a
    /// goat can lose ramming (`mob::combat::ram`).
    pub horns: Option<i32>,
    /// The slime classes (the slime and the magma cube): see
    /// [`SlimeClass`].
    pub slime: Option<SlimeClass>,
    /// Multiplies a float-navigating flyer's vertical air drag (see
    /// `mob::derive`): the bat's vertical motion keeps 0.6 of the 0.91
    /// every axis keeps (BDS 1.26.51, `sweep.py bat`: 0.546 a tick on y
    /// whenever it did not push, where the ghast's kept 0.91).
    pub flight_vertical_factor: f64,
    /// The bat class: see [`BatClass`].
    pub bat: Option<BatClass>,
    /// The vex class: see [`VexClass`].
    pub vex: Option<VexClass>,
    /// The class's `minecraft:explode` goes off at its feet, not a
    /// sixteenth of its height above them as primed TNT's does
    /// (`server::game::explosion::blast_centre`): BDS 1.26.51's creepers
    /// sent their explosion at their feet (`sweep.py creeper`).
    pub explodes_at_feet: bool,
    /// The class's own armour points, added to what the mob wears
    /// (`mob::combat::enchant_armour`): the husk's 2
    /// ([`HUSK_ARMOUR_POINTS`]). No other class's are measured.
    pub armour: f32,
    /// The blaze class hovers (`mob::ai::hover`).
    pub hover: Option<HoverClass>,
    /// The sounds the class makes as it attacks.
    pub sounds: AttackSounds,
    /// The horse classes rear (`mob::mounts::rear`) and walk up a whole block
    /// while somebody drives them.
    pub rears: bool,
    /// The class flops about on land (`mob::ai::swim`): BDS 1.26.51 plays
    /// `flop` for each of these once its water is gone (buckets-eggs
    /// capture).
    pub flops: bool,
    /// What the class does out of the water while it is no walker
    /// (`mob::ai::swim`).
    pub beached: Option<Beached>,
    /// The squid classes swim in strokes and squirt ink
    /// (`mob::ai::swim_squid`).
    pub squid: bool,
    /// The class sends `PUFFED_STATE` actor data: the pufferfish, whose
    /// native summon carries 0 with variant 0. Provisional: that it follows
    /// the variant.
    pub puffs: bool,
    /// The wither (`mob::boss::wither`, `mob::ai::wither`).
    pub wither: bool,
    /// The class sends how far it sits and lies (`SITTING_AMOUNT`,
    /// `LAYING_AMOUNT` and what they were), all 0 in its native summon: the
    /// panda. The client moves them itself, from the actor flags.
    pub poses: bool,
    /// Blocks the class falls unhurt beyond the usual three
    /// (`mob::combat::fall`): the horses and llamas. What camels, frogs and
    /// goats are spared is in their `minecraft:damage_sensor`.
    pub safe_fall_bonus: f64,
    /// The share of a fall's damage the class takes. No actor data tells it:
    /// a horse is summoned with a `FALL_DAMAGE_MULTIPLIER` of 1.
    pub fall_damage_share: f64,
    /// The witch class: it takes this share of magic damage, and its summon
    /// carries the `USING_ITEM` actor data (0 until it drinks).
    pub witch: Option<WitchClass>,
    /// An adult's melee hit throws its target up and away on top of the
    /// knockback (`mob::combat::throw`): the hoglin and the zoglin.
    pub throws_target: bool,
    /// The guardian classes: see [`GuardianClass`].
    pub guardian: Option<GuardianClass>,
    /// The allay class: see `mob::life::allay`.
    pub allay: bool,
    /// The class dances to jukeboxes (`mob::life::dancing`).
    pub dance: Option<DanceClass>,
    /// The parrot class imitates mobs near it (`mob::life::imitation`).
    pub imitates: bool,
    /// The happy ghast class heals by itself (`mob::life::happy_ghast`).
    pub happy_ghast: bool,
    /// The class lives in a shell on the side of a block (`mob::life::shulker`).
    pub shell: bool,
    /// Gravity does not move the class although its summon carries
    /// `HAS_GRAVITY`: the shulker, whose summon alone among the living has no
    /// spawn velocity either, and the end crystal (provisional).
    pub floats: bool,
    /// Where the class sees from, as a share of its box height
    /// (`mob::ai::sensing`).
    pub eye_height_ratio: f64,
    /// Where the class breathes, as a share of its box height
    /// (`mob::environment::breath`).
    pub breath_height_ratio: f64,
}

/// How a class dances to a jukebox.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DanceClass {
    /// How far from the middle of the jukebox its feet may be.
    pub range: f64,
    /// It joins a disc that is already playing, not only one put in beside
    /// it.
    pub joins_late: bool,
}

/// The share of its box height the class's eyes sit at.
const fn eye_height_ratio(class: ActorType) -> f64 {
    match class {
        ActorType::Silverfish | ActorType::Endermite => CRAWLER_EYE_HEIGHT_RATIO,
        _ => MOB_EYE_HEIGHT_RATIO,
    }
}

/// The share of its box height the class breathes at: BDS 1.26.51 hurt every mob
/// without air in the tick this point went under a block's top, animals at 0.85
/// and the others at 0.9 (`unastar-data/data/measured/mobs/breath.json`, to 0.005
/// of the height).
const fn breath_height_ratio(class: ActorType) -> f64 {
    match class {
        ActorType::Armadillo => 0.84,
        ActorType::Axolotl
        | ActorType::Bee
        | ActorType::Camel
        | ActorType::CamelHusk
        | ActorType::Cat
        | ActorType::Chicken
        | ActorType::Cow
        | ActorType::Donkey
        | ActorType::Fox
        | ActorType::Frog
        | ActorType::Goat
        | ActorType::Horse
        | ActorType::Llama
        | ActorType::Mooshroom
        | ActorType::Mule
        | ActorType::Ocelot
        | ActorType::Panda
        | ActorType::Parrot
        | ActorType::Pig
        | ActorType::PolarBear
        | ActorType::Rabbit
        | ActorType::Sheep
        | ActorType::SkeletonHorse
        | ActorType::Sniffer
        | ActorType::TraderLlama
        | ActorType::Turtle
        | ActorType::VillagerV2
        | ActorType::Wolf
        | ActorType::ZombieHorse => 0.85,
        ActorType::Breeze => 0.76,
        ActorType::Wither => 0.77,
        ActorType::Pufferfish => 0.5,
        ActorType::Shulker => 0.4,
        ActorType::Ghast
        | ActorType::HappyGhast
        | ActorType::Nautilus
        | ActorType::ZombieNautilus => 0.2,
        // At its feet: just over them, or the floor would be what it breathes in.
        ActorType::Endermite => 0.01,
        _ => 0.9,
    }
}

/// What the guardian classes do natively: only they use
/// `behavior.guardian_attack` (`mob::ai::guardian`), they have spikes
/// (`mob::combat::beam`), and they hop about on land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardianClass {
    /// The elder guardian: it shows `ELDER` (its BDS 1.26.51 summon), curses
    /// players and hurts more.
    pub elder: bool,
    /// Ticks its beam burns until it hurts.
    pub beam_ticks: u32,
}

/// The actor sound events a class makes as it attacks, beyond what its
/// `minecraft:shooter` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttackSounds {
    pub shot: Option<&'static str>,
    /// As the mob starts showing a charged attack.
    pub charge: Option<&'static str>,
    pub melee: Option<&'static str>,
}

/// How a hovering class rises to its target (`mob::ai::hover`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoverClass {
    /// How far its target's eyes may rise above its own before it follows:
    /// this, plus or minus a triangular draw up to `offset_spread`.
    pub offset: f64,
    pub offset_spread: f64,
    /// Ticks between two draws of the offset.
    pub redraw_ticks: u32,
    /// The rising speed it steers toward, and the share of the gap it closes
    /// each tick.
    pub climb: f64,
    pub gain: f64,
}

/// What the witch class does natively.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WitchClass {
    pub magic_damage_share: f32,
}

/// What the vex class does natively, whatever its definition's walk
/// navigation says: it flies like a float flyer (no gravity, 0.91 drag on
/// every axis) through a move control that pushes it at one point until it
/// arrives, and wanders to random block centres when nothing else moves it
/// (`mob::ai::vex`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VexClass {
    /// The push a tick is movement x speed multiplier x this.
    pub push_scale: f64,
    /// The wander's speed multiplier.
    pub wander_speed: f64,
    /// The chance per tick that a vex with no point starts a wander.
    pub wander_chance: f32,
    /// The wander's reach in blocks on x and z, and on y.
    pub wander_xz: i32,
    pub wander_y: i32,
    /// The velocity share kept on the tick it arrives.
    pub arrival_slowdown: f64,
}

/// What the bat class does natively: it is born resting, rests hanging
/// under solid blocks and wakes when its roof goes, a player comes near or
/// it is hurt (`mob::ai::roost`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatClass {
    /// The chance per tick that a flying bat under a solid block settles.
    pub rest_chance: f32,
    /// A resting bat wakes when a player's eyes come this close to its
    /// feet.
    pub wake_range: f64,
}

/// What the slime classes do natively (the slime, the magma cube and the
/// sulfur cube): they split into smaller copies when
/// they die (`mob::life::split`), report leaving the ground and landing in
/// their `CLIENT_EVENT` actor data (`mob::ai::hop`), and the magma cube
/// jumps higher the bigger it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlimeClass {
    /// Added to the jump impulse per size step (`VARIANT`): BDS 1.26.51's
    /// magma cubes of size 1, 2 and 4 rose 0.52, 0.62 and 0.82 on the
    /// first tick of a hop, its slimes 0.42 at every size.
    pub jump_per_size: f64,
    /// How many smaller copies it leaves, at least and at most.
    pub children: (u32, u32),
}

/// What the slime does (BDS 1.26.51).
const SLIME_CLASS: SlimeClass = SlimeClass {
    jump_per_size: 0.0,
    children: (SPLIT_MIN_CHILDREN, SPLIT_MAX_CHILDREN),
};

/// Which native natural-spawn check an actor class runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnClass {
    /// The plain mob check: walk-target value 0.
    Mob,
    /// The animal walk-target value.
    Animal,
    /// The monster walk-target value plus the darkness test.
    Monster,
    /// The plain mob check, and only in a slime chunk below
    /// `SLIME_CHUNK_MAX_FEET_Y` (`entity::spawning::slime_chunk`).
    Slime,
    /// The plain mob check, with the feet in water.
    Water,
}

impl NativeTraits {
    /// Those of a mob of no native class: a painting is none that has any trait
    /// of its own.
    pub const PLAIN: Self = Self::of(ActorType::Painting);

    pub const fn of(actor_type: ActorType) -> Self {
        let spawn_class = SpawnClass::of(actor_type);
        let immune_to_wither = matches!(actor_type, ActorType::WitherSkeleton | ActorType::Wither);
        let ambient_sound_interval = ambient_sound_interval(actor_type);
        let aux_value = zombie_kind(actor_type);
        // The zombie classes BDS 1.26.51 saved spawn bonuses for (the
        // spawn-bonus sweep: zombies, husks, drowned and zombified piglins
        // all have both; zombie villagers neither).
        let zombie_bonuses = matches!(
            actor_type,
            ActorType::Zombie | ActorType::Husk | ActorType::Drowned | ActorType::ZombiePigman
        );
        let knockback_resistance_bonus = if zombie_bonuses {
            Some(ZOMBIE_KNOCKBACK_RESISTANCE_BONUS)
        } else {
            None
        };
        let follow_range_bonus = zombie_bonuses;
        let carried_block_data = matches!(actor_type, ActorType::Enderman);
        let variant = skeleton_kind(actor_type);
        let horns = match actor_type {
            ActorType::Goat => Some(GOAT_HORNS),
            _ => None,
        };
        let bat = match actor_type {
            ActorType::Bat => Some(BatClass {
                rest_chance: BAT_REST_CHANCE,
                wake_range: BAT_WAKE_RANGE,
            }),
            _ => None,
        };
        let vex = match actor_type {
            ActorType::Vex => Some(VexClass {
                push_scale: VEX_PUSH_SCALE,
                wander_speed: VEX_WANDER_SPEED,
                wander_chance: VEX_WANDER_CHANCE,
                wander_xz: VEX_WANDER_XZ,
                wander_y: VEX_WANDER_Y,
                arrival_slowdown: VEX_ARRIVAL_SLOWDOWN,
            }),
            _ => None,
        };
        let explodes_at_feet = matches!(actor_type, ActorType::Creeper);
        let armour = match actor_type {
            ActorType::Husk => HUSK_ARMOUR_POINTS,
            _ => 0.0,
        };
        let hover = match actor_type {
            ActorType::Blaze => Some(BLAZE_HOVER),
            _ => None,
        };
        let sounds = AttackSounds::of(actor_type);
        let witch = match actor_type {
            ActorType::Witch => Some(WitchClass {
                magic_damage_share: WITCH_MAGIC_DAMAGE_SHARE,
            }),
            _ => None,
        };
        let guardian = match actor_type {
            ActorType::Guardian => Some(GuardianClass {
                elder: false,
                beam_ticks: BEAM_TICKS,
            }),
            ActorType::ElderGuardian => Some(GuardianClass {
                elder: true,
                beam_ticks: ELDER_BEAM_TICKS,
            }),
            _ => None,
        };
        let throws_target = matches!(actor_type, ActorType::Hoglin | ActorType::Zoglin);
        let allay = matches!(actor_type, ActorType::Allay);
        let imitates = matches!(actor_type, ActorType::Parrot);
        let happy_ghast = matches!(actor_type, ActorType::HappyGhast);
        let dance = match actor_type {
            ActorType::Allay => Some(ALLAY_DANCE),
            ActorType::Parrot => Some(PARROT_DANCE),
            _ => None,
        };
        let shell = matches!(actor_type, ActorType::Shulker);
        let floats = matches!(actor_type, ActorType::Shulker | ActorType::EnderCrystal);
        let eye_height_ratio = eye_height_ratio(actor_type);
        let flight_vertical_factor = match actor_type {
            ActorType::Bat => BAT_FLIGHT_VERTICAL_FACTOR,
            _ => 1.0,
        };
        let flops = matches!(
            actor_type,
            ActorType::Cod
                | ActorType::Pufferfish
                | ActorType::Salmon
                | ActorType::Tadpole
                | ActorType::Tropicalfish
        );
        let rears = matches!(
            actor_type,
            ActorType::Horse
                | ActorType::Donkey
                | ActorType::Mule
                | ActorType::SkeletonHorse
                | ActorType::ZombieHorse
        );
        let beached = match actor_type {
            ActorType::Guardian | ActorType::ElderGuardian => Some(Beached {
                aside: GUARDIAN_HOP_DRIFT,
                up: FLOP_JUMP,
                pull: 0.0,
            }),
            ActorType::Tadpole => Some(Beached {
                up: TADPOLE_FLOP_JUMP,
                ..FISH_OUT_OF_WATER
            }),
            ActorType::Dolphin => Some(FISH_OUT_OF_WATER),
            _ if flops => Some(FISH_OUT_OF_WATER),
            _ => None,
        };
        let squid = matches!(actor_type, ActorType::Squid | ActorType::GlowSquid);
        let puffs = matches!(actor_type, ActorType::Pufferfish);
        let wither = matches!(actor_type, ActorType::Wither);
        let poses = matches!(actor_type, ActorType::Panda);
        let (safe_fall_bonus, fall_damage_share) = match actor_type {
            ActorType::Donkey
            | ActorType::Horse
            | ActorType::Llama
            | ActorType::Mule
            | ActorType::SkeletonHorse
            | ActorType::TraderLlama
            | ActorType::ZombieHorse => (HORSE_SAFE_FALL_BONUS, HORSE_FALL_DAMAGE_SHARE),
            _ => (0.0, 1.0),
        };
        let slime = match actor_type {
            ActorType::Slime => Some(SLIME_CLASS),
            ActorType::MagmaCube => Some(SlimeClass {
                jump_per_size: MAGMA_CUBE_JUMP_PER_SIZE,
                ..SLIME_CLASS
            }),
            // Its summon carries the class's `CLIENT_EVENT`. Provisional: it
            // jumps as the slime does and leaves two copies, named like it
            // (Minecraft Wiki).
            ActorType::SulfurCube => Some(SlimeClass {
                children: (2, 2),
                ..SLIME_CLASS
            }),
            _ => None,
        };
        match actor_type {
            ActorType::Chicken => Self {
                wing_flap_drag: Some(WingFlap {
                    drag: WING_FLAP_VERTICAL_DRAG,
                    once_falling: true,
                }),
                fall_damage_multiplier: CHICKEN_FALL_DAMAGE_MULTIPLIER,
                spawn_class,
                immune_to_wither,
                ambient_sound_interval,
                aux_value,
                knockback_resistance_bonus,
                follow_range_bonus,
                carried_block_data,
                variant,
                horns,
                slime,
                flight_vertical_factor,
                bat,
                vex,
                explodes_at_feet,
                armour,
                hover,
                sounds,
                rears,
                flops,
                beached,
                squid,
                puffs,
                wither,
                poses,
                safe_fall_bonus,
                fall_damage_share,
                witch,
                throws_target,
                guardian,
                allay,
                dance,
                imitates,
                happy_ghast,
                shell,
                floats,
                eye_height_ratio,
                breath_height_ratio: breath_height_ratio(actor_type),
            },
            _ => Self {
                wing_flap_drag: match actor_type {
                    ActorType::Blaze => Some(WingFlap {
                        drag: BLAZE_FALL_DRAG,
                        once_falling: false,
                    }),
                    _ => None,
                },
                fall_damage_multiplier: match actor_type {
                    ActorType::MagmaCube => MAGMA_CUBE_FALL_DAMAGE_MULTIPLIER,
                    ActorType::Bat => BAT_FALL_DAMAGE_MULTIPLIER,
                    // Those of the bee, the breeze, the ender dragon, the happy
                    // ghast and the parrot are measured (their BDS 1.26.51
                    // summons).
                    ActorType::Bee
                    | ActorType::Blaze
                    | ActorType::Breeze
                    | ActorType::CopperGolem
                    | ActorType::EnderDragon
                    | ActorType::Ghast
                    | ActorType::HappyGhast
                    | ActorType::IronGolem
                    | ActorType::Parrot
                    | ActorType::SnowGolem => NO_FALL_DAMAGE_MULTIPLIER,
                    ActorType::Cat | ActorType::Ocelot => CAT_FALL_DAMAGE_MULTIPLIER,
                    _ => 1.0,
                },
                spawn_class,
                immune_to_wither,
                ambient_sound_interval,
                aux_value,
                knockback_resistance_bonus,
                follow_range_bonus,
                carried_block_data,
                variant,
                horns,
                slime,
                flight_vertical_factor,
                bat,
                vex,
                explodes_at_feet,
                armour,
                hover,
                sounds,
                rears,
                flops,
                beached,
                squid,
                puffs,
                wither,
                poses,
                safe_fall_bonus,
                fall_damage_share,
                witch,
                throws_target,
                guardian,
                allay,
                dance,
                imitates,
                happy_ghast,
                shell,
                floats,
                eye_height_ratio,
                breath_height_ratio: breath_height_ratio(actor_type),
            },
        }
    }
}

impl AttackSounds {
    const fn of(class: ActorType) -> Self {
        let shoots = matches!(
            class,
            ActorType::Blaze
                | ActorType::Breeze
                | ActorType::Ghast
                | ActorType::Llama
                | ActorType::Shulker
                | ActorType::SnowGolem
                | ActorType::TraderLlama
                | ActorType::Wither
        );
        Self {
            shot: if shoots { Some(MOB_SHOOT_SOUND) } else { None },
            charge: match class {
                ActorType::Ghast => Some(MOB_CHARGE_SOUND),
                _ => None,
            },
            melee: match class {
                ActorType::IronGolem => Some(MOB_THROW_SOUND),
                ActorType::Creaking | ActorType::Ravager => Some(MOB_ATTACK_SOUND),
                _ => None,
            },
        }
    }
}

/// The native ambient sound interval: the animal classes start at
/// [`ANIMAL_AMBIENT_SOUND_INTERVAL`], every other class at
/// [`DEFAULT_AMBIENT_SOUND_INTERVAL`] (measured from the retained 1.26.51
/// summon captures).
const fn ambient_sound_interval(class: ActorType) -> f32 {
    use ActorType as A;
    match class {
        A::Axolotl
        | A::Camel
        | A::CamelHusk
        | A::Cat
        | A::Chicken
        | A::Cow
        | A::Dolphin
        | A::Fox
        | A::Frog
        | A::GlowSquid
        | A::Goat
        | A::Llama
        | A::Mooshroom
        | A::Ocelot
        | A::Panda
        | A::Parrot
        | A::Pig
        | A::PolarBear
        | A::Rabbit
        | A::Sheep
        | A::Sniffer
        | A::Squid
        | A::Strider
        | A::TraderLlama
        | A::Turtle
        | A::Wolf => ANIMAL_AMBIENT_SOUND_INTERVAL,
        A::Ghast => GHAST_AMBIENT_SOUND_INTERVAL,
        _ => DEFAULT_AMBIENT_SOUND_INTERVAL,
    }
}

/// The kind number the native zombie classes send as `AUX_VALUE_DATA`
/// (measured from the retained 1.26.51 summon captures).
const fn zombie_kind(class: ActorType) -> Option<i16> {
    use ActorType as A;
    Some(match class {
        A::Zombie => 0,
        A::ZombieVillager | A::ZombieVillagerV2 => 1,
        A::Husk => 2,
        A::ZombiePigman => 3,
        A::Drowned => 4,
        _ => return None,
    })
}

/// The kind number the native skeleton classes send as `VARIANT`
/// (measured from the retained 1.26.51 summon captures).
const fn skeleton_kind(class: ActorType) -> Option<i32> {
    use ActorType as A;
    Some(match class {
        A::Skeleton => 0,
        A::WitherSkeleton => 1,
        A::Stray => 2,
        A::Bogged => 3,
        A::Parched => 4,
        _ => return None,
    })
}

impl SpawnClass {
    const fn of(class: ActorType) -> Option<Self> {
        use ActorType as A;
        Some(match class {
            A::Agent
            | A::Allay
            | A::Bat
            | A::CopperGolem
            // The mobs of the Nether but for skeletons and endermen, and the
            // silverfish: only pack rules ask for light (provisional: BDS
            // 1.26.51's own checks for them are not measured). Blazes and
            // silverfish have no pack rule and come from spawners.
            | A::Blaze
            | A::Ghast
            | A::Hoglin
            | A::MagmaCube
            | A::Piglin
            | A::Silverfish
            | A::Strider
            | A::ZombiePigman
            | A::Npc
            // Provisional: it spawns in any light (Minecraft Wiki).
            | A::SulfurCube
            | A::SnowGolem
            // So are the checks of the camel husk and the pillager, whose rules
            // ask for the dark (provisional).
            | A::CamelHusk
            | A::Pillager
            | A::Villager => Self::Mob,
            A::Bee
            // The armadillo's, camel's, mooshroom's, parrot's, polar bear's and
            // turtle's checks are not measured: taken to be the animals'
            // (provisional).
            | A::Armadillo
            | A::Mooshroom
            | A::PolarBear
            | A::Parrot
            | A::Turtle
            | A::Camel
            | A::Cat
            | A::Chicken
            | A::Cow
            | A::Donkey
            | A::Fox
            | A::Frog
            | A::Goat
            | A::Horse
            | A::Llama
            | A::Mule
            | A::Ocelot
            | A::Panda
            | A::Pig
            | A::Rabbit
            | A::Sheep
            | A::SkeletonHorse
            | A::Sniffer
            | A::TraderLlama
            | A::Wolf
            | A::ZombieHorse => Self::Animal,
            A::Bogged
            | A::Breeze
            | A::CaveSpider
            | A::Creeper
            | A::Drowned
            | A::Enderman
            | A::Husk
            | A::Parched
            | A::Skeleton
            | A::Spider
            | A::Stray
            | A::Vex
            | A::Witch
            | A::WitherSkeleton
            | A::Zoglin
            | A::Zombie
            | A::ZombieVillager
            | A::ZombieVillagerV2 => Self::Monster,
            A::Slime => Self::Slime,
            // The axolotl's, the dolphin's, the guardian's and the nautilus'
            // checks are not measured: taken to be the fish's (provisional).
            A::Axolotl
            | A::Cod
            | A::Dolphin
            | A::GlowSquid
            | A::Guardian
            | A::Nautilus
            | A::Pufferfish
            | A::Salmon
            | A::Squid
            | A::Tropicalfish => Self::Water,
            _ => return None,
        })
    }
}
