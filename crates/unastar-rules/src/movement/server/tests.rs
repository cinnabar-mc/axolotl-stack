use super::super::tests::Dice;
use super::attack::{Case, Field, STONE, cases, in_parallel, liquid, size, solid};
use super::*;
use crate::movement::{Block, step};

const FLOOR: Field = Field(|[_, y, _]| if y < 0 { STONE } else { Block::AIR });

/// Stone, and a wall a block thick at z 2.
const WALLED: Field = Field(|[_, y, z]| if y < 0 || z == 2 { STONE } else { Block::AIR });

fn walk() -> Controls {
    Controls {
        forward: 1.0,
        ..Default::default()
    }
}

/// A copy at rest at `feet` that has settled.
fn at_rest(feet: [f32; 3]) -> Motion {
    let mut motion = Motion::spawned(feet);
    motion.placed(feet);
    motion
}

/// The input of a client that is where the copy will be.
fn agreeing(motion: &Motion, controls: Controls, field: &Field) -> Input {
    let mut own = motion.body;
    step(&mut own, &controls, field);
    Input {
        feet: own.feet,
        velocity: own.velocity,
        controls,
        flags: Flags {
            vertical_collision: own.vertical_collision,
            ..Flags::default()
        },
    }
}

const GEAR: MovementGear = MovementGear {
    depth_strider: false,
    soul_speed: false,
    swift_sneak: false,
    riptide: false,
};

fn wearing(gear: MovementGear) -> Situation {
    Situation {
        gear,
        ..Situation::default()
    }
}

/// One input that falls a little short and says it goes 4 blocks a tick, then
/// one the copy agrees with: the copy walks on, no faster.
#[test]
fn a_slower_client_gains_no_speed() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut input = agreeing(&motion, walk(), &FLOOR);
    input.feet[2] -= 0.01;
    input.velocity = [0.0, 0.0, 4.0];
    let taken = motion.input(&input, &FLOOR, &Situation::default());
    assert_eq!(taken.judgement, Judgement::Trusted(Trust::Slowed));
    let from = motion.body.feet[2];
    let input = agreeing(&motion, walk(), &FLOOR);
    motion.input(&input, &FLOOR, &Situation::default());
    let moved = motion.body.feet[2] - from;
    assert!(moved < 0.3, "{moved}");
}

/// Standing in the air is no ground: neither the copy nor the server's own
/// ground contact (falls, exhaustion) takes it, so it cannot jump there, and it
/// falls as fast as anyone, no faster either.
#[test]
fn a_slower_client_in_the_air_has_no_ground() {
    let high = [0.5, 60.0, 0.5];
    for rise in [4.0, 0.42, 0.0, -4.0] {
        let mut motion = at_rest(high);
        motion.body.on_ground = false;
        let mut honest = motion.body;
        for input in 0..40 {
            let controls = Controls {
                jump: input % 2 == 0,
                ..walk()
            };
            let mut lie = agreeing(&motion, controls, &FLOOR);
            lie.feet[2] -= 0.01;
            lie.velocity[1] = rise;
            lie.flags.vertical_collision = true;
            lie.flags.start_jumping = controls.jump;
            let taken = motion.input(&lie, &FLOOR, &Situation::default());
            step(&mut honest, &controls, &FLOOR);
            let case = format!("rising {rise}, input {input}: {taken:?}");
            assert!(!taken.on_ground && !taken.jumped, "{case}");
            assert!(!motion.body.on_ground, "{case}");
            assert!(
                (taken.feet[1] - honest.feet[1]).abs() < 0.1,
                "{case}, {honest:?}"
            );
        }
    }
}

/// A place for each trust, what brings it about, and the farthest an honest
/// client there gets in one input.
fn trusts() -> Vec<(&'static str, Trust, Field, Situation, Controls, f32)> {
    let sneak = Controls {
        sneak: true,
        ..walk()
    };
    let sprint = Controls {
        sprint: true,
        ..walk()
    };
    vec![
        (
            "powder snow",
            Trust::Block,
            Field(|[_, y, _]| match y {
                ..=-3 => STONE,
                -2..=-1 => solid(BlockKind::PowderSnow, 0.6),
                _ => Block::AIR,
            }),
            Situation::default(),
            walk(),
            0.3,
        ),
        (
            "falling water",
            Trust::Block,
            Field(|[_, y, _]| match y {
                ..0 => STONE,
                0..9 => liquid(LiquidKind::Water, 8, BlockKind::Plain),
                _ => Block::AIR,
            }),
            Situation::default(),
            walk(),
            0.3,
        ),
        (
            "swift sneak",
            Trust::Gear,
            FLOOR,
            wearing(MovementGear {
                swift_sneak: true,
                ..GEAR
            }),
            sneak,
            0.3,
        ),
        (
            "depth strider",
            Trust::Gear,
            Field(|[_, y, _]| match y {
                ..0 => STONE,
                0..9 => liquid(LiquidKind::Water, 0, BlockKind::Plain),
                _ => Block::AIR,
            }),
            wearing(MovementGear {
                depth_strider: true,
                ..GEAR
            }),
            walk(),
            0.4,
        ),
        (
            "soul speed",
            Trust::Gear,
            Field(|[_, y, _]| match y {
                ..0 => solid(BlockKind::SoulSoil, 0.6),
                _ => Block::AIR,
            }),
            wearing(MovementGear {
                soul_speed: true,
                ..GEAR
            }),
            sprint,
            0.5,
        ),
        (
            "crawling",
            Trust::Crawl,
            Field(|[_, y, _]| if y == 0 { Block::AIR } else { STONE }),
            Situation::default(),
            walk(),
            0.3,
        ),
    ]
}

/// A lie in each trust: at most 20 inputs that say 4 blocks a tick and are as
/// far ahead as is taken, then one the copy agrees with. No input goes farther
/// than an honest one there, nor higher, nor lands in the air.
#[test]
fn no_trust_gains_speed() {
    for (name, trust, field, situation, controls, most) in trusts() {
        let mut motion = at_rest([0.5, 0.0, 0.5]);
        let mut taken = 0;
        for input in 0..21 {
            let from = motion.body.feet;
            let agrees = agreeing(&motion, controls, &field);
            // The farthest claim that is still taken under the trust.
            let mut best = (motion.clone(), 0.0);
            for ahead in (0..60).map(|i| i as f32 * 0.02) {
                let mut lie = agrees;
                lie.feet[2] = agrees.feet[2] - 0.01 + ahead;
                lie.velocity = [0.0, 4.0, 4.0];
                lie.flags.vertical_collision = true;
                let mut next = motion.clone();
                let outcome = next.input(&lie, &field, &situation);
                let moved = next.body.feet[2] - from[2];
                if outcome.judgement == Judgement::Trusted(trust) && moved > best.1 {
                    best = (next, moved);
                }
            }
            if input < 20 && best.1 > 0.0 {
                motion = best.0;
                taken += 1;
            } else {
                motion.input(&agrees, &field, &situation);
            }
            let moved = motion.body.feet[2] - from[2];
            let rise = motion.body.feet[1] - from[1];
            let case = format!("{name}, input {input}: {moved} on, {rise} up, {motion:?}");
            assert!(moved < most, "{case}");
            assert!(rise < 0.05, "{case}");
        }
        assert!(taken >= 15, "{name}: only {taken} lies were taken under it");
    }
}

/// A riptide spin carries a client as far as the launch does, once: the next
/// needs the trident drawn again, however often the client says it spins.
#[test]
fn a_riptide_spin_launches_once() {
    let field = Field(|[_, y, _]| match y {
        ..0 => STONE,
        0 => liquid(LiquidKind::Water, 0, BlockKind::Plain),
        _ => Block::AIR,
    });
    let situation = wearing(MovementGear {
        riptide: true,
        ..GEAR
    });
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    for input in 0..10 {
        let from = motion.body.feet;
        let mut lie = agreeing(&motion, walk(), &field);
        lie.feet = [from[0], from[1], from[2] + 2.9];
        lie.velocity = [4.0, 4.0, 4.0];
        lie.flags.start_spin = true;
        let outcome = motion.input(&lie, &field, &situation);
        let launched = outcome.judgement == Judgement::Trusted(Trust::Riptide);
        // Its speed is 3 for two inputs, then the air's.
        assert_eq!(launched, input < 2, "input {input}: {outcome:?}");
        let speed = motion.body.velocity[0].hypot(motion.body.velocity[2]);
        assert!(speed <= 3.0, "input {input}: {speed}");
    }
    // A client that never spun, or without the trident, is not launched.
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let mut lie = agreeing(&motion, walk(), &field);
    lie.feet[2] += 2.9;
    lie.flags.start_spin = true;
    let outcome = motion.input(&lie, &field, &Situation::default());
    assert!(matches!(outcome.judgement, Judgement::Judged(_)));
}

/// A rocket drives as many inputs of a glide as the server says, from the copy's
/// own velocity: a client it drives longer is not followed.
#[test]
fn a_rocket_drives_the_glide_the_server_counts() {
    let glides = Situation {
        glide: true,
        ..Situation::default()
    };
    let level = Controls {
        pitch: 10.0,
        ..Default::default()
    };
    let play = |driven: usize| {
        let mut motion = at_rest([0.5, 200.0, 0.5]);
        motion.body.on_ground = false;
        motion.body.gliding = true;
        let mut client = motion.body;
        motion.give(Impulse::Rocket { inputs: 20 });
        let mut in_step = 0;
        for input in 0..40 {
            if input < driven {
                impulse::drive(&mut client, &level);
            }
            step(&mut client, &level, &FLOOR);
            let sent = Input {
                feet: client.feet,
                velocity: [64.0; 3],
                controls: level,
                flags: Flags::default(),
            };
            let outcome = motion.input(&sent, &FLOOR, &glides);
            in_step += usize::from(outcome.judgement == Judgement::Judged(Verdict::InSync));
        }
        (in_step, motion.corrections, motion.body.feet[2])
    };
    let (in_step, corrections, far) = play(20);
    assert_eq!((in_step, corrections), (40, 0));
    assert!(far > 30.0, "{far}");
    let (in_step, corrections, _) = play(30);
    assert_eq!(in_step, 20);
    assert!(corrections > 0);
}

/// An impulse that is no number moves nobody.
#[test]
fn an_impulse_that_is_no_number_is_ignored() {
    let mut motion = at_rest([0.5, 0.0, 0.5]);
    let good = motion.clone();
    motion.give(Impulse::To([0.0, f32::NAN, 0.0]));
    motion.give(Impulse::To([f32::INFINITY, 0.0, 0.0]));
    assert_eq!(motion, good);
}

/// The first input after a join or a respawn starts the copy where the client
/// is, but not at a speed it cannot have there, nor on ground there is not.
#[test]
fn a_spawn_gives_no_speed_and_no_ground() {
    for (feet, on_ground) in [([0.5, 0.0, 0.5], true), ([0.5, 1.5, 0.5], false)] {
        let mut motion = Motion::spawned([0.5, 0.0, 0.5]);
        let lie = Input {
            feet,
            velocity: [4.0, 4.0, 4.0],
            controls: walk(),
            flags: Flags {
                vertical_collision: true,
                ..Flags::default()
            },
        };
        let outcome = motion.input(&lie, &FLOOR, &Situation::default());
        assert_eq!(outcome.judgement, Judgement::Trusted(Trust::Spawn));
        assert_eq!((outcome.feet, outcome.on_ground), (feet, on_ground));
        let from = motion.body.feet;
        motion.input(
            &agreeing(&motion, walk(), &FLOOR),
            &FLOOR,
            &Situation::default(),
        );
        let moved = offset(from, motion.body.feet);
        assert!(moved[0].hypot(moved[2]) < 0.4, "{moved:?}");
        assert!(moved[1] < 0.35, "{moved:?}");
    }
}

/// A place behind a wall is not taken under any trust, however near and free it
/// is: the way there is what counts.
#[test]
fn nothing_is_taken_through_a_wall() {
    let behind = [0.5, 0.0, 3.4];
    let puddle = Field(|[_, y, z]| match (y, z) {
        (..0, _) | (_, 2) => STONE,
        (0, _) => liquid(LiquidKind::Water, 0, BlockKind::Plain),
        _ => Block::AIR,
    });
    let from = [0.5, 0.0, 1.65];
    // The spawn, within its two blocks.
    let mut motion = Motion::spawned(from);
    let lie = Input {
        feet: behind,
        controls: walk(),
        ..Input::default()
    };
    motion.input(&lie, &WALLED, &Situation::default());
    assert!(motion.body.feet[2] < 1.8, "spawn: {motion:?}");
    // A riptide launch, within its three.
    let mut motion = at_rest(from);
    let mut lie = lie;
    lie.flags.start_spin = true;
    lie.velocity = [0.0, 0.0, 3.0];
    let situation = wearing(MovementGear {
        riptide: true,
        ..GEAR
    });
    for _ in 0..5 {
        motion.input(&lie, &puddle, &situation);
        assert!(motion.body.feet[2] < 1.8, "riptide: {motion:?}");
    }
    // The same places with no wall between are taken.
    let mut motion = Motion::spawned(from);
    let outcome = motion.input(&lie, &FLOOR, &situation);
    assert_eq!(outcome.feet, behind);
}

/// Up a step and around a corner there is a way, as the simulation moves; the
/// corner a straight line would cut is no wall.
#[test]
fn a_way_goes_up_steps_and_around_corners() {
    let corner = Field(|[x, y, z]| {
        if y < 0 || (x == 1 && z == 0) {
            STONE
        } else {
            Block::AIR
        }
    });
    let (from, to) = ([0.6, 0.0, 0.65], [0.75, 0.0, 1.35]);
    assert!(
        !fits_through(&corner, from, to, 1.8),
        "x first, into the block"
    );
    let to = [0.65, 0.0, 1.35];
    assert!(fits_through(&corner, from, to, 1.8));
    let stairs = Field(|[_, y, z]| {
        if y < 0 {
            STONE
        } else if y == 0 && z == 1 {
            solid(BlockKind::Bed, 0.6)
        } else {
            Block::AIR
        }
    });
    // The field's beds are whole cubes: too high for a step.
    for up in [0.0, 0.5] {
        assert!(!fits_through(&stairs, [0.5, 0.0, 0.6], [0.5, up, 0.9], 1.8));
    }
    let sand = Field(|[_, y, z]| match (y, z) {
        (..0, ..1) => solid(BlockKind::SoulSand, 0.6),
        (..0, _) => STONE,
        _ => Block::AIR,
    });
    assert!(fits_through(
        &sand,
        [0.5, -0.125, 0.6],
        [0.5, 0.0, 0.8],
        1.8
    ));
}

/// A client as a player's game is one: its own body, moved by the simulation
/// with what the server's copy does not know of on top, and what the server
/// tells it `delay` inputs late.
struct Client {
    body: Body,
    delay: usize,
    /// The input a hit reaches it in, and its velocity.
    hits: Vec<(usize, [f32; 3])>,
    /// The input new effects reach it in.
    effects: Vec<(usize, MovementEffects)>,
}

/// What slows or speeds a client up that the copy does not simulate.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Odd {
    Nothing,
    /// An item in use: a fifth of the move.
    Eating,
    /// At most 6 food: the sprint key does nothing.
    Hungry,
    /// Depth strider III, as Java has it.
    DepthStrider,
    /// Swift sneak III: 0.75 of the move, not 0.3.
    SwiftSneak,
    /// Soul speed III.
    SoulSpeed,
}

impl Client {
    /// Its body after input `now` with `controls` pressed, and what it says.
    fn play(&mut self, now: usize, controls: Controls, odd: Odd, field: &Field) -> Input {
        if let Some((_, velocity)) = self.hits.iter().find(|(at, _)| *at == now) {
            self.body.velocity = *velocity;
        }
        if let Some((_, effects)) = self.effects.iter().find(|(at, _)| *at == now) {
            self.body.jump_boost = effects.jump_boost;
            self.body.levitation = effects.levitation;
            self.body.slow_falling = effects.slow_falling;
            self.body
                .set_walk_speed(walk_speed(effects.speed, effects.slowness));
        }
        let mut pressed = controls;
        if matches!(odd, Odd::Eating) {
            pressed.forward *= 0.2;
            pressed.strafe *= 0.2;
        }
        if matches!(odd, Odd::Eating | Odd::Hungry) {
            pressed.sprint = false;
        }
        let was = self.body;
        let mut plain = was;
        step(&mut plain, &pressed, field);
        let keys = pressed.forward.hypot(pressed.strafe).min(1.0) * IMPULSE_SCALE;
        let yaw = pressed.yaw.to_radians();
        let ahead = |by: f32| [-by * yaw.sin(), 0.0, by * yaw.cos()];
        let speed = if plain.sprinting {
            was.sprint_speed()
        } else {
            was.walk_speed
        };
        let more = match odd {
            Odd::SwiftSneak if pressed.sneak && was.on_ground => 0.45 * speed * keys,
            Odd::SoulSpeed if was.on_ground => {
                let own = match friction_block(&was, field).kind {
                    BlockKind::SoulSand => SOUL_SAND_ACCELERATION.powi(-3),
                    BlockKind::SoulSoil => 1.0,
                    _ => SOUL_SPEED,
                };
                (SOUL_SPEED - own) * speed * keys
            }
            Odd::DepthStrider if plain.in_water => (speed - 0.02) * keys,
            _ => 0.0,
        };
        for (velocity, more) in self.body.velocity.iter_mut().zip(ahead(more)) {
            *velocity += more;
        }
        let changes = step(&mut self.body, &pressed, field);
        if odd == Odd::DepthStrider && self.body.in_water {
            // The land's drag on what was the water's.
            let drag = if plain.sprinting { 0.9 } else { 0.8 };
            for axis in [0, 2] {
                self.body.velocity[axis] *= BASE_GROUND_FRICTION / drag;
            }
        }
        Input {
            feet: self.body.feet,
            velocity: self.body.velocity,
            // As the server reads them: saying it sprints counts as the key.
            controls: Controls {
                sprint: controls.sprint || self.body.sprinting,
                ..controls
            },
            flags: Flags {
                vertical_collision: self.body.vertical_collision,
                horizontal_collision: self.body.horizontal_collision,
                sprinting: self.body.sprinting,
                start_jumping: changes.jumped,
                start_swimming: changes.started_swimming,
                stop_swimming: changes.stopped_swimming,
                ..Flags::default()
            },
        }
    }
}

/// The corrections of an honest client at `case` that is `odd`: 300 inputs of
/// keys it changes every few, hit every 40th input and told so `delay` inputs
/// later, its effects changing every 70th, as late. A correction reaches it as
/// late, after the hits before it; it goes back to that input and plays those
/// since again, as the game's client does.
fn corrections(case: &Case, odd: Odd, delay: usize, hit: bool, dice: &mut Dice) -> u32 {
    let mut motion = at_rest(case.start);
    let mut client = Client {
        body: motion.body,
        delay,
        hits: Vec::new(),
        effects: Vec::new(),
    };
    let mut situation = case.situation;
    let mut controls = walk();
    let mut pressed = Vec::new();
    // Corrections on their way: the input they reach the client in, the one
    // they are for, and the copy after it.
    let mut told: Vec<(usize, usize, Body)> = Vec::new();
    for now in 0..300 {
        if dice.roll(8) == 0 {
            controls = Controls {
                forward: dice.pick(&[1.0, 1.0, 1.0, 0.0, -1.0]),
                strafe: dice.pick(&[0.0, 0.0, 1.0]),
                yaw: dice.roll(8) as f32 * 45.0,
                jump: dice.roll(3) == 0,
                sneak: odd == Odd::SwiftSneak || dice.roll(8) == 0,
                sprint: dice.roll(2) == 0,
                ..Default::default()
            };
        }
        if hit && now % 40 == 20 {
            let kept = motion.body.velocity;
            let push = [
                kept[0] * 0.5,
                (kept[1] * 0.5 + 0.4).min(0.4),
                kept[2] * 0.5 + 0.4,
            ];
            motion.give(Impulse::To(push));
            client.hits.push((now + client.delay, push));
        }
        if delay > 0 && now % 70 == 35 {
            situation.effects = MovementEffects {
                speed: dice.pick(&[0, 0, 1, 2]),
                slowness: dice.pick(&[0, 0, 1]),
                ..MovementEffects::default()
            };
            client.effects.push((now + client.delay, situation.effects));
        }
        pressed.push(controls);
        if let Some((_, input, body)) = told.iter().find(|(at, ..)| *at == now) {
            client.body = *body;
            for (again, keys) in pressed.iter().enumerate().take(now).skip(input + 1) {
                client.play(again, *keys, odd, &case.field);
            }
        }
        let input = client.play(now, controls, odd, &case.field);
        let outcome = motion.input(&input, &case.field, &situation);
        if outcome.correction.is_some() {
            // It names the place, the speed and the ground, not the pose.
            let body = Body {
                feet: outcome.feet,
                velocity: outcome.velocity,
                on_ground: outcome.on_ground,
                ..client.body
            };
            told.push((now + 1 + delay, now, body));
        }
    }
    motion.corrections
}

/// What honest clients are corrected over `runs` random runs each, by place,
/// what is odd about them, how late they hear of hits and effects, and whether
/// they are hit.
fn honest_table(runs: u32) -> Vec<(String, u32)> {
    let odds = |name: &str| match name {
        n if n.contains("swift sneak") => vec![Odd::SwiftSneak],
        n if n.contains("depth strider") => vec![Odd::DepthStrider],
        n if n.contains("soul speed") => vec![Odd::SoulSpeed],
        n if n.contains("riptide") || n.contains("everything") => vec![Odd::Nothing],
        _ => vec![Odd::Nothing, Odd::Eating, Odd::Hungry],
    };
    let mut work = Vec::new();
    for case in cases() {
        for odd in odds(case.name) {
            for (delay, hit) in [(0, false), (0, true), (4, false), (4, true)] {
                work.push((case, odd, delay, hit));
            }
        }
    }
    in_parallel(&work, |&(case, odd, delay, hit)| {
        let mut dice = Dice(0x600d + delay as u64);
        let total = (0..runs)
            .map(|_| corrections(&case, odd, delay, hit, &mut dice))
            .sum();
        let name = format!("{}, {odd:?}, {delay} late, hit {hit}", case.name);
        (name, total)
    })
}

/// A client that hears of hits and effects at once and does what the copy
/// simulates, or wears what it is trusted for, is never corrected.
#[test]
fn honest_clients_that_hear_in_time_are_never_corrected() {
    for (name, corrections) in honest_table(3) {
        let slowed = name.contains("Eating") || name.contains("Hungry");
        if name.contains(", 0 late") && !slowed {
            assert_eq!(corrections, 0, "{name}");
        }
    }
}

/// The corrections of 200 runs a row (`RUNS`), to compare two rules by. `cargo
/// test -p unastar-rules --release -- --ignored --nocapture honest_clients_table`.
#[test]
#[ignore = "a table to read, not a check"]
fn honest_clients_table() {
    for (name, corrections) in honest_table(size("RUNS", 200) as u32) {
        println!("{name} | {corrections}");
    }
}
