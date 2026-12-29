//! The packet-order model against the BDS 1.26.51 PvP race captures.
//!
//! `testdata/pvp-race-*.jsonl` are cut (`tools/bds-sweep/pvp_race_fixture.py`) from
//! `order_probe` captures (`tools/bds-sweep/pvp_race.py`, 2026-11-11): three scripted
//! players in one process against plain BDS, so the order of packets within a client
//! tick is the script's. The first line of each file holds every variant's outcome over
//! all its trials; the rest are the packets of one trial per variant.
//!
//! The tests replay the client packets through [`PlayerQueue`], one network pass per
//! client tick (a client tick's packets left within a millisecond of each other), and
//! compare what the model predicts with what BDS sent: when a hit resolved, and which
//! sprint, fall and facing state it used.

use std::collections::{BTreeMap, HashMap};

use jolyne::valentine::types::{
    EnumsItemUseOnActorInventoryTransactionActionType as OnActorAction,
    EnumsPlayerActionType as PlayerAction, ItemUseInventoryTransaction,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{
    AnimatePacket, EnumsPlayerAuthInputPacketPayloadInputData as Flag, InteractPacket,
    InventoryTransactionPacket, PlayerActionPacket,
};

use super::*;
use crate::server::game::inventory::capture::decode;

const QUEUE: &str = include_str!("testdata/pvp-race-queue.jsonl");
const SPRINT: &str = include_str!("testdata/pvp-race-sprint.jsonl");
const CRIT: &str = include_str!("testdata/pvp-race-crit.jsonl");
const MODEL_STRICT: &str = include_str!("testdata/pvp-race-model-strict.jsonl");

/// A client packet of a fixture trial.
pub(super) struct Sent {
    pub(super) rel: i64,
    pub(super) player: String,
    pub(super) packet: McpePacketData,
}

pub(super) struct Fixture {
    pub(super) header: serde_json::Value,
    /// Client packets by variant, in the order they were sent.
    pub(super) sent: BTreeMap<String, Vec<Sent>>,
    /// The sounds the bystander heard from the race tick on, by variant.
    pub(super) heard: BTreeMap<String, Vec<McpePacketData>>,
    /// The first client tick from the race on in which the bystander was told of a hit or
    /// of a hand, by variant.
    pub(super) first_seen: BTreeMap<String, i64>,
}

pub(super) fn fixture(text: &str) -> Fixture {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let mut sent: BTreeMap<String, Vec<Sent>> = BTreeMap::new();
    let mut heard: BTreeMap<String, Vec<McpePacketData>> = BTreeMap::new();
    let mut first_seen: BTreeMap<String, i64> = BTreeMap::new();
    for line in lines {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        if row["dir"] != "c2s" {
            let rel = row["rel"].as_i64().unwrap();
            let in_race = (0..=16).contains(&rel);
            if in_race
                && row["player"] == "C"
                && ["ActorEventPacket", "MobEquipmentPacket"]
                    .iter()
                    .any(|name| row["name"] == *name)
            {
                let variant = row["variant"].as_str().unwrap().to_owned();
                let first = first_seen.entry(variant).or_insert(rel);
                *first = rel.min(*first);
            }
            if in_race && row["player"] == "C" && row["name"] == "LevelSoundEventPacket" {
                heard
                    .entry(row["variant"].as_str().unwrap().to_owned())
                    .or_default()
                    .push(decode(row["hex"].as_str().unwrap()));
            }
            continue;
        }
        sent.entry(row["variant"].as_str().unwrap().to_owned())
            .or_default()
            .push(Sent {
                rel: row["rel"].as_i64().unwrap(),
                player: row["player"].as_str().unwrap().to_owned(),
                packet: decode(row["hex"].as_str().unwrap()),
            });
    }
    Fixture {
        header,
        sent,
        heard,
        first_seen,
    }
}

impl Fixture {
    /// A variant's outcomes with the number of trials that had each, without the trials
    /// BDS stalled in.
    fn outcomes(&self, variant: &str) -> Vec<(u64, Vec<&str>)> {
        self.header["outcomes"][variant]
            .as_array()
            .unwrap_or_else(|| panic!("no outcome for {variant}"))
            .iter()
            .map(|outcome| {
                let events: Vec<&str> = outcome["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|event| event.as_str().unwrap())
                    .collect();
                (outcome["count"].as_u64().unwrap(), events)
            })
            .filter(|(_, events)| !events.iter().any(|event| event.starts_with("STALLED")))
            .collect()
    }

    /// The result most of a variant's trials agree on. `reduce` turns a trial's events
    /// into what the caller compares, before the trials are counted: whole event lists
    /// also differ in what no test checks (in which of two ticks a sound arrived), so
    /// with three or four trials all of them can differ and the first is any trial's.
    pub(super) fn majority<K: Ord>(&self, variant: &str, reduce: impl Fn(&[&str]) -> K) -> K {
        let mut counts: BTreeMap<K, u64> = BTreeMap::new();
        for (count, events) in self.outcomes(variant) {
            *counts.entry(reduce(&events)).or_default() += count;
        }
        let most = counts
            .values()
            .copied()
            .max()
            .unwrap_or_else(|| panic!("every trial of {variant} stalled"));
        let mut results = counts.into_iter().filter(|(_, count)| *count == most);
        let (result, _) = results.next().unwrap();
        assert!(results.next().is_none(), "{variant}: BDS's trials tie");
        result
    }

    /// The client tick, relative to the race, at which the first hurt event reached the
    /// bystander in most trials; `None` when no hit landed.
    fn hurt_tick(&self, variant: &str) -> Option<i64> {
        self.majority(variant, |events| {
            events
                .iter()
                .find(|event| event.contains(" hurt B "))
                .map(|event| event.split_whitespace().next().unwrap().parse().unwrap())
        })
    }

    /// Whether B's first knockback was a sprint hit's in most trials: 0.6 horizontally, a
    /// plain one is 0.4 (BDS capture). `None` when BDS sent no knockback.
    fn sprint_knockback(&self, variant: &str) -> Option<bool> {
        self.majority(variant, |events| {
            let event = events.iter().find(|event| event.contains(" motion B "))?;
            let x: f64 = event[event.find('[')? + 1..]
                .split(',')
                .next()?
                .trim()
                .parse()
                .unwrap();
            Some(x > 0.5)
        })
    }

    /// Who died first within the race, by pair of players, over every trial of the pair's
    /// variants (pair captures: a variant is named after its two players).
    pub(super) fn pair_deaths(&self) -> BTreeMap<(char, char), BTreeMap<char, u64>> {
        let mut deaths: BTreeMap<(char, char), BTreeMap<char, u64>> = BTreeMap::new();
        for variant in self.header["outcomes"].as_object().unwrap().keys() {
            for (count, events) in self.outcomes(variant) {
                let first_death = events.iter().find_map(|event| {
                    let mut words = event.split_whitespace();
                    let tick: i64 = words.next()?.parse().ok()?;
                    (words.next()? == "death" && event.contains(" Death ") && tick <= 4)
                        .then(|| words.next()?.chars().next())
                        .flatten()
                });
                if let Some(player) = first_death {
                    *deaths
                        .entry(pair(variant))
                        .or_default()
                        .entry(player)
                        .or_default() += count;
                }
            }
        }
        deaths
    }
}

/// The two players of a pair capture's variant (`CB-batched`), in alphabetical order.
pub(super) fn pair(variant: &str) -> (char, char) {
    let mut players = variant.chars();
    let (one, other) = (players.next().unwrap(), players.next().unwrap());
    (one.min(other), one.max(other))
}

fn is_attack(packet: &McpePacketData) -> bool {
    matches!(
        packet,
        McpePacketData::InventoryTransactionPacket(transaction)
            if matches!(
                &transaction.transaction,
                Transaction::ItemUseOnActorInventoryTransaction(on_actor)
                    if on_actor.action_type == OnActorAction::Attack
            )
    )
}

/// One resolved attack: the network pass that resolved it and the inputs the attacker
/// had applied before it, oldest first.
struct Resolved {
    pass: i64,
    before: Vec<McpePacketData>,
}

/// Replays a variant's client packets: every attack `attacker` sent, as the model
/// resolves it.
fn resolve(sent: &[Sent], attacker: &str) -> Vec<Resolved> {
    let mut queue = PlayerQueue::default();
    let mut applied: Vec<McpePacketData> = Vec::new();
    let mut resolved = Vec::new();
    let mut passes: BTreeMap<i64, Vec<&Sent>> = BTreeMap::new();
    for packet in sent.iter().filter(|packet| packet.player == attacker) {
        passes.entry(packet.rel).or_default().push(packet);
    }
    for (pass, packets) in passes {
        for packet in packets {
            let _ = queue.arrive(timing(&packet.packet), &packet.packet);
        }
        while let Some(input) = queue.next_input() {
            for held in &input.held {
                if is_attack(held) {
                    resolved.push(Resolved {
                        pass,
                        before: applied.clone(),
                    });
                }
            }
            applied.push(input.input.clone());
        }
    }
    resolved
}

fn flags(input: &McpePacketData) -> &[Flag] {
    match input {
        McpePacketData::PlayerAuthInputPacket(input) => &input.input_data,
        _ => &[],
    }
}

fn yaw(input: &McpePacketData) -> f32 {
    match input {
        McpePacketData::PlayerAuthInputPacket(input) => input.player_rotation.y,
        _ => panic!("not an input"),
    }
}

/// Whether the inputs leave the player sprinting: the last start or stop wins.
fn sprinting(inputs: &[McpePacketData]) -> bool {
    inputs
        .iter()
        .rev()
        .find_map(|input| {
            let flags = flags(input);
            if flags.contains(&Flag::StopSprinting) {
                Some(false)
            } else if flags.contains(&Flag::StartSprinting) {
                Some(true)
            } else {
                None
            }
        })
        .unwrap_or(false)
}

#[test]
fn an_attack_resolves_with_its_players_next_input_like_bds() {
    let queue = fixture(QUEUE);
    let mut failures = Vec::new();
    for (variant, sent) in &queue.sent {
        let resolved = resolve(sent, "A");
        let Some(first) = resolved.first() else {
            failures.push(format!("{variant}: the model resolved no attack"));
            continue;
        };
        // A pass's flush reaches the client during the next client tick.
        let predicted = first.pass + 1;
        let bds = queue.hurt_tick(variant);
        if bds != Some(predicted) {
            failures.push(format!(
                "{variant}: BDS hurt at {bds:?}, model resolves at pass {} (+1 = {predicted})",
                first.pass
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_held_attack_uses_the_sprint_state_from_before_its_input_like_bds() {
    let sprint = fixture(SPRINT);
    let mut failures = Vec::new();
    let mut checked = 0;
    for (variant, sent) in &sprint.sent {
        if variant.contains("sneak") {
            continue;
        }
        let Some(first) = resolve(sent, "A").into_iter().next() else {
            failures.push(format!("{variant}: the model resolved no attack"));
            continue;
        };
        let Some(bds_sprint) = sprint.sprint_knockback(variant) else {
            failures.push(format!("{variant}: BDS sent no knockback"));
            continue;
        };
        if sprinting(&first.before) != bds_sprint {
            failures.push(format!(
                "{variant}: BDS sprint knockback {bds_sprint}, model state {}",
                sprinting(&first.before)
            ));
        }
        checked += 1;
    }
    assert!(checked >= 10, "only {checked} sprint variants");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn crits_depend_on_the_inputs_applied_before_the_attack_in_both_orders_like_bds() {
    let crit = fixture(CRIT);
    // Inputs A applied after its teleport and before the attack, per order, for the
    // steps at which BDS answered with a critical hit.
    let mut crit_counts: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut plain_counts: HashMap<&str, Vec<usize>> = HashMap::new();
    for (variant, sent) in &crit.sent {
        let order = if variant.starts_with("input-then-hit") {
            "input-then-hit"
        } else {
            "hit-then-input"
        };
        let first = resolve(sent, "A")
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{variant}: no attack resolved"));
        let teleport = sent
            .iter()
            .position(|packet| {
                packet.player == "A"
                    && matches!(packet.packet, McpePacketData::CommandRequestPacket(_))
            })
            .unwrap_or_else(|| panic!("{variant}: no teleport"));
        let inputs_before_teleport = sent[..teleport]
            .iter()
            .filter(|packet| {
                packet.player == "A"
                    && matches!(packet.packet, McpePacketData::PlayerAuthInputPacket(_))
            })
            .count();
        let since = first.before.len() - inputs_before_teleport;
        let critical = crit.majority(variant, |events| {
            events.iter().any(|event| event.contains(" crit "))
        });
        let counts = if critical {
            &mut crit_counts
        } else {
            &mut plain_counts
        };
        counts.entry(order).or_default().push(since);
    }
    for counts in [&mut crit_counts, &mut plain_counts] {
        for list in counts.values_mut() {
            list.sort_unstable();
        }
    }
    assert!(!crit_counts.is_empty(), "no critical hits in the capture");
    assert_eq!(
        crit_counts.get("input-then-hit"),
        crit_counts.get("hit-then-input"),
        "the same number of applied inputs should give a crit in both orders"
    );
}

#[test]
fn under_strict_interactions_a_held_attack_uses_the_facing_from_before_its_input_like_bds() {
    let strict = fixture(MODEL_STRICT);
    let mut checked = 0;
    for (variant, sent) in &strict.sent {
        if !variant.contains("face") {
            continue;
        }
        let first = resolve(sent, "A")
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{variant}: no attack resolved"));
        // Facing B is yaw -90 (east); facing away is 90.
        let facing_b = first.before.last().is_none_or(|input| yaw(input) < 0.0);
        let landed = strict.hurt_tick(variant).is_some();
        assert_eq!(
            landed, facing_b,
            "{variant}: BDS landed {landed}, model facing B {facing_b}"
        );
        checked += 1;
    }
    assert_eq!(checked, 4);
}

#[test]
fn held_actions_wait_for_the_next_input() {
    let mut queue = PlayerQueue::default();
    assert_eq!(
        queue.arrive(Timing::OnArrival, "chat"),
        Arrived::Apply("chat")
    );
    assert_eq!(
        queue.arrive(Timing::Unmeasured, "form"),
        Arrived::Apply("form")
    );
    for (timing, packet) in [
        (Timing::WithNextInput, "attack"),
        (Timing::WithNextInput, "switch"),
        (Timing::Input, "input 1"),
        (Timing::Input, "input 2"),
        (Timing::WithNextInput, "late attack"),
    ] {
        assert_eq!(queue.arrive(timing, packet), Arrived::Queued);
    }
    assert_eq!(queue.queued_inputs(), 2);
    assert_eq!(
        queue.next_input(),
        Some(QueuedInput {
            held: vec!["attack", "switch"],
            input: "input 1"
        })
    );
    assert_eq!(
        queue.next_input(),
        Some(QueuedInput {
            held: vec![],
            input: "input 2"
        })
    );
    assert_eq!(queue.next_input(), None);
    // The attack after the last input stays held for the next one.
    assert_eq!(queue.held(), ["late attack"]);
}

#[test]
fn a_client_that_sends_no_inputs_has_a_limited_number_of_actions_waiting() {
    assert_eq!(MAX_HELD_ACTIONS, 64);
    let mut queue = PlayerQueue::default();
    for action in 0..MAX_HELD_ACTIONS {
        assert_eq!(queue.arrive(Timing::WithNextInput, action), Arrived::Queued);
    }
    for action in MAX_HELD_ACTIONS..3 * MAX_HELD_ACTIONS {
        assert_eq!(
            queue.arrive(Timing::WithNextInput, action),
            Arrived::Dropped(action)
        );
    }
    // The oldest are the ones kept, and the input that takes them makes room again.
    assert_eq!(queue.arrive(Timing::Input, usize::MAX), Arrived::Queued);
    assert_eq!(queue.arrive(Timing::WithNextInput, 0), Arrived::Queued);
    let taken = queue.next_input().unwrap().held;
    assert!(taken.into_iter().eq(0..MAX_HELD_ACTIONS));
}

/// What a player does waits for its next input; commands, chat, swings and the opened
/// inventory do not (`pvp-race-queue`, `-model`, `-switch-attack`), nor do stack requests
/// (`switch-stack`).
#[test]
fn what_a_player_does_waits_and_the_rest_does_not() {
    let transaction = |transaction| {
        McpePacketData::InventoryTransactionPacket(InventoryTransactionPacket {
            transaction,
            ..Default::default()
        })
    };
    let on_actor = |action_type| {
        transaction(Transaction::ItemUseOnActorInventoryTransaction(
            ItemUseOnActorInventoryTransaction {
                action_type,
                ..Default::default()
            },
        ))
    };
    let item_use = |action_type| {
        transaction(Transaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                action_type,
                ..Default::default()
            },
        )))
    };
    let interact = |action| {
        McpePacketData::InteractPacket(InteractPacket {
            action,
            ..Default::default()
        })
    };
    let player_action = |action| {
        McpePacketData::PlayerActionPacket(PlayerActionPacket {
            action,
            ..Default::default()
        })
    };
    let animate = |action| {
        McpePacketData::AnimatePacket(AnimatePacket {
            action,
            ..Default::default()
        })
    };
    for (expected, packets) in [
        (
            Timing::OnArrival,
            vec![
                McpePacketData::CommandRequestPacket(Default::default()),
                McpePacketData::TextPacket(Default::default()),
                McpePacketData::ItemStackRequestPacket(Default::default()),
                animate(AnimateAction::Swing),
                interact(InteractAction::OpenInventory),
            ],
        ),
        (
            Timing::Input,
            vec![McpePacketData::PlayerAuthInputPacket(Default::default())],
        ),
        (
            Timing::WithNextInput,
            vec![
                on_actor(OnActorAction::Attack),
                on_actor(OnActorAction::Interact),
                item_use(UseAction::Use),
                item_use(UseAction::Place),
                item_use(UseAction::UseAsAttack),
                transaction(Transaction::ItemReleaseInventoryTransaction(
                    Default::default(),
                )),
                McpePacketData::MobEquipmentPacket(Default::default()),
                McpePacketData::BlockPickRequestPacket(Default::default()),
                player_action(PlayerAction::StartSneaking),
                player_action(PlayerAction::StartDestroyBlock),
            ],
        ),
        (
            Timing::Unmeasured,
            vec![
                interact(InteractAction::InteractUpdate),
                animate(AnimateAction::CriticalHit),
                player_action(PlayerAction::StartJump),
                player_action(PlayerAction::Respawn),
            ],
        ),
    ] {
        for packet in packets {
            assert_eq!(timing(&packet), expected, "{:?}", packet.packet_id());
        }
    }
}

const PAIRS: [&str; 4] = [
    include_str!("testdata/pvp-race-pairs-abc.jsonl"),
    include_str!("testdata/pvp-race-pairs-cba.jsonl"),
    include_str!("testdata/pvp-race-pairs-bca.jsonl"),
    include_str!("testdata/pvp-race-pairs-acb.jsonl"),
];

/// Every pair of three players at one health hit each other in one tick, in each
/// arrival order, separate and batched; the one whose attack resolves first survives.
/// Each pair is judged over all its variants (16 races per pair and join order), since
/// about one race in ten went the other way on BDS; the pass order must match at least
/// two of every three races.
#[test]
fn players_resolve_in_reverse_join_order_like_bds() {
    let mut checked = 0;
    for text in PAIRS {
        let pairs = fixture(text);
        let join = pairs.header["join_order"].as_str().unwrap().to_owned();
        let pass: Vec<char> = join.chars().rev().collect();
        for ((one, other), counts) in pairs.pair_deaths() {
            let first =
                if pass.iter().position(|p| *p == one) < pass.iter().position(|p| *p == other) {
                    one
                } else {
                    other
                };
            let second = if first == one { other } else { one };
            let lost = counts.get(&second).copied().unwrap_or(0);
            let won = counts.get(&first).copied().unwrap_or(0);
            assert!(
                lost >= 2 * won,
                "join {join}, pair {one}{other}: pass order {pass:?} resolves {first} first, but BDS killed {second} {lost} times and {first} {won} times"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 4 * 3);
}
