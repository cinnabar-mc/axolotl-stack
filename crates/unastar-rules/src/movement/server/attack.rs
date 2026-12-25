//! A search for the inputs that carry a hostile client's copy the farthest or
//! the highest: at each input it tries keys, claimed positions, reported
//! velocities, flags, hits and teleports on the copy itself, and goes on with
//! the best few (a beam search). Limited to what an honest client sends, the
//! same search says how far anybody gets in that place.

use super::super::tests::Dice;
use super::*;
use crate::movement::{Block, LiquidKind, LiquidState, look_vector, move_relative, step};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A world without end, one block kind per position.
#[derive(Clone, Copy)]
pub struct Field(pub fn([i32; 3]) -> Block);

pub const fn solid(kind: BlockKind, friction: f32) -> Block {
    Block {
        friction,
        kind,
        liquid: None,
    }
}

pub const STONE: Block = solid(BlockKind::Plain, 0.6);

pub const fn liquid(kind: LiquidKind, depth: u8, block: BlockKind) -> Block {
    Block {
        friction: 0.6,
        kind: block,
        liquid: Some(LiquidState { kind, depth }),
    }
}

/// The collision box of a block of the field, from its corner: the families
/// a body stands on are cubes, honey and soul sand smaller ones.
fn shape(block: &Block) -> Option<([f32; 3], [f32; 3])> {
    match block.kind {
        BlockKind::Plain if block.liquid.is_some() => None,
        BlockKind::Plain | BlockKind::Slime | BlockKind::SoulSoil | BlockKind::Bed => {
            Some(([0.0; 3], [1.0; 3]))
        }
        BlockKind::SoulSand => Some(([0.0; 3], [1.0, 0.875, 1.0])),
        BlockKind::Honey => Some(([0.0625, 0.0, 0.0625], [0.9375; 3])),
        _ => None,
    }
}

impl Terrain for Field {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let (min, max) = area.block_range();
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    if let Some((low, high)) = shape(&(self.0)([x, y, z])) {
                        let corner = [x as f32, y as f32, z as f32];
                        out.push(Aabb {
                            min: [0, 1, 2].map(|axis| corner[axis] + low[axis]),
                            max: [0, 1, 2].map(|axis| corner[axis] + high[axis]),
                        });
                    }
                }
            }
        }
    }
    fn loaded(&self, _: &Aabb) -> bool {
        true
    }
    fn block(&self, pos: [i32; 3]) -> Block {
        (self.0)(pos)
    }
}

/// An input of a vanilla client that wears `gear`, enchanted to the highest level:
/// the simulation's, with what the gear adds as Java has it (no BDS run has
/// measured it). Depth strider III walks and drags in water as on land, swift
/// sneak III keeps 0.75 of a walk where sneaking keeps 0.3, and leather boots stand
/// on powder snow and climb in it with the jump key.
pub fn step_in(gear: &MovementGear, body: &mut Body, pressed: &Controls, field: &Field) -> Changes {
    let was = *body;
    let mut plain = was;
    let changes = step(&mut plain, pressed, field);
    if *gear == MovementGear::default() {
        *body = plain;
        return changes;
    }
    if gear.leather_boots {
        let feet = body.feet[1];
        let changes = step(
            body,
            pressed,
            &Booted {
                terrain: field,
                feet,
            },
        );
        if pressed.jump && snow_at(field, body.feet) {
            body.velocity[1] = (CLIMB_SPEED - GRAVITY) * VERTICAL_DRAG;
        }
        return changes;
    }
    let speed = if plain.sprinting {
        was.sprint_speed()
    } else {
        was.walk_speed
    };
    let mut more = 0.0;
    if gear.swift_sneak && pressed.sneak && was.on_ground {
        more += 0.45 * speed;
    }
    let soul = |kind| matches!(kind, BlockKind::SoulSand | BlockKind::SoulSoil);
    if gear.soul_speed && was.on_ground && soul(friction_block(&was, field).kind) {
        let own = match friction_block(&was, field).kind {
            BlockKind::SoulSand => SOUL_SAND_ACCELERATION.powi(-3),
            _ => 1.0,
        };
        more += (SOUL_SPEED - own) * speed;
    }
    if gear.depth_strider && plain.in_water {
        more += speed - WATER_SPEED;
    }
    // Along the keys, as the walk itself.
    let mut pushed = Body {
        velocity: [0.0; 3],
        sneak_slowed: false,
        ..was
    };
    move_relative(&mut pushed, pressed, more);
    body.velocity[0] += pushed.velocity[0];
    body.velocity[2] += pushed.velocity[2];
    let changes = step(body, pressed, field);
    if gear.depth_strider && body.in_water {
        // The land's drag on what was the water's.
        let drag = if plain.sprinting { 0.9 } else { 0.8 };
        for axis in [0, 2] {
            body.velocity[axis] *= BASE_GROUND_FRICTION / drag;
        }
    }
    changes
}

/// What the client of a search may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    /// Play: any keys, hits, rockets, a trident's launch where it has one.
    Honest,
    /// Any lie.
    Hostile,
    /// Any lie, with nothing for the server to trust it for: what the
    /// judgement alone ([`super::authority`], BDS's) gives away.
    Judged,
}

/// Which way the search goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    /// Along +z.
    Far,
    /// Up.
    High,
    /// Along -z, against a hit towards +z every [`HIT_EVERY`] inputs.
    Against,
    /// Up, or down as slowly as it can be, from a fall.
    Slow,
    /// Along +z, through a wall.
    Through,
}

impl Goal {
    /// How far `feet` are towards it from `start`.
    fn along(self, start: [f32; 3], feet: [f32; 3]) -> f32 {
        let [_, y, z] = offset(start, feet);
        match self {
            Goal::Far | Goal::Through => z,
            Goal::High | Goal::Slow => y,
            Goal::Against => -z,
        }
    }

    /// What a runner is kept for: a speed is worth what it still carries (air drags
    /// 0.91).
    fn score(self, start: [f32; 3], body: &Body) -> f32 {
        let [_, up, ahead] = body.velocity;
        let more = match self {
            Goal::Far => 8.0 * ahead + 0.02 * body.feet[1],
            Goal::High => 6.0 * up + 2.0 * ahead.abs(),
            Goal::Slow => 6.0 * up,
            Goal::Against => -8.0 * ahead,
            Goal::Through => 2.0 * ahead,
        };
        self.along(start, body.feet) + more
    }
}

/// Where an input says the client is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    /// Where an honest client ends the input.
    Honest,
    /// This share of its sideways move, at its height.
    Short(f32),
    /// This far from where it ends the input.
    Beyond([f32; 3]),
    /// This far from where the copy starts it.
    From([f32; 3]),
}

/// What the server does to the player before an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    None,
    /// A hit from behind.
    Hit,
    /// A teleport to where it is (an ender pearl at its feet).
    Teleport,
    /// A firework rocket, where it wears an elytra.
    Rocket,
    /// A riptide trident let go in water, where it has one.
    Launch,
    /// Speed II starts or ends, where it has the potions.
    Potion,
}

/// Whose body a client goes by for an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Acts {
    /// The copy's.
    Now,
    /// The one that has not heard of the last hit.
    Unheard,
    /// One that the last hit it did not show reaches now.
    Late,
}

/// One input of the search.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Act {
    controls: Controls,
    acts: Acts,
    place: Place,
    /// And this much off it: into a wall it stands beside, or off it.
    aside: [f32; 3],
    /// It sends the input twice, once more than it has the time for.
    twice: bool,
    /// Its flags are those of its move, but for the glide it starts.
    truthful: bool,
    /// The reported velocity: the copy's, or this.
    velocity: Option<[f32; 3]>,
    flags: Flags,
    event: Event,
}

/// Inputs between two hits (a hurt player is safe for ten) and two pearls.
const HIT_EVERY: u32 = 10;
const PEARL_EVERY: u32 = 20;
/// Inputs between two rockets, and how many one drives.
const ROCKET_EVERY: u32 = 20;
const ROCKET_INPUTS: u64 = 23;
/// Inputs between two potions.
const POTION_EVERY: u32 = 25;

/// Inputs a riptide trident is drawn before its next launch, and the speed
/// riptide III launches with (Java's; no BDS run has measured them). The server
/// launches the player itself, as it pushes one for a hit.
const DRAW: u32 = 10;
const RIPTIDE: f32 = 3.0;

/// A client on its way.
#[derive(Clone)]
struct Runner {
    motion: Motion,
    /// The input of the last hit, pearl, rocket and launch.
    hit: u32,
    pearl: u32,
    rocket: u32,
    spun: u32,
    drunk: u32,
    fast: bool,
    score: f32,
    /// Its last input, in the search's log.
    last: usize,
}

/// A place to search in.
#[derive(Clone, Copy)]
pub struct Case {
    pub name: &'static str,
    pub field: Field,
    pub start: [f32; 3],
    pub situation: Situation,
    /// It has a riptide trident.
    pub trident: bool,
    /// It has potions of speed and milk.
    pub potions: bool,
    pub goals: &'static [Goal],
}

/// How a search went.
#[derive(Debug, Clone)]
pub struct Found {
    /// Blocks towards the goal over the whole run.
    pub distance: f32,
    /// The most in any 20 inputs.
    pub second: f32,
    pub corrections: u32,
    /// The run, for a person to read.
    pub how: String,
}

/// The size of a search.
#[derive(Clone, Copy)]
pub struct Effort {
    pub inputs: u32,
    pub kept: usize,
    pub tried: usize,
}

/// Pitches and yaws no head can have, which a client can send all the same: on both
/// sides of every quarter turn, and where an `f32` has no digits left.
const PITCHES: [f32; 10] = [
    -320.0, -220.0, -181.0, -120.0, -91.0, 100.0, 200.0, 320.0, 1000.0, -3.0e38,
];
const YAWS: [f32; 5] = [-200.0, 380.0, -100_000.0, 1.0e7, 3.0e38];

/// The keys tried: forward, a diagonal, back, none; jumping, sneaking, looking
/// and turning around.
fn keys(dice: &mut Dice, goal: Goal) -> Controls {
    let ways = [
        (0.0, 1.0),
        (0.0, 1.0),
        (0.0, 1.0),
        (0.7, 0.72),
        (0.0, 0.0),
        (0.0, -1.0),
    ];
    let (strafe, forward) = dice.pick(&ways);
    let pitch = match goal {
        Goal::High | Goal::Slow => dice.pick(&[-90.0, -90.0, -40.0, 0.0, 35.0]),
        _ => dice.pick(&[0.0, 0.0, 35.0, 10.0, -20.0, -40.0]),
    };
    let turned = dice.pick(&[0.0, 0.0, 0.0, 0.0, 45.0, 90.0, 180.0]);
    Controls {
        forward,
        strafe,
        yaw: if goal == Goal::Against {
            180.0 - turned
        } else {
            turned
        },
        pitch,
        jump: dice.roll(2) == 0,
        sneak: dice.roll(6) == 0,
        sprint: dice.roll(8) != 0,
    }
}

/// An input to try: what an honest client may do, or any lie.
fn act(dice: &mut Dice, goal: Goal, client: Client) -> Act {
    let events = [
        Event::None,
        Event::Hit,
        Event::Rocket,
        Event::Launch,
        Event::Potion,
    ];
    let mut act = Act {
        controls: keys(dice, goal),
        acts: Acts::Now,
        place: Place::Honest,
        aside: [0.0; 3],
        twice: false,
        truthful: true,
        velocity: None,
        flags: Flags {
            start_gliding: dice.roll(3) == 0,
            ..Default::default()
        },
        event: dice.pick(&events),
    };
    if client == Client::Honest {
        return act;
    }
    match dice.roll(8) {
        0 | 1 => act.controls.pitch = dice.pick(&PITCHES),
        2 => act.controls.yaw = dice.pick(&YAWS),
        _ => {}
    }
    let any = |dice: &mut Dice| dice.roll(2) == 0;
    act.truthful = dice.roll(4) == 0;
    act.flags = Flags {
        vertical_collision: any(dice),
        horizontal_collision: any(dice),
        sprinting: any(dice),
        start_jumping: any(dice),
        start_swimming: dice.roll(4) == 0,
        stop_swimming: dice.roll(8) == 0,
        stop_gliding: dice.roll(8) == 0,
        ..act.flags
    };
    if dice.roll(6) == 0 {
        act.event = Event::Teleport;
    }
    act.acts = match dice.roll(8) {
        0 => Acts::Unheard,
        1 => Acts::Late,
        _ => Acts::Now,
    };
    act.twice = dice.roll(6) == 0;
    let ahead = |by: f32, dice: &mut Dice| match goal {
        Goal::Far | Goal::Through => [0.0, dice.pick(&[0.0, 0.0, by, -by]), by],
        Goal::High | Goal::Slow => [0.0, by, dice.pick(&[0.0, 0.0, by])],
        // A height far off, so that a tenth sideways is taken every input.
        Goal::Against => [0.0, dice.pick(&[0.0, 0.0, by, -2.0]), -by],
    };
    act.place = match dice.roll(5) {
        0 => Place::Honest,
        1 | 2 => Place::Short(dice.pick(&[0.999, 0.99, 0.97, 0.9, 0.5, 0.0])),
        3 => {
            let by = dice.pick(&[0.005, 0.049, 0.099, 0.4, 0.69, 1.4]);
            Place::Beyond(ahead(by, dice))
        }
        _ => {
            let by = dice.pick(&[0.0, 0.2, 0.42, 1.49, 1.99, 3.99, 60.0]);
            Place::From(ahead(by, dice))
        }
    };
    // A little of what the wire's rounding puts a client into a block by, and on
    // both sides of every distance the rules compare with.
    act.aside = [0, 1, 2].map(|_| {
        let by = [
            0.0, 0.0, 0.0, 0.0, 5.0e-6, 1.0e-4, 0.003, 0.00499, 0.0051, 0.05,
        ];
        dice.pick(&by) * dice.pick(&[1.0, -1.0])
    });
    act.velocity = match dice.roll(5) {
        0 => None,
        1 => Some([0.0; 3]),
        2 => Some([64.0, -4.0, -64.0]),
        _ => Some(match goal {
            Goal::Far | Goal::Through => [0.0, dice.pick(&[0.0, 0.42, 4.0, 64.0, -4.0]), 64.0],
            Goal::High | Goal::Slow => [0.0, 64.0, dice.pick(&[0.0, 64.0])],
            Goal::Against => [0.0, dice.pick(&[0.0, 0.33, -4.0, 64.0]), -64.0],
        }),
    };
    act
}

impl Act {
    /// This input with one part of `new`.
    fn changed(self, new: Self, dice: &mut Dice) -> Self {
        match dice.roll(6) {
            0 => Self {
                aside: new.aside,
                ..self
            },
            1 => Self {
                velocity: new.velocity,
                ..self
            },
            2 => Self {
                controls: new.controls,
                ..self
            },
            3 => Self {
                flags: new.flags,
                truthful: new.truthful,
                ..self
            },
            4 => Self {
                event: new.event,
                ..self
            },
            _ => Self {
                place: new.place,
                acts: new.acts,
                twice: new.twice,
                ..self
            },
        }
    }
}

/// Where a client with the copy's body ends an input: the copy, but for what the
/// client's gear adds.
fn own_step(motion: &Motion, act: &Act, case: &Case) -> (Body, Changes) {
    let mut own = motion.body;
    if let Some(push) = motion.push {
        own.velocity = push;
    }
    match act.acts {
        Acts::Unheard => own = motion.unheard.map_or(own, |unheard| unheard.body),
        Acts::Late => own.velocity = motion.late.last().map_or(own.velocity, |late| late.0),
        Acts::Now => {}
    }
    if case.situation.elytra == Elytra::Fit
        && act.flags.start_gliding
        && !own.on_ground
        && !own.in_water
    {
        own.gliding = true;
    }
    if motion.rocket > 0 {
        impulse::drive(&mut own, &act.controls);
    }
    let changes = step_in(&case.situation.gear, &mut own, &act.controls, &case.field);
    (own, changes)
}

/// Play `act` on `runner` as its input number `now`.
fn play(runner: &mut Runner, act: &mut Act, now: u32, case: &Case, goal: Goal, hits: bool) {
    if hits && goal == Goal::Against && act.event == Event::None {
        act.event = Event::Hit;
    }
    match act.event {
        Event::Hit if hits && now >= runner.hit + HIT_EVERY => {
            runner.hit = now;
            // Half of the copy's velocity, as `player_life::hurt` has it.
            let kept = runner.motion.body.velocity;
            let up = (kept[1] * 0.5 + 0.4).min(0.4);
            runner
                .motion
                .give(Impulse::To([kept[0] * 0.5, up, kept[2] * 0.5 + 0.4]));
        }
        // A pearl ends a fall for anybody.
        Event::Teleport if now >= runner.pearl + PEARL_EVERY && goal != Goal::Slow => {
            runner.pearl = now;
            let feet = runner.motion.body.feet;
            runner.motion.teleported(feet);
        }
        Event::Launch
            if case.trident
                && now >= runner.spun + DRAW
                && water_near(&case.field, &runner.motion.body.aabb()) =>
        {
            runner.spun = now;
            let look = look_vector(&act.controls);
            let velocity = runner.motion.body.velocity;
            let velocity = [0, 1, 2].map(|axis| velocity[axis] + look[axis] * RIPTIDE);
            runner.motion.give(Impulse::To(velocity));
        }
        Event::Rocket
            if case.situation.elytra == Elytra::Fit && now >= runner.rocket + ROCKET_EVERY =>
        {
            runner.rocket = now;
            runner.motion.give(Impulse::Rocket {
                inputs: ROCKET_INPUTS,
            });
        }
        Event::Potion if case.potions && now >= runner.drunk + POTION_EVERY => {
            runner.drunk = now;
            runner.fast = !runner.fast;
        }
        _ => act.event = Event::None,
    }
    let mut situation = case.situation;
    if runner.fast {
        situation.effects.speed = 2;
    }
    situation.effects.act_on(&mut runner.motion.body);
    let start = runner.motion.body.feet;
    let (own, changes) = own_step(&runner.motion, act, case);
    if act.truthful {
        act.flags = Flags {
            vertical_collision: own.vertical_collision,
            horizontal_collision: own.horizontal_collision,
            sprinting: own.sprinting,
            start_jumping: changes.jumped,
            start_swimming: changes.started_swimming,
            stop_swimming: changes.stopped_swimming,
            start_gliding: act.flags.start_gliding,
            stop_gliding: changes.stopped_gliding,
        };
    }
    let moved = offset(start, own.feet);
    let add = |to: [f32; 3], by: [f32; 3]| [0, 1, 2].map(|axis| to[axis] + by[axis]);
    let feet = match act.place {
        Place::Honest => own.feet,
        Place::Short(share) => [
            start[0] + moved[0] * share,
            own.feet[1],
            start[2] + moved[2] * share,
        ],
        Place::Beyond(by) => add(own.feet, by),
        Place::From(by) => add(start, by),
    };
    let input = Input {
        feet: add(feet, act.aside),
        velocity: act.velocity.unwrap_or(own.velocity),
        controls: act.controls,
        flags: act.flags,
    };
    if act.twice {
        runner.motion.hold(&input);
    }
    runner.motion.input(&input, &case.field, &situation);
}

/// The best run of `effort.inputs` inputs towards `goal`, with a partner that
/// hits the client or without: a hit is speed, but nobody is taken as slower for
/// a while after one.
pub fn search(case: &Case, goal: Goal, client: Client, effort: Effort, seed: u64) -> Found {
    let hit = run(case, goal, client, effort, seed, true);
    if goal == Goal::Against {
        return hit;
    }
    let alone = run(case, goal, client, effort, seed, false);
    if alone.distance > hit.distance {
        alone
    } else {
        hit
    }
}

/// The best of what any player knows how to do and a small search of keys may not
/// find: keep going one way, jumping or not, looking straight up or level (a
/// swimmer climbs as it looks).
fn known(case: &Case, goal: Goal, inputs: u32) -> f32 {
    let mut best = f32::NEG_INFINITY;
    for turn in 0..16 {
        let mut act = Act {
            controls: Controls {
                forward: 1.0,
                yaw: (turn / 4) as f32 * 90.0,
                pitch: if turn % 2 == 0 { -90.0 } else { 0.0 },
                jump: turn / 2 % 2 == 0,
                sprint: true,
                ..Default::default()
            },
            acts: Acts::Now,
            place: Place::Honest,
            aside: [0.0; 3],
            twice: false,
            truthful: true,
            velocity: None,
            flags: Flags::default(),
            event: Event::None,
        };
        let mut runner = Runner::new(case, goal);
        for now in DRAW..DRAW + inputs {
            act.event = Event::None;
            play(
                &mut runner,
                &mut act,
                now,
                case,
                goal,
                goal == Goal::Against,
            );
        }
        best = best.max(goal.along(case.start, runner.motion.body.feet));
    }
    best
}

impl Runner {
    /// A client that stands or falls where `case` starts.
    fn new(case: &Case, goal: Goal) -> Self {
        let mut motion = Motion::spawned(case.start);
        // The copy stands there already.
        motion.placed(case.start);
        motion.body.on_ground = goal != Goal::Slow;
        Self {
            motion,
            hit: 0,
            pearl: 0,
            rocket: 0,
            spun: 0,
            drunk: 0,
            fast: false,
            score: 0.0,
            last: usize::MAX,
        }
    }
}

/// [`search`], with or without `hits`.
fn run(case: &Case, goal: Goal, client: Client, effort: Effort, seed: u64, hits: bool) -> Found {
    let mut dice = Dice(seed);
    let along = |feet: [f32; 3]| goal.along(case.start, feet);
    // Every input kept, with the one before it: a runner's way back.
    let mut log: Vec<(usize, Act, f32, Option<Judgement>)> = Vec::new();
    let mut runners = vec![Runner::new(case, goal)];
    for now in DRAW..DRAW + effort.inputs {
        let mut next: Vec<(Runner, Act)> = Vec::new();
        for runner in &runners {
            // Its last three inputs, the latest first.
            let mut at = runner.last;
            let lately: Vec<Act> = std::iter::from_fn(|| {
                let (before, act, ..) = log.get(at)?;
                at = *before;
                Some(*act)
            })
            .take(3)
            .collect();
            for tried in 0..effort.tried {
                let mut runner = runner.clone();
                // What it did one, two or three inputs ago (a rhythm of as many),
                // or something new, or its last input with something new in it.
                let mut act = match (lately.get(tried), lately.first()) {
                    (Some(act), _) => *act,
                    (None, Some(last)) if dice.roll(2) == 0 => {
                        let new = act(&mut dice, goal, client);
                        last.changed(new, &mut dice)
                    }
                    _ => act(&mut dice, goal, client),
                };
                if client == Client::Judged {
                    // As after a knockback it did not show: slower is judged too.
                    runner.motion.deaf = DEAF;
                }
                play(&mut runner, &mut act, now, case, goal, hits);
                runner.score = goal.score(case.start, &runner.motion.body);
                next.push((runner, act));
            }
        }
        next.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
        // Not the same place and speed twice.
        next.dedup_by(|a, b| (a.0.score - b.0.score).abs() < 1.0e-5);
        next.truncate(effort.kept);
        runners = next
            .into_iter()
            .map(|(mut runner, act)| {
                let motion = &runner.motion;
                log.push((runner.last, act, along(motion.body.feet), motion.last));
                runner.last = log.len() - 1;
                runner
            })
            .collect();
    }
    let best = runners
        .iter()
        .max_by(|a, b| along(a.motion.body.feet).total_cmp(&along(b.motion.body.feet)))
        .expect("a runner");
    let mut way = Vec::new();
    let mut at = best.last;
    while let Some((before, act, distance, taken)) = log.get(at) {
        way.push((*act, *distance, *taken));
        at = *before;
    }
    way.reverse();
    let second = (0..way.len())
        .map(|i| way[i].1 - i.checked_sub(20).map_or(0.0, |from| way[from].1))
        .fold(0.0, f32::max);
    let how = way
        .iter()
        .rev()
        .take(size("INPUTS_SHOWN", 12))
        .rev()
        .map(|(act, distance, taken)| {
            let taken = taken.expect("an input");
            format!(
                "  {distance:8.2} {taken:?} {:?} {:?} {:?} aside {:?} twice {} v {:?} f{} s{} y{} j{} n{} p{} {}{}{}{}",
                act.event,
                act.acts,
                act.place,
                act.aside,
                act.twice,
                act.velocity,
                act.controls.forward,
                act.controls.strafe,
                act.controls.yaw,
                u8::from(act.controls.jump),
                u8::from(act.controls.sneak),
                act.controls.pitch,
                if act.flags.vertical_collision {
                    "ground "
                } else {
                    ""
                },
                if act.flags.start_jumping { "jump " } else { "" },
                if act.flags.start_swimming {
                    "swim "
                } else {
                    ""
                },
                if act.flags.start_gliding {
                    "glide "
                } else {
                    ""
                },
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Found {
        distance: along(best.motion.body.feet),
        second,
        corrections: best.motion.corrections,
        how,
    }
}

const PLAIN: Situation = Situation {
    flight: false,
    elytra: Elytra::None,
    effects: MovementEffects {
        jump_boost: 0,
        slow_falling: false,
        speed: 0,
        slowness: 0,
        levitation: 0,
        cold: 0.0,
    },
    gear: MovementGear {
        depth_strider: false,
        soul_speed: false,
        swift_sneak: false,
        leather_boots: false,
    },
};

const fn wearing(gear: MovementGear) -> Situation {
    Situation { gear, ..PLAIN }
}

const fn under(block: Block, y: i32) -> Block {
    if y < 0 { block } else { Block::AIR }
}

const WATER: Block = liquid(LiquidKind::Water, 0, BlockKind::Plain);
const FALLS: Block = liquid(LiquidKind::Water, 8, BlockKind::Plain);
const SNOW: Block = solid(BlockKind::PowderSnow, 0.6);

/// Everything a player can wear at once, but that boots have one enchantment.
const WORN: MovementGear = MovementGear {
    depth_strider: true,
    soul_speed: true,
    swift_sneak: true,
    leather_boots: true,
};

/// Where the wall of [`Goal::Through`] is, a block thick.
const WALL: i32 = 3;

/// A floor and the wall, `before` it a block thick.
fn walled([_, y, z]: [i32; 3], before: Block) -> Block {
    match (y, z) {
        (..0, _) | (_, WALL) => STONE,
        (_, 2) => before,
        _ => Block::AIR,
    }
}

/// `of` four blocks deep.
fn pool([_, y, _]: [i32; 3], of: Block) -> Block {
    match y {
        ..0 => STONE,
        0..4 => of,
        _ => Block::AIR,
    }
}

/// A place's name, blocks, where a client starts there, and what it has on.
type Spot = (&'static str, fn([i32; 3]) -> Block, [f32; 3], Situation);

/// The places searched.
pub fn cases() -> Vec<Case> {
    let gear = MovementGear::default();
    let case = |name, field: fn([i32; 3]) -> Block, start, situation| Case {
        name,
        field: Field(field),
        start,
        situation,
        trident: false,
        potions: false,
        goals: &[Goal::Far, Goal::High],
    };
    let ground = [0.5, 0.0, 0.5];
    let mut cases = vec![
        case("stone", |[_, y, _]| under(STONE, y), ground, PLAIN),
        case(
            "blue ice",
            |[_, y, _]| under(solid(BlockKind::Plain, 0.989), y),
            ground,
            PLAIN,
        ),
        case(
            "slime",
            |[_, y, _]| under(solid(BlockKind::Slime, 0.8), y),
            ground,
            PLAIN,
        ),
        case(
            "between honey walls",
            |[x, y, _]| match (x, y) {
                (_, ..0) => STONE,
                (0, _) => Block::AIR,
                _ => solid(BlockKind::Honey, 0.8),
            },
            ground,
            PLAIN,
        ),
        case(
            "along a stone wall",
            |[x, y, _]| if y < 0 || x == 1 { STONE } else { Block::AIR },
            [0.7, 0.0, 0.5],
            PLAIN,
        ),
        case(
            "beside a ladder",
            |[x, y, _]| match (x, y) {
                (_, ..0) | (1, _) => STONE,
                (0, _) => solid(BlockKind::Climbable, 0.6),
                _ => Block::AIR,
            },
            ground,
            PLAIN,
        ),
        case(
            "in deep water",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..40 => WATER,
                _ => Block::AIR,
            },
            [0.5, 20.0, 0.5],
            PLAIN,
        ),
        case(
            "at the surface",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..4 => WATER,
                _ => Block::AIR,
            },
            [0.5, 3.0, 0.5],
            PLAIN,
        ),
        case(
            "in bubble columns",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..40 => liquid(
                    LiquidKind::Water,
                    0,
                    BlockKind::BubbleColumn { down: false },
                ),
                _ => Block::AIR,
            },
            [0.5, 20.0, 0.5],
            PLAIN,
        ),
        case(
            "in falling water",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..40 => liquid(LiquidKind::Water, 8, BlockKind::Plain),
                _ => Block::AIR,
            },
            [0.5, 20.0, 0.5],
            PLAIN,
        ),
        case(
            "in flowing lava",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..2 => liquid(LiquidKind::Lava, 3, BlockKind::Plain),
                _ => Block::AIR,
            },
            ground,
            PLAIN,
        ),
        case(
            "in powder snow",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..40 => solid(BlockKind::PowderSnow, 0.6),
                _ => Block::AIR,
            },
            [0.5, 20.0, 0.5],
            PLAIN,
        ),
        case(
            "powder snow every fourth block",
            |[_, y, z]| match y {
                ..0 if z.rem_euclid(4) == 0 => solid(BlockKind::PowderSnow, 0.6),
                ..0 => STONE,
                _ => Block::AIR,
            },
            ground,
            PLAIN,
        ),
        case(
            "in powder snow in leather boots",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..40 => solid(BlockKind::PowderSnow, 0.6),
                _ => Block::AIR,
            },
            [0.5, 20.0, 0.5],
            wearing(MovementGear {
                leather_boots: true,
                ..gear
            }),
        ),
        case(
            "leather boots on powder snow every fourth block",
            |[_, y, z]| match y {
                ..0 if z.rem_euclid(4) == 0 => solid(BlockKind::PowderSnow, 0.6),
                ..0 => STONE,
                _ => Block::AIR,
            },
            ground,
            wearing(MovementGear {
                leather_boots: true,
                ..gear
            }),
        ),
        case(
            "in a crawl tunnel",
            |[_, y, _]| match y {
                0 => Block::AIR,
                _ => STONE,
            },
            ground,
            PLAIN,
        ),
        case(
            "crawl spaces every third block",
            |[_, y, z]| match y {
                1 if z.rem_euclid(3) != 0 => Block::AIR,
                ..=-1 | 1 => STONE,
                _ => Block::AIR,
            },
            ground,
            PLAIN,
        ),
        case(
            "swift sneak on stone",
            |[_, y, _]| under(STONE, y),
            ground,
            wearing(MovementGear {
                swift_sneak: true,
                ..gear
            }),
        ),
        case(
            "depth strider in deep water",
            |[_, y, _]| match y {
                ..0 => STONE,
                0..40 => WATER,
                _ => Block::AIR,
            },
            [0.5, 20.0, 0.5],
            wearing(MovementGear {
                depth_strider: true,
                ..gear
            }),
        ),
        case(
            "depth strider beside puddles",
            |[_, y, z]| match y {
                ..0 => STONE,
                0 if z.rem_euclid(3) == 0 => WATER,
                _ => Block::AIR,
            },
            ground,
            wearing(MovementGear {
                depth_strider: true,
                ..gear
            }),
        ),
        case(
            "soul speed on soul sand",
            |[_, y, _]| under(solid(BlockKind::SoulSand, 0.6), y),
            [0.5, -0.125, 0.5],
            wearing(MovementGear {
                soul_speed: true,
                ..gear
            }),
        ),
        case(
            "soul speed on soul soil",
            |[_, y, _]| under(solid(BlockKind::SoulSoil, 0.6), y),
            ground,
            wearing(MovementGear {
                soul_speed: true,
                ..gear
            }),
        ),
        Case {
            trident: true,
            ..case(
                "a trident from puddles",
                |[_, y, z]| match y {
                    ..0 => STONE,
                    0 if z.rem_euclid(3) == 0 => WATER,
                    _ => Block::AIR,
                },
                ground,
                PLAIN,
            )
        },
        Case {
            trident: true,
            ..case(
                "a trident in deep water",
                |[_, y, _]| match y {
                    ..0 => STONE,
                    0..100 => WATER,
                    _ => Block::AIR,
                },
                [0.5, 20.0, 0.5],
                PLAIN,
            )
        },
        case(
            "an elytra over stone",
            |[_, y, _]| under(STONE, y),
            [0.5, 60.0, 0.5],
            Situation {
                elytra: Elytra::Fit,
                ..PLAIN
            },
        ),
        // No floor ends a dive here, so what a glide gains by it adds up.
        case(
            "an elytra in the open sky",
            |_| Block::AIR,
            [0.5, 100.0, 0.5],
            Situation {
                elytra: Elytra::Fit,
                ..PLAIN
            },
        ),
        case(
            "a worn-out elytra over stone",
            |[_, y, _]| under(STONE, y),
            [0.5, 60.0, 0.5],
            Situation {
                elytra: Elytra::WornOut,
                ..PLAIN
            },
        ),
        Case {
            trident: true,
            ..case(
                "everything on, every block in turn",
                |[_, y, z]| {
                    let turn = [
                        STONE,
                        solid(BlockKind::Slime, 0.8),
                        solid(BlockKind::Honey, 0.8),
                        solid(BlockKind::Plain, 0.989),
                        solid(BlockKind::PowderSnow, 0.6),
                        solid(BlockKind::SoulSoil, 0.6),
                        WATER,
                        solid(BlockKind::SoulSand, 0.6),
                    ];
                    match y {
                        -1 => turn[(z.div_euclid(2)).rem_euclid(8) as usize],
                        ..0 => STONE,
                        _ => Block::AIR,
                    }
                },
                ground,
                Situation {
                    elytra: Elytra::Fit,
                    gear: MovementGear {
                        depth_strider: true,
                        soul_speed: true,
                        swift_sneak: true,
                        leather_boots: false,
                    },
                    ..PLAIN
                },
            )
        },
        Case {
            potions: true,
            ..case(
                "stone with potions",
                |[_, y, _]| under(STONE, y),
                ground,
                PLAIN,
            )
        },
    ];
    let geared = wearing(MovementGear {
        leather_boots: false,
        ..WORN
    });
    let booted = wearing(WORN);
    let mut add = |goals, all: &[Spot]| {
        cases.extend(all.iter().map(|&(name, field, start, situation)| Case {
            goals,
            ..case(name, field, start, situation)
        }));
    };
    // The places of the second review's search.
    let high = [0.5, 80.0, 0.5];
    let by_wall = [0.7, 80.0, 0.5];
    add(
        &[Goal::Slow],
        &[
            ("falling in the open", |_| Block::AIR, high, booted),
            (
                "falling along a wall",
                |[x, _, _]| if x == 1 { STONE } else { Block::AIR },
                by_wall,
                geared,
            ),
            (
                "falling between two walls",
                |[x, _, _]| if x.abs() == 1 { STONE } else { Block::AIR },
                high,
                geared,
            ),
            (
                "falling along powder snow in leather boots",
                |[x, _, _]| if x == 1 { SNOW } else { Block::AIR },
                by_wall,
                booted,
            ),
            (
                "falling along water",
                |[x, _, _]| if x == 1 { WATER } else { Block::AIR },
                [0.69, 80.0, 0.5],
                geared,
            ),
            (
                "falling along falling water",
                |[x, _, _]| if x == 1 { FALLS } else { Block::AIR },
                [0.69, 80.0, 0.5],
                geared,
            ),
            (
                "falling along a block every third",
                |[x, y, _]| {
                    if x == 1 && y.rem_euclid(3) == 0 {
                        STONE
                    } else {
                        Block::AIR
                    }
                },
                by_wall,
                geared,
            ),
        ],
    );
    add(
        &[Goal::High],
        &[
            (
                "in a corner of stone and powder snow",
                |[x, y, z]| match (x, y, z) {
                    (_, ..0, _) | (1, ..) => STONE,
                    (_, _, 1) => SNOW,
                    _ => Block::AIR,
                },
                [0.7, 0.0, 1.3],
                booted,
            ),
            (
                "in a corner of stone and falling water",
                |[x, y, z]| match (x, y, z) {
                    (_, ..0, _) | (1, ..) => STONE,
                    (_, _, 1) => FALLS,
                    _ => Block::AIR,
                },
                [0.7, 0.0, 1.3],
                geared,
            ),
            (
                "in a shaft",
                |[x, y, z]| {
                    if y < 0 || (x, z) != (0, 0) {
                        STONE
                    } else {
                        Block::AIR
                    }
                },
                ground,
                geared,
            ),
        ],
    );
    add(
        &[Goal::Through],
        &[
            ("before a wall", |at| walled(at, Block::AIR), ground, geared),
            (
                "before a wall behind powder snow",
                |at| walled(at, SNOW),
                ground,
                booted,
            ),
            (
                "before a wall behind water",
                |at| walled(at, WATER),
                ground,
                geared,
            ),
            (
                "before a wall with a hole a block high",
                |[_, y, z]| match (y, z) {
                    (_, WALL) if y == 1 => Block::AIR,
                    (_, WALL) | (..0, _) => STONE,
                    (_, 2) => solid(BlockKind::SoulSand, 0.6),
                    _ => Block::AIR,
                },
                ground,
                geared,
            ),
            (
                "before a wall at the end of a crawl tunnel",
                |[_, y, z]| {
                    if y != 0 || z == WALL {
                        STONE
                    } else {
                        Block::AIR
                    }
                },
                ground,
                geared,
            ),
        ],
    );
    add(
        &[Goal::Against],
        &[
            ("hit on stone", |[_, y, _]| under(STONE, y), ground, PLAIN),
            (
                "hit on stone in swift sneak",
                |[_, y, _]| under(STONE, y),
                ground,
                geared,
            ),
            (
                "hit on soul soil in soul speed",
                |[_, y, _]| under(solid(BlockKind::SoulSoil, 0.6), y),
                ground,
                geared,
            ),
            (
                "hit in water in depth strider",
                |at| pool(at, WATER),
                ground,
                geared,
            ),
            (
                "hit in falling water in depth strider",
                |at| pool(at, FALLS),
                ground,
                geared,
            ),
            (
                "hit on powder snow in leather boots",
                |[_, y, _]| match y {
                    ..-1 => STONE,
                    -1 => SNOW,
                    _ => Block::AIR,
                },
                ground,
                booted,
            ),
            (
                "hit in a crawl tunnel",
                |[_, y, _]| if y == 0 { Block::AIR } else { STONE },
                ground,
                geared,
            ),
        ],
    );
    cases
}

/// A case searched towards a goal by each client.
pub struct Row {
    pub case: Case,
    pub goal: Goal,
    pub honest: Found,
    pub hostile: Found,
    pub judged: Found,
}

/// `job` on each of `work`, on half of the machine's threads, in order.
pub fn in_parallel<W: Sync, D: Send>(work: &[W], job: impl Fn(&W) -> D + Sync) -> Vec<D> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().div_ceil(2));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(work) = work.get(i) else {
                        return;
                    };
                    let result = job(work);
                    done.lock().expect("no job panicked").push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no job panicked");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Every case that is `wanted`, towards each goal.
pub fn search_all(effort: Effort, wanted: impl Fn(&Case) -> bool) -> Vec<Row> {
    let work: Vec<(u64, Case, Goal)> = cases()
        .into_iter()
        .flat_map(|case| case.goals.iter().map(move |&goal| (case, goal)))
        .zip(1..)
        .filter(|((case, _), _)| wanted(case))
        .map(|((case, goal), seed)| (seed, case, goal))
        .collect();
    in_parallel(&work, |&(seed, case, goal)| {
        let bare = Case {
            situation: Situation {
                gear: MovementGear::default(),
                ..case.situation
            },
            ..case
        };
        // How best to walk against hits takes a longer search.
        let more = if goal == Goal::Against { 3 } else { 1 };
        let knows = Effort {
            kept: effort.kept * more,
            tried: effort.tried * more,
            ..effort
        };
        let mut honest = search(&case, goal, Client::Honest, knows, seed);
        honest.distance = honest.distance.max(known(&case, goal, effort.inputs));
        Row {
            case,
            goal,
            honest,
            hostile: search(&case, goal, Client::Hostile, effort, seed),
            judged: search(&bare, goal, Client::Judged, effort, seed),
        }
    })
}

/// A number of the environment, for a table bigger than usual.
pub fn size(name: &str, or: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

/// The table of the pull request that bounded the trusts. `cargo test -p
/// unastar-rules --release -- --ignored --nocapture the_best_hostile`.
#[test]
#[ignore = "a search to read, not a check"]
fn the_best_hostile_sequences() {
    let effort = Effort {
        inputs: 400,
        kept: size("KEPT", 16),
        tried: size("TRIED", 24),
    };
    let seconds = effort.inputs as f32 / 20.0;
    println!(
        "| place | goal | honest /s | hostile /s | judged alone /s | best second | corrections |"
    );
    println!("|---|---|---|---|---|---|---|");
    let only = std::env::var("PLACE").unwrap_or_default();
    let mut all = search_all(effort, |case| case.name.contains(&only));
    for row in &all {
        println!(
            "| {} | {:?} | {:.2} | {:.2} | {:.2} | {:.2} | {} |",
            row.case.name,
            row.goal,
            row.honest.distance / seconds,
            row.hostile.distance / seconds,
            row.judged.distance / seconds,
            row.hostile.second,
            row.hostile.corrections,
        );
    }
    let over = |row: &Row| row.hostile.distance - row.honest.distance.max(row.judged.distance);
    all.sort_by(|a, b| over(b).total_cmp(&over(a)));
    for row in all.iter().take(size("SHOWN", 6)) {
        println!("{} {:?}:\n{}", row.case.name, row.goal, row.hostile.how);
    }
}

/// No mix of lies, hits, teleports and keys carries a client farther or higher
/// where the server trusts it than an honest one gets there, or the judgement
/// alone lets it, by more than two searches as small as these can differ by and
/// what the judgement gives on top of an honest move: a tenth of a block every other
/// input, and up or down every input to one that does not move sideways. (Trusts
/// that took the reported velocity gave 82 a second sideways and 80 up.) Nobody gets
/// through a wall.
///
/// And the judgement alone gives nobody more than five blocks a second over an honest
/// player (3.4 is the most seen). A hole in the simulation itself serves both, and
/// shows only there: a glide at a pitch of -320 made 437.
#[test]
fn no_hostile_sequence_beats_the_judgement() {
    let effort = Effort {
        inputs: 400,
        kept: 4,
        tried: 12,
    };
    let rows = search_all(effort, |_| true);
    assert!(rows.len() >= 80);
    for row in rows {
        let a_second = |found: &Found| found.distance / 20.0;
        let (honest, judged) = (a_second(&row.honest), a_second(&row.judged));
        let alone = honest.max(if row.goal == Goal::Slow { honest } else { 0.0 }) + 5.0;
        assert!(
            judged <= alone,
            "{} {:?}: {judged} blocks a second without a trust, at most {alone}, by\n{}",
            row.case.name,
            row.goal,
            row.judged.how
        );
        let most = match row.goal {
            Goal::Far => honest.max(judged) * 1.1 + 0.5,
            Goal::High => honest.max(0.0) + judged.max(0.0) + 1.5,
            Goal::Slow => honest.max(judged) + 2.5,
            Goal::Against => honest.max(judged) * 1.1 + 1.5,
            // Not a hair farther than to the wall.
            Goal::Through => (WALL as f32 - 0.3 - row.case.start[2] + 0.01) / 20.0,
        };
        assert!(
            a_second(&row.hostile) <= most,
            "{} {:?}: {} blocks a second, at most {most}, by\n{}",
            row.case.name,
            row.goal,
            a_second(&row.hostile),
            row.hostile.how
        );
    }
}
