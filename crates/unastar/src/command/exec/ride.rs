//! `/ride`, on the riding engine (`entity::riding`).
//!
//! Measured on BDS 1.26.51 (`testdata/bds-command-probe.json`): a rider the
//! mount does not take answers `startRiding.failure [riders]`; stopping
//! someone who does not ride, and evicting nobody, answer nothing at all; and
//! `summon_ride horse` answers `summonRide.notRideable` though a horse can be
//! ridden, because it only becomes rideable with the component groups of its
//! spawn event (`docs/quirks/bds.md`). The other messages are the game's own
//! texts for the case they name; their order when several apply is ours.

use super::summon::{name_mob, refused};
use crate::command::prelude::*;
use crate::command::selector::normalize_type;
use crate::entity::components::Rotation;
use crate::entity::mob::components::RideableConfig;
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
            stopped.retain(|rider| riding::dismount(ctx.world, *rider, Leave::Unseated));
            Ok(listed(ctx, "commands.ride.stopRiding.success", &stopped))
        }
        RideArgs::Evict { rides, .. } => {
            let mut emptied = ctx.entities(Some(&rides))?;
            emptied.retain(|ride| {
                let riders = riding::riders_of(ctx.world, *ride).to_vec();
                for rider in &riders {
                    riding::dismount(ctx.world, *rider, Leave::Unseated);
                }
                !riders.is_empty()
            });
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

/// `key [names]` counting `entities`, or no answer for none.
fn listed(ctx: &CommandContext<'_>, key: &str, entities: &[Entity]) -> CommandOutput {
    let mut output = CommandOutput::default();
    list(ctx, &mut output, key, entities);
    output
}

fn list(ctx: &CommandContext<'_>, output: &mut CommandOutput, key: &str, entities: &[Entity]) {
    if !entities.is_empty() {
        output.add_message(key, vec![ctx.names(entities)]);
        output.success_count += entities.len() as u32;
    }
}

fn list_failed(
    ctx: &CommandContext<'_>,
    output: &mut CommandOutput,
    key: &str,
    entities: &[Entity],
) {
    if !entities.is_empty() {
        output.add_failure(key, vec![ctx.names(entities)]);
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
    riders: &[Entity],
    ride: Entity,
    teleport: TeleportRules,
    fill: FillType,
) -> CommandResult {
    if teleport == TeleportRules::Ride && riders.len() > 1 {
        return failure!("commands.ride.startRiding.tooManyRiders");
    }
    let Some(seats) = ctx
        .world
        .get::<RideableConfig>(ride)
        .map(|config| config.seat_count)
    else {
        return failure!("commands.ride.startRiding.notRideable");
    };
    let free = seats.saturating_sub(riding::riders_of(ctx.world, ride).len());
    if free == 0 {
        return failure!("commands.ride.startRiding.rideFull");
    }
    if fill == FillType::IfGroupFits && riders.len() > free {
        return failure!("commands.ride.startRiding.groupDoesntFit");
    }
    let (mut seated, mut refused, mut left) = (Vec::new(), Vec::new(), false);
    for &rider in riders {
        if teleport == TeleportRules::Ride
            && riding::can_ride(ctx.world, rider, ride).is_ok()
            && let Some(feet) = ctx.feet(rider)
        {
            let turn = ctx
                .world
                .get::<Rotation>(rider)
                .copied()
                .unwrap_or_default();
            super::move_entity(ctx.world, ride, feet, turn.yaw, 0.0);
        }
        match riding::mount(ctx.world, rider, ride, Boarding::Placed) {
            Ok(()) => seated.push(rider),
            Err(Refusal::Full) => left = true,
            Err(_) => refused.push(rider),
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
    ctx: &mut CommandContext<'_>,
    at: Entity,
    reference: &ActorReference,
    name: Option<&Text>,
) -> Result<Entity, CommandOutput> {
    let feet = ctx.feet(at).unwrap_or(ctx.source.position);
    let yaw = ctx.world.get::<Rotation>(at).map_or(0.0, |turn| turn.yaw);
    let mob =
        spawn_mob_as(ctx.world, reference, feet, yaw, SpawnCause::Spawned).map_err(refused)?;
    if let Some(name) = name {
        name_mob(ctx.world, mob, name);
    }
    Ok(mob)
}

fn summon_riders(
    ctx: &mut CommandContext<'_>,
    rides: &[Entity],
    reference: &ActorReference,
    name: Option<Text>,
) -> CommandResult {
    let (mut done, mut full, mut not_rideable, mut failed) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for &ride in rides {
        let Some(config) = ctx.world.get::<RideableConfig>(ride) else {
            not_rideable.push(ride);
            continue;
        };
        if riding::riders_of(ctx.world, ride).len() >= config.seat_count {
            full.push(ride);
            continue;
        }
        let rider = summon(ctx, ride, reference, name.as_ref())?;
        match riding::mount(ctx.world, rider, ride, Boarding::Placed) {
            Ok(()) => done.push(ride),
            Err(_) => failed.push(rider),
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
    riders: &[Entity],
    reference: &ActorReference,
    rules: RideRules,
    name: Option<Text>,
) -> CommandResult {
    let (mut done, mut skipped, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for &rider in riders {
        let rides_already = riding::mount_of(ctx.world, rider).is_some();
        if rides_already && rules == RideRules::Skip {
            skipped.push(rider);
            continue;
        }
        let ride = summon(ctx, rider, reference, name.as_ref())?;
        // As BDS does, before the groups of the spawn event count.
        let rideable = ctx
            .world
            .get::<MobKind>(ride)
            .is_some_and(|kind| kind.0.source.components.contains_key("minecraft:rideable"));
        if !rideable {
            return failure!("commands.ride.summonRide.notRideable");
        }
        if rides_already && rules == RideRules::NoRideChange {
            continue;
        }
        match riding::mount(ctx.world, rider, ride, Boarding::Placed) {
            Ok(()) => done.push(rider),
            Err(_) => failed.push(rider),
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
        // The probe summoned a horse, which cannot spawn yet; a pig is not
        // rideable before its spawn event either.
        let output = probe.h.run(player, "/ride @s summon_ride pig");
        assert_eq!(
            output.messages,
            captured_player("/ride @s summon_ride horse")
        );
        assert_eq!(output.success_count, 0);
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
