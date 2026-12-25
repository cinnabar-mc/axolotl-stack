//! Honest players in the worlds of the first 100 random scenarios
//! (`bds_sweep::random`: slabs, stairs, trapdoors, ice, honey, slime, webs, soul
//! sand), some with water over the floor or far above it, taken by the server as it takes a client's inputs
//! (`unastar_rules::movement::server`). They play the scenario's keys, some with
//! what the server's copy does not know of, and hear of the server late.

use bds_sweep::random;
use bds_sweep::scenario::{Corpus, Scenario};
use serde_json::{Value, json};
use unastar_rules::movement::impulse::Impulse;
use unastar_rules::movement::server::{
    Elytra, Flags, Input, Motion, MovementEffects, MovementGear, Situation,
};
use unastar_rules::movement::{Body, Controls, Enchantments, rest, step};

/// A kind of honest client.
#[derive(Debug, Clone, Copy, Default)]
struct Client {
    /// What an item in use leaves of its keys, if it uses one.
    eats: bool,
    /// Too hungry to sprint, whatever the keys.
    hungry: bool,
    /// Hit every 25th input.
    hit: bool,
    /// Its speed changes every 30th input.
    effects: bool,
    /// Boots with depth strider III and soul speed III, leggings with swift sneak III.
    gear: bool,
    /// Water 2 deep over the floor.
    wades: bool,
    /// It starts 20 blocks up in an elytra, which its jump key opens and closes.
    glides: bool,
    /// The inputs after which it hears of a hit, an effect or a correction.
    late: usize,
}

/// A client's body and what is on its way to it, each with the input it reaches
/// it in.
struct Playing {
    body: Body,
    hits: Vec<(usize, [f32; 3])>,
    speeds: Vec<(usize, u8)>,
    corrections: Vec<(usize, usize, Body)>,
}

impl Playing {
    /// Input `now` with `controls` pressed, by the client's own body.
    fn play(&mut self, client: Client, now: usize, controls: Controls, world: &Scene) -> Input {
        if let Some((_, velocity)) = self.hits.iter().find(|(at, _)| *at == now) {
            self.body.velocity = *velocity;
        }
        if let Some((_, speed)) = self.speeds.iter().find(|(at, _)| *at == now) {
            self.body.speed = *speed;
            self.body.follow_speed();
        }
        let mut pressed = controls;
        if client.eats {
            pressed.forward *= 0.2;
            pressed.strafe *= 0.2;
        }
        pressed.sprint &= !client.eats && !client.hungry;
        let changes = step(&mut self.body, &pressed, world);
        let body = &self.body;
        Input {
            feet: body.feet,
            velocity: body.velocity,
            // As the server reads them: the sprint is what the client says it does,
            // not its key.
            controls: Controls {
                sprint: body.sprinting,
                ..controls
            },
            flags: Flags {
                vertical_collision: body.vertical_collision,
                horizontal_collision: body.horizontal_collision,
                sprinting: body.sprinting,
                start_jumping: changes.jumped,
                start_swimming: changes.started_swimming,
                stop_swimming: changes.stopped_swimming,
                start_gliding: changes.started_gliding,
                stop_gliding: changes.stopped_gliding,
            },
        }
    }
}

impl Client {
    /// The scenario of `seed` where this client plays it.
    fn scenario(self, seed: u64) -> Value {
        let mut scenario = random::scenario(seed);
        if self.wades {
            let water = json!({
                "from": [-8, 100, -8], "to": [8, 101, 40], "block": {"name": "minecraft:water"}
            });
            // Over the floor and under what stands on it.
            scenario["world"].as_array_mut().unwrap().insert(1, water);
        }
        if self.glides {
            scenario["start"]["feet"][1] = json!(120);
        }
        scenario
    }

    /// What it wears, as the server knows it.
    fn situation(self) -> Situation {
        let level = if self.gear { 3 } else { 0 };
        Situation {
            elytra: if self.glides {
                Elytra::Fit
            } else {
                Elytra::None
            },
            gear: MovementGear {
                enchantments: Enchantments {
                    depth_strider: level,
                    soul_speed: level,
                    swift_sneak: level,
                },
                ..MovementGear::default()
            },
            ..Situation::default()
        }
    }
}

type Scene = bds_sweep::world::World;

/// The inputs `client` is corrected at playing `scenario` in its `world`.
fn corrections(scenario: &Scenario, world: &Scene, client: Client) -> Vec<usize> {
    let mut corrected = Vec::new();
    let mut motion = Motion::spawned(scenario.start.feet);
    motion.placed(scenario.start.feet);
    let mut situation = client.situation();
    motion.body = scenario.start_body();
    motion.body.enchantments = situation.gear.enchantments;
    motion.body.elytra = client.glides;
    rest(&mut motion.body, world);
    let mut playing = Playing {
        body: motion.body,
        hits: Vec::new(),
        speeds: Vec::new(),
        corrections: Vec::new(),
    };
    let inputs = scenario.read_inputs();
    for (now, input) in inputs.iter().enumerate() {
        if client.hit && now % 25 == 15 {
            let kept = motion.body.velocity;
            let push = [
                kept[0] * 0.5,
                (kept[1] * 0.5 + 0.4).min(0.4),
                kept[2] * 0.5 + 0.4,
            ];
            motion.give(Impulse::To(push));
            playing.hits.push((now + client.late, push));
        }
        if client.effects && now % 30 == 20 {
            let speed = 2 - situation.effects.speed;
            situation.effects = MovementEffects {
                speed,
                ..MovementEffects::default()
            };
            playing.speeds.push((now + client.late, speed));
        }
        // A correction takes it back to its input; it plays those since again.
        let told = playing.corrections.iter().find(|(at, ..)| *at == now);
        if let Some(&(_, from, body)) = told {
            playing.body = body;
            for (again, input) in inputs.iter().enumerate().take(now).skip(from + 1) {
                playing.play(client, again, input.controls, world);
            }
        }
        let sent = playing.play(client, now, input.controls, world);
        let outcome = motion.input(&sent, world, &situation);
        if let Some(velocity) = outcome.correction {
            let mut body = playing.body;
            body.feet = outcome.feet;
            body.velocity = velocity;
            body.on_ground = outcome.on_ground;
            corrected.push(now);
            playing.corrections.push((now + 1 + client.late, now, body));
        }
    }
    corrected
}

/// How often each kind of honest player is corrected in the 100 worlds: at most
/// as often as here, and not at all when it hears of everything at once and does
/// what the copy simulates. The second number is what it was while a trusted
/// client's velocity and place were taken as reported: no player is corrected
/// earlier now than then, in any of the worlds, and five are again after they
/// were twice, where a trust used to take them from afar.
#[test]
fn honest_players_in_random_worlds_are_corrected_no_more_than_before() {
    let plain = Client::default();
    let hit = Client { hit: true, ..plain };
    let effects = Client {
        effects: true,
        ..plain
    };
    let gear = Client {
        gear: true,
        ..plain
    };
    let glides = Client {
        glides: true,
        ..plain
    };
    let wades = |client: Client| Client {
        wades: true,
        ..client
    };
    let hits = |client: Client| Client {
        hit: true,
        ..client
    };
    let late = |client: Client, late| Client { late, ..client };
    let eats = |client: Client| Client {
        eats: true,
        ..client
    };
    let hungry = |client: Client| Client {
        hungry: true,
        ..client
    };
    let clients = [
        ("plain", plain, (0, 0)),
        ("eating", eats(plain), (1, 1)),
        ("hungry", hungry(plain), (3, 3)),
        ("hit", hit, (0, 0)),
        ("hit while eating", eats(hit), (217, 218)),
        ("hit while hungry", hungry(hit), (19, 20)),
        ("hit, heard 4 inputs late", late(hit, 4), (511, 510)),
        (
            "hit, heard in a burst 10 inputs late",
            late(hit, 10),
            (883, 879),
        ),
        ("effects", effects, (0, 0)),
        ("effects, heard 4 inputs late", late(effects, 4), (3, 3)),
        (
            "effects, heard in a burst 10 inputs late",
            late(effects, 10),
            (9, 9),
        ),
        (
            "effects while eating, 4 late",
            late(eats(effects), 4),
            (1, 1),
        ),
        ("hit while eating, 4 late", late(eats(hit), 4), (616, 615)),
        ("geared", gear, (0, 0)),
        ("geared, wading", wades(gear), (0, 0)),
        ("wading", wades(plain), (0, 0)),
        ("gliding", glides, (0, 0)),
        (
            "geared, hit, heard 4 inputs late",
            late(hits(gear), 4),
            (0, 0),
        ),
        (
            "wading, hit, heard 4 inputs late",
            late(hits(wades(gear)), 4),
            (0, 0),
        ),
        (
            "gliding, hit, heard 4 inputs late",
            late(hits(glides), 4),
            (0, 0),
        ),
    ];
    // Per scenario and client, on every thread there is.
    let seeds: Vec<u64> = (1..=100).collect();
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    let counts: Vec<Vec<Vec<usize>>> = std::thread::scope(|scope| {
        let parts: Vec<_> = seeds
            .chunks(seeds.len().div_ceil(threads))
            .map(|part| {
                scope.spawn(move || {
                    let play = |client: Client, seed: u64| {
                        let scenario = json!({ "scenarios": [client.scenario(seed)] });
                        let corpus = Corpus::parse(&scenario.to_string()).unwrap();
                        let scenario = &corpus.scenarios[0];
                        corrections(scenario, &scenario.world().unwrap(), client)
                    };
                    let all = |seed: &u64| clients.map(|(_, client, _)| play(client, *seed));
                    part.iter().map(|s| all(s).to_vec()).collect::<Vec<_>>()
                })
            })
            .collect();
        let parts = parts.into_iter().map(|part| part.join().unwrap());
        parts.flatten().collect()
    });
    let mut more = Vec::new();
    for (i, (name, _, (most, before))) in clients.into_iter().enumerate() {
        let now: usize = counts.iter().map(|counts| counts[i].len()).sum();
        println!("{name}: {now} corrections, {before} before");
        if now > most {
            more.push(format!("{name}: {now} corrections, not {most}"));
        }
    }
    assert!(more.is_empty(), "{}", more.join("\n"));
}
