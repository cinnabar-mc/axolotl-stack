//! `/ride`, on the riding engine (`entity::riding`).
//!
//! Measured on BDS 1.26.51 (`testdata/bds-command-probe.json`): a rider the
//! mount does not take answers `startRiding.failure [riders]`; stopping
//! someone who does not ride, and evicting nobody, answer nothing at all; and
//! `summon_ride horse` answers `summonRide.notRideable` though a horse can be
//! ridden, because it only becomes rideable with the component groups of its
//! spawn event (`docs/quirks/bds.md`). The other messages are the game's own
//! texts for the case they name; their order when several apply is ours.

use super::summon::refused;
use crate::command::prelude::*;
use crate::command::selector::normalize_type;
use crate::entity::components::Rotation;
use crate::entity::geometry::feet_position;
use crate::entity::mob::components::RideableConfig;
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::{ActorReference, MobKind, SpawnCause, spawn_mob_as};
use crate::entity::riding::{self, Boarding, Leave, Refusal};

arg_enum! {
    /// Who moves when a ride starts.
    pub enum TeleportRules in "TeleportRules" {
        Rider = "teleport_rider",
        Ride = "teleport_ride",
    }
}

arg_enum! {
    /// What to do with more riders than seats.
    pub enum FillType in "FillType" {
        UntilFull = "until_full",
        IfGroupFits = "if_group_fits",
    }
}

arg_enum! {
    /// What `summon_ride` does for someone who rides already.
    pub enum RideRules in "RideRules" {
        NoRideChange = "no_ride_change",
        Reassign = "reassign_rides",
        Skip = "skip_riders",
    }
}

overloads! {
    pub enum RideArgs for "ride" {
        0 => Start {
            riders: Target,
            mode: EnumValue,
            ride: Target,
            teleport: Option<TeleportRules> = "teleportRules",
            fill: Option<FillType> = "howToFill",
        },
        1 => Stop { riders: Target, mode: EnumValue },
        2 => Evict { rides: Target, mode: EnumValue },
        3 => SummonRider {
            rides: Target,
            mode: EnumValue,
            entity_type: EnumValue = "entityType",
            event: Option<Text> = "spawnEvent",
            name: Option<Text> = "nameTag",
        },
        4 => SummonRide {
            riders: Target,
            mode: EnumValue,
            entity_type: EnumValue = "entityType",
            rules: Option<RideRules> = "rideRules",
            event: Option<Text> = "spawnEvent",
            name: Option<Text> = "nameTag",
        },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: RideArgs) -> CommandResult {
    match args {
        RideArgs::Start {
            riders,
            ride,
            teleport,
            fill,
            ..
        } => {
            let riders = ctx.entities(Some(&riders))?;
            let rides = ctx.entities(Some(&ride))?;
            let [ride] = rides[..] else {
                return failure!("commands.ride.startRiding.tooManyRides");
            };
            start(
                ctx,
                &riders,
                ride,
                teleport.unwrap_or(TeleportRules::Rider),
                fill.unwrap_or(FillType::UntilFull),
            )
        }
        RideArgs::Stop { riders, .. } => {
            let mut stopped = ctx.entities(Some(&riders))?;
            stopped.retain(|&rider| {
                let off = ctx.at(rider, |world, rider| {
                    riding::dismount(world, rider, Leave::Unseated)
                });
                off == Some(true)
            });
            Ok(listed(ctx, "commands.ride.stopRiding.success", &stopped))
        }
        RideArgs::Evict { rides, .. } => {
            let mut emptied = ctx.entities(Some(&rides))?;
            emptied.retain(|&ride| ctx.at(ride, riding::let_off) == Some(true));
            Ok(listed(ctx, "commands.ride.evictRiders.success", &emptied))
        }
        RideArgs::SummonRider {
            rides,
            entity_type,
            event,
            name,
            ..
        } => {
            let rides = ctx.entities(Some(&rides))?;
            summon_riders(ctx, &rides, &reference(&entity_type, event), name)
        }
        RideArgs::SummonRide {
            riders,
            entity_type,
            rules,
            event,
            name,
            ..
        } => {
            let riders = ctx.entities(Some(&riders))?;
            summon_rides(
                ctx,
                &riders,
                &reference(&entity_type, event),
                rules.unwrap_or(RideRules::Reassign),
                name,
            )
        }
    }
}

fn reference(entity_type: &str, event: Option<Text>) -> ActorReference {
    ActorReference {
        identifier: normalize_type(entity_type).into(),
        event: event.map(|event| std::sync::Arc::from(&*event)),
    }
}

/// `key [names]` counting `actors`, or no answer for none.
fn listed(ctx: &CommandContext<'_>, key: &str, actors: &[ActorRef]) -> CommandOutput {
    let mut output = CommandOutput::default();
    list(ctx, &mut output, key, actors);
    output
}

fn list(ctx: &CommandContext<'_>, output: &mut CommandOutput, key: &str, actors: &[ActorRef]) {
    if !actors.is_empty() {
        output.add_message(key, vec![ctx.names(actors)]);
        output.success_count += actors.len() as u32;
    }
}

fn list_failed(
    ctx: &CommandContext<'_>,
    output: &mut CommandOutput,
    key: &str,
    actors: &[ActorRef],
) {
    if !actors.is_empty() {
        output.add_failure(key, vec![ctx.names(actors)]);
    }
}

/// A failure when something was refused and nothing succeeded.
fn answer(output: CommandOutput) -> CommandResult {
    if output.is_success() || output.messages.is_empty() {
        Ok(output)
    } else {
        Err(output)
    }
}

fn start(
    ctx: &mut CommandContext<'_>,
    riders: &[ActorRef],
    ride: ActorRef,
    teleport: TeleportRules,
    fill: FillType,
) -> CommandResult {
    if teleport == TeleportRules::Ride && riders.len() > 1 {
        return failure!("commands.ride.startRiding.tooManyRiders");
    }
    let Some(seats) = ctx
        .get::<RideableConfig>(ride)
        .map(|config| config.seat_count)
    else {
        return failure!("commands.ride.startRiding.notRideable");
    };
    let ridden = ctx.at(ride, |world, ride| riding::riders_of(world, ride).len());
    let free = seats.saturating_sub(ridden.unwrap_or(0));
    if free == 0 {
        return failure!("commands.ride.startRiding.rideFull");
    }
    if fill == FillType::IfGroupFits && riders.len() > free {
        return failure!("commands.ride.startRiding.groupDoesntFit");
    }
    let (mut seated, mut refused, mut left) = (Vec::new(), Vec::new(), false);
    for &rider in riders {
        let mounted = ctx.at(ride, |world, ride| {
            // Nobody mounts across dimensions.
            let rider = rider.entity_in(world)?;
            if teleport == TeleportRules::Ride
                && riding::can_ride(world, rider, ride).is_ok()
                && let Some(feet) = feet_position(world, rider)
            {
                let turn = world.get::<Rotation>(rider).copied().unwrap_or_default();
                super::move_entity(world, ride, feet, turn.yaw, 0.0);
            }
            Some(riding::mount(world, rider, ride, Boarding::Placed))
        });
        match mounted.flatten() {
            Some(Ok(())) => seated.push(rider),
            Some(Err(Refusal::Full)) => left = true,
            Some(Err(_)) | None => refused.push(rider),
        }
    }
    let mut output = listed(ctx, "commands.ride.startRiding.success", &seated);
    list_failed(
        ctx,
        &mut output,
        "commands.ride.startRiding.failure",
        &refused,
    );
    if left {
        output.add_failure("commands.ride.startRiding.rideFullRidersLeft", vec![]);
    }
    answer(output)
}

/// Spawn `reference` at `at`'s feet, facing its way.
fn summon(
    world: &mut World,
    at: Entity,
    reference: &ActorReference,
    name: Option<&Text>,
) -> Result<Entity, CommandOutput> {
    let feet = feet_position(world, at).ok_or_else(CommandOutput::no_targets)?;
    let yaw = world.get::<Rotation>(at).map_or(0.0, |turn| turn.yaw);
    let mob = spawn_mob_as(world, reference, feet, yaw, SpawnCause::Spawned).map_err(refused)?;
    if let Some(name) = name {
        name_mob(world, mob, name, None);
        crate::entity::definition::apply_pending_definitions(world);
    }
    Ok(mob)
}

/// Which list of the answer an actor goes on.
enum Outcome {
    Done,
    Skipped,
    Full,
    NotRideable,
    Failed,
}

fn summon_riders(
    ctx: &mut CommandContext<'_>,
    rides: &[ActorRef],
    reference: &ActorReference,
    name: Option<Text>,
) -> CommandResult {
    let (mut done, mut full, mut not_rideable, mut failed) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for &ride in rides {
        let outcome = ctx.at(ride, |world, ride| -> Result<Outcome, CommandOutput> {
            let Some(config) = world.get::<RideableConfig>(ride) else {
                return Ok(Outcome::NotRideable);
            };
            if riding::riders_of(world, ride).len() >= config.seat_count {
                return Ok(Outcome::Full);
            }
            let rider = summon(world, ride, reference, name.as_ref())?;
            Ok(match riding::mount(world, rider, ride, Boarding::Placed) {
                Ok(()) => Outcome::Done,
                Err(_) => Outcome::Failed,
            })
        });
        match outcome.transpose()? {
            Some(Outcome::Done) => done.push(ride),
            Some(Outcome::Full) => full.push(ride),
            Some(Outcome::NotRideable) => not_rideable.push(ride),
            // BDS names the ride; what was summoned stays beside it.
            Some(Outcome::Failed) => failed.push(ride),
            Some(Outcome::Skipped) | None => {}
        }
    }
    let mut output = listed(ctx, "commands.ride.summonRider.success", &done);
    for (key, actors) in [
        ("commands.ride.summonRider.fullRides", &full),
        (
            "commands.ride.summonRider.ridesWithNoRideableComp",
            &not_rideable,
        ),
        ("commands.ride.summonRider.failed", &failed),
    ] {
        list_failed(ctx, &mut output, key, actors);
    }
    answer(output)
}

fn summon_rides(
    ctx: &mut CommandContext<'_>,
    riders: &[ActorRef],
    reference: &ActorReference,
    rules: RideRules,
    name: Option<Text>,
) -> CommandResult {
    let (mut done, mut skipped, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for &rider in riders {
        let outcome = ctx.at(rider, |world, rider| -> Result<Outcome, CommandOutput> {
            let rides_already = riding::mount_of(world, rider).is_some();
            // BDS summons no ride for one that keeps its own (`open-rows`).
            if rides_already && rules != RideRules::Reassign {
                return Ok(Outcome::Skipped);
            }
            let ride = summon(world, rider, reference, name.as_ref())?;
            // As BDS does, before the groups of the spawn event count.
            let rideable = world
                .get::<MobKind>(ride)
                .is_some_and(|kind| kind.0.source.components.contains_key("minecraft:rideable"));
            if !rideable {
                return failure!("commands.ride.summonRide.notRideable");
            }
            Ok(match riding::mount(world, rider, ride, Boarding::Placed) {
                Ok(()) => Outcome::Done,
                Err(_) => Outcome::Failed,
            })
        });
        match outcome.transpose()? {
            Some(Outcome::Done) => done.push(rider),
            Some(Outcome::Skipped) => skipped.push(rider),
            Some(Outcome::Failed) => failed.push(rider),
            Some(Outcome::Full | Outcome::NotRideable) | None => {}
        }
    }
    let mut output = listed(ctx, "commands.ride.summonRide.success", &done);
    for (key, actors) in [
        ("commands.ride.summonRide.skipped", &skipped),
        ("commands.ride.summonRide.failed", &failed),
    ] {
        list_failed(ctx, &mut output, key, actors);
    }
    answer(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::evidence::console_records;
    use crate::command::exec::probe::{Probe, captured_console, captured_player};
    use crate::command::exec::test_support::Harness;
    use crate::command::{CommandMessage, CommandSource, execute};
    use crate::entity::definition::apply_pending_definitions;
    use crate::entity::mob::events::fire_event;
    use crate::entity::riding::{mount_of, riders_of};

    fn spawn(world: &mut World, reference: &str, feet: DVec3) -> Entity {
        spawn_mob_as(
            world,
            &reference.parse().unwrap(),
            feet,
            0.0,
            SpawnCause::Spawned,
        )
        .unwrap()
    }

    fn pig(world: &mut World, feet: DVec3) -> Entity {
        spawn(world, "minecraft:pig<minecraft:spawn_adult>", feet)
    }

    fn saddle(world: &mut World, pig: Entity) {
        let kind = &world.get::<MobKind>(pig).unwrap().0;
        let event = kind.events.event("minecraft:on_saddled").unwrap();
        fire_event(world, pig, &event, None).unwrap();
        apply_pending_definitions(world);
    }

    fn said(key: &str, params: &[&str], success: bool) -> CommandMessage {
        CommandMessage {
            key: format!("commands.ride.{key}"),
            params: params.iter().map(ToString::to_string).collect(),
            success,
        }
    }

    #[test]
    fn ride_answers_like_bds() {
        let mut probe = Probe::new();
        let console = "ride @e[type=cow] stop_riding";
        let output = execute(probe.h.world(), CommandSource::server(), console);
        assert_eq!(console_records(&output), captured_console(console));

        let player = probe.player();
        let unsaddled = pig(probe.h.world(), DVec3::new(2.5, -60.0, 2.5));
        for command in [
            "/ride @s start_riding @e[type=pig,c=1]",
            "/ride @s stop_riding",
            "/ride @e[type=pig,c=1] evict_riders",
        ] {
            let output = probe.h.run(player, command);
            assert_eq!(output.messages, captured_player(command), "{command}");
            assert_eq!(output.success_count, 0, "{command}");
        }
        assert!(riders_of(probe.h.world(), unsaddled).is_empty());
        let command = "/ride @s summon_ride horse";
        let output = probe.h.run(player, command);
        assert_eq!(output.messages, captured_player(command));
        assert_eq!(output.success_count, 0);
    }

    /// The riding of the `open-rows` session, line by line, with BDS's answers.
    #[test]
    fn riding_by_command_answers_like_bds() {
        let mut h = Harness::new();
        let op = h.player("BDSExtractor", true);
        let at = DVec3::new(6.5, 64.0, 6.5);
        let pig = pig(h.world(), at);
        let cart = spawn(h.world(), "minecraft:minecart", at + DVec3::X * 2.0);
        // There it got in by itself.
        riding::mount(h.world(), pig, cart, Boarding::Placed).unwrap();
        let mut boats_seen = Vec::new();
        for (line, answer) in [
            (
                "start_riding @e[type=pig,c=1] teleport_rider",
                Some(said("startRiding.failure", &["BDSExtractor"], false)),
            ),
            ("stop_riding", None),
            (
                "start_riding @e[type=minecart,c=1] teleport_ride",
                Some(said("startRiding.rideFull", &[], false)),
            ),
            ("evict_riders", None),
            (
                "summon_ride minecart skip_riders",
                Some(said("summonRide.success", &["BDSExtractor"], true)),
            ),
            (
                "summon_ride boat no_ride_change",
                Some(said("summonRide.skipped", &["BDSExtractor"], false)),
            ),
            (
                "summon_ride boat reassign_rides",
                Some(said("summonRide.success", &["BDSExtractor"], true)),
            ),
            (
                "stop_riding",
                Some(said("stopRiding.success", &["BDSExtractor"], true)),
            ),
        ] {
            let output = h.run(op, &format!("/ride @s {line}"));
            assert_eq!(output.messages, Vec::from_iter(answer), "{line}");
            let world = h.world();
            let mut mobs = world.query::<&MobKind>();
            let boats = mobs
                .iter(world)
                .filter(|kind| &*kind.0.identifier == "minecraft:boat");
            boats_seen.push(boats.count());
        }
        // None is summoned for a rider that keeps its ride.
        assert_eq!(boats_seen, [0, 0, 0, 0, 0, 0, 1, 1]);
        let failed = h.run(op, "/ride @e[type=pig,c=1] summon_rider chicken");
        assert_eq!(
            failed.messages,
            [said("summonRider.failed", &["Pig"], false)]
        );
        assert!(riders_of(h.world(), pig).is_empty());
    }

    #[test]
    fn a_ride_starts_stops_and_moves_whom_it_is_told_to() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let bob = h.player_at("Bob", false, DVec3::new(9.5, 64.0, 9.5));
        let at = DVec3::new(6.5, 64.0, 6.5);
        let ride = pig(h.world(), at);
        saddle(h.world(), ride);

        let started = h.run(
            op,
            "/ride @a start_riding @e[type=pig] teleport_rider if_group_fits",
        );
        assert_eq!(
            started.messages,
            [said("startRiding.groupDoesntFit", &[], false)]
        );
        let started = h.run(op, "/ride Bob start_riding @e[type=pig] teleport_ride");
        assert_eq!(
            started.messages,
            [said("startRiding.success", &["Bob"], true)]
        );
        assert_eq!(started.success_count, 1);
        assert_eq!(mount_of(h.world(), bob), Some(ride));
        let feet = h.world().get::<crate::entity::components::Position>(ride);
        assert_eq!(feet.unwrap().0, DVec3::new(9.5, 64.0, 9.5));
        let full = h.run(op, "/ride @s start_riding @e[type=pig]");
        assert_eq!(full.messages, [said("startRiding.rideFull", &[], false)]);

        let evicted = h.run(op, "/ride @e[type=pig] evict_riders");
        assert_eq!(
            evicted.messages,
            [said("evictRiders.success", &["Pig"], true)]
        );
        assert_eq!(mount_of(h.world(), bob), None);
        assert!(h.run(op, "/ride @s start_riding @e[type=pig]").is_success());
        let stopped = h.run(op, "/ride @a stop_riding");
        assert_eq!(
            stopped.messages,
            [said("stopRiding.success", &["Op"], true)]
        );
        assert_eq!(mount_of(h.world(), op), None);

        pig(h.world(), at);
        let two = h.run(op, "/ride @s start_riding @e[type=pig]");
        assert_eq!(two.messages, [said("startRiding.tooManyRides", &[], false)]);
        let bobs = h.run(op, "/ride @s start_riding Bob");
        assert_eq!(bobs.messages, [said("startRiding.notRideable", &[], false)]);
    }

    #[test]
    fn riders_and_rides_are_summoned() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        let ride = spawn(
            h.world(),
            "minecraft:zombie<minecraft:as_adult>",
            DVec3::new(6.5, 64.0, 6.5),
        );
        let summon = "/ride @e[type=zombie,c=1] summon_rider zombie minecraft:as_baby Tiny";
        let summoned = h.run(op, summon);
        assert_eq!(
            summoned.messages,
            [said("summonRider.success", &["Zombie"], true)]
        );
        let rider = riders_of(h.world(), ride)[0];
        assert_eq!(
            crate::command::context::entity_name(h.world(), rider),
            "Tiny"
        );
        // The nearest zombie is the full one or its rider, which has no seat.
        let refused = h.run(
            op,
            "/ride @e[type=zombie] summon_rider zombie minecraft:as_baby",
        );
        assert_eq!(refused.success_count, 0);
        assert_eq!(refused.messages.len(), 2);

        // A spider can be ridden, but not by a player.
        let failed = h.run(op, "/ride @s summon_ride spider");
        assert_eq!(failed.messages, [said("summonRide.failed", &["Op"], false)]);
        let riding = h.run(op, "/ride @e[name=Tiny] summon_ride spider skip_riders");
        assert_eq!(
            riding.messages,
            [said("summonRide.skipped", &["Tiny"], false)]
        );
        let moved = h.run(op, "/ride @e[name=Tiny] summon_ride spider reassign_rides");
        assert_eq!(
            moved.messages,
            [said("summonRide.success", &["Tiny"], true)]
        );
        assert!(riders_of(h.world(), ride).is_empty());
    }
}
