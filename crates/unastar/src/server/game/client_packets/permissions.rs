//! What a player may do beyond its game mode: its permission level and
//! abilities, and the packets that ask to change them.
//!
//! Members and operators are measured (`protocol/abilities`, `join`). The
//! other two levels follow the settings screen of the game:
//!
//! - a **visitor** looks around: it has none of the six member abilities;
//! - a **custom** player has the abilities an operator picked for it, by
//!   the low bits of `RequestPermissions`, read in the order of
//!   `UpdateAbilities`.
//!
//! The server refuses what an ability a player lacks would allow ([`may`]):
//! breaking blocks, using items on blocks and placing, doors and other
//! blocks that react to a use, containers and stations, and hurting players
//! or mobs by hand or with a projectile. Losing an ability also ends what the
//! player was doing with it ([`set_access`]). Whom BDS lets send these packets, how it answers a refused one
//! and what a visitor's `UpdateAbilities` holds are not measured.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    EnumsCommandPermissionLevel, EnumsPlayerPermissionLevel, EnumsRequestAbilityPacketPayloadType,
};
use jolyne::valentine::{McpePacket, RequestAbilityPacket, RequestPermissionsPacket};

use super::limits;
use crate::command::Operator;
use crate::command::exec::{PermissionLevel, give_level, same_account};
use crate::dimension::{self, ActorRef};
use crate::entity::components::{
    ContainerWindows, GameMode, Player, PlayerSession, PlayerState, RuntimeEntityId, ScreenKind,
};
use crate::entity::mob::leash;
use crate::entity::player_life::sleep::{WakeCause, wake};
use crate::entity::riding;
use crate::server::game::join::player_abilities;
use crate::world::rules::GameRules;

/// An ability, by its bit in `UpdateAbilities` and its number in
/// `RequestAbility`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Ability {
    Build = 0,
    Mine = 1,
    DoorsAndSwitches = 2,
    OpenContainers = 3,
    AttackPlayers = 4,
    AttackMobs = 5,
    OperatorCommands = 6,
    Teleport = 7,
    Flying = 9,
}

impl Ability {
    pub const fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// The abilities every member has: build, mine, doors and switches, open
/// containers, attack players, attack mobs.
pub const MEMBER_ABILITIES: u32 = 0x3F;
/// Operators add the operator-commands and teleport bits.
pub const OPERATOR_ABILITIES: u32 = Ability::OperatorCommands.bit() | Ability::Teleport.bit();
/// What a custom player can be given.
const GRANTABLE_ABILITIES: u32 = MEMBER_ABILITIES | OPERATOR_ABILITIES;

/// A player's permission level and the abilities it gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    pub level: EnumsPlayerPermissionLevel,
    pub abilities: u32,
}

impl Access {
    /// A custom player with `abilities`, of those that can be given.
    pub fn custom(abilities: u32) -> Self {
        Self {
            level: EnumsPlayerPermissionLevel::Custom,
            abilities: abilities & GRANTABLE_ABILITIES,
        }
    }

    pub fn has(self, ability: Ability) -> bool {
        self.abilities & ability.bit() != 0
    }

    /// The commands a player with this access may run.
    pub fn commands(self) -> EnumsCommandPermissionLevel {
        PermissionLevel::from_operator(self.has(Ability::OperatorCommands)).into()
    }
}

impl From<PermissionLevel> for Access {
    fn from(level: PermissionLevel) -> Self {
        Self {
            level: level.into(),
            abilities: match level {
                PermissionLevel::Visitor => 0,
                PermissionLevel::Member => MEMBER_ABILITIES,
                PermissionLevel::Operator => MEMBER_ABILITIES | OPERATOR_ABILITIES,
            },
        }
    }
}

/// A member, or an operator (`true`).
impl From<bool> for Access {
    fn from(operator: bool) -> Self {
        PermissionLevel::from_operator(operator).into()
    }
}

/// The access of a player that is neither a member nor an operator.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GivenAccess(pub Access);

/// The access `given` and the operator marker say a player has.
pub fn access(given: Option<&GivenAccess>, operator: bool) -> Access {
    given.map_or_else(|| Access::from(operator), |given| given.0)
}

/// `player`'s permission level and abilities.
pub fn access_of(world: &World, player: Entity) -> Access {
    access(
        world.get::<GivenAccess>(player),
        world.get::<Operator>(player).is_some(),
    )
}

/// Whether `player`'s permissions include `ability`. What its game mode
/// forbids is checked where it always was.
pub fn may(world: &World, player: Entity, ability: Ability) -> bool {
    access_of(world, player).has(ability)
}

/// Whether `attacker`, when it is a player, may do `target` harm: hurt it, push it,
/// unseat it, in whatever way. Itself it may; another player only with the `pvp`
/// game rule on.
pub fn may_hurt(world: &World, attacker: Entity, target: Entity) -> bool {
    let spared = attacker != target
        && world.get::<Player>(attacker).is_some()
        && world.get::<Player>(target).is_some()
        && !world
            .get_resource::<GameRules>()
            .is_none_or(|rules| rules.pvp);
    !spared && may_affect(world, attacker, target)
}

/// Whether `attacker`, when it is a player, may give `target` an effect that does it
/// no harm with what it threw. Itself it may.
pub fn may_affect(world: &World, attacker: Entity, target: Entity) -> bool {
    let ability = if world.get::<Player>(target).is_some() {
        Ability::AttackPlayers
    } else {
        Ability::AttackMobs
    };
    attacker == target || world.get::<Player>(attacker).is_none() || may(world, attacker, ability)
}

/// Gives `player` an access: the operator marker the commands look at and,
/// for a visitor or custom player, its own abilities. The caller tells the
/// clients.
///
/// What the player is doing with an ability it loses ends here, because only
/// its start is checked elsewhere: the window of a block closes, a break
/// stops, a sign's editor counts as closed, a sleeper gets up, a rider gets off
/// and the mobs it leads go free. An item in use needs no end: anyone may eat,
/// and what a drawn bow shoots is checked when it hits ([`may_hurt`]). Whatever
/// else is started once and then goes on belongs here too.
pub fn set_access(world: &mut World, player: Entity, access: Access) {
    let before = access_of(world, player);
    write_access(world, player, access);
    let lost = |ability| before.has(ability) && !access.has(ability);
    if lost(Ability::OpenContainers) {
        crate::server::game::inventory::close_block_window(world, player);
    }
    if lost(Ability::Mine) {
        crate::server::game::blocks::abandon_break(world, player);
    }
    // The editor of a command or structure block; what it still sends is
    // refused anyway.
    if lost(Ability::OperatorCommands)
        && let Some(windows) = world.get::<ContainerWindows>(player)
        && matches!(windows.screen(), ScreenKind::Editor(_))
    {
        crate::server::game::inventory::close_block_window(world, player);
    }
    // An editor opens by placing a sign or by using one.
    if lost(Ability::Build) || lost(Ability::DoorsAndSwitches) {
        crate::server::game::signs::stop_editing(world, player);
    }
    if lost(Ability::DoorsAndSwitches) {
        wake(world, player, WakeCause::Woken);
        riding::dismount(world, player, riding::Leave::Unseated);
        for mob in leash::held_by(world, player) {
            leash::release(world, mob, None);
        }
    }
}

fn write_access(world: &mut World, player: Entity, access: Access) {
    let mut player = world.entity_mut(player);
    if access.has(Ability::OperatorCommands) {
        player.insert(Operator);
    } else {
        player.remove::<Operator>();
    }
    if matches!(
        access.level,
        EnumsPlayerPermissionLevel::Member | EnumsPlayerPermissionLevel::Operator
    ) {
        player.remove::<GivenAccess>();
    } else {
        player.insert(GivenAccess(access));
    }
}

/// Sends `of`'s abilities to `to`.
fn show_abilities(world: &World, to: Entity, of: ActorRef) {
    let abilities = of
        .world(world)
        .and_then(|world| player_abilities(world, of.entity()));
    if let (Some(session), Some(abilities)) = (world.get::<PlayerSession>(to), abilities) {
        let _ = session.send(McpePacket::from(abilities));
    }
}

/// Sends `player`'s abilities to every player, as BDS does after `/op`.
pub fn announce_abilities(world: &World, player: Entity) {
    if let Some(abilities) = player_abilities(world, player) {
        dimension::broadcast(world, &McpePacket::from(abilities));
    }
}

/// The online player with the unique id `id` (players use one id as unique
/// and runtime id).
fn player_with_id(world: &World, id: i64) -> Option<ActorRef> {
    dimension::worlds(world).find_map(|world| {
        let mut players = world.try_query_filtered::<(Entity, &RuntimeEntityId), With<Player>>()?;
        players
            .iter(world)
            .find(|(_, runtime_id)| runtime_id.0 == id)
            .map(|(player, _)| ActorRef::of(world, player))
    })
}

/// The access a `RequestPermissions` asks for, by the numbers of the
/// player's permission level on the wire, and the level it is kept as.
///
/// Only the three named levels can be kept. A custom player is a member when
/// it comes back, or a visitor when it lacked a member ability: never more
/// than it was given.
fn requested(request: &RequestPermissionsPacket) -> Option<(Access, PermissionLevel)> {
    let level = match request.player_permission_level {
        0 => PermissionLevel::Visitor,
        1 => PermissionLevel::Member,
        2 => PermissionLevel::Operator,
        3 => {
            let access = Access::custom(u32::from(request.custom_permission_flags));
            let kept = if access.abilities & MEMBER_ABILITIES == MEMBER_ABILITIES {
                PermissionLevel::Member
            } else {
                PermissionLevel::Visitor
            };
            return Some((access, kept));
        }
        _ => return None,
    };
    Some((level.into(), level))
}

/// An operator gives another player a permission level in the player list of
/// the pause screen: visitor, member, or custom without operator abilities.
/// No packet makes an operator, because the command that does (`/op`) is the
/// console's (decision 0112).
///
/// Refused for everyone else, a custom player that may run operator commands
/// included, for a player's own level in any of its sessions, and for a level
/// or player that does not exist; the sender is then shown the abilities the
/// target still has.
///
/// Visitor, member and operator are kept like `/permission set` keeps them;
/// custom abilities last until the player leaves ([`requested`]).
pub fn permissions_requested(
    world: &mut World,
    sender: Entity,
    request: &RequestPermissionsPacket,
) {
    if !limits::take(world, sender, 0) {
        return;
    }
    let Some(target) = player_with_id(world, request.target_player_ids_raw_id) else {
        return;
    };
    let operator = access_of(world, sender).level == EnumsPlayerPermissionLevel::Operator;
    let own = same_account(world, ActorRef::of(world, sender), target);
    let Some((access, kept)) = requested(request)
        .filter(|(access, _)| operator && !own && access.abilities & OPERATOR_ABILITIES == 0)
    else {
        tracing::debug!(?sender, ?target, "Refused a RequestPermissions");
        show_abilities(world, sender, target);
        return;
    };
    target.within(world, |world, target| {
        give_level(world, target, kept);
        set_access(world, target, access);
        announce_abilities(world, target);
    });
}

/// A client asks for an ability. Only flying is a player's to switch, in a
/// game mode that flies (a spectator always does); any other request is
/// answered with the abilities the player has.
pub fn ability_requested(world: &mut World, player: Entity, request: &RequestAbilityPacket) {
    if !limits::take(world, player, 0) {
        return;
    }
    let flying = (request.ability == Ability::Flying as i32
        && request.value_type == EnumsRequestAbilityPacketPayloadType::Bool)
        .then_some(request.bool);
    let mode = world.get::<GameMode>(player).copied().unwrap_or_default();
    let allowed = match mode {
        GameMode::Creative => flying,
        GameMode::Spectator => flying.filter(|flying| *flying),
        GameMode::Survival | GameMode::Adventure => None,
    };
    match (allowed, world.get_mut::<PlayerState>(player)) {
        (Some(flying), Some(mut state)) => state.flying = flying,
        _ => show_abilities(world, player, ActorRef::of(world, player)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_pvp_a_player_harms_mobs_and_itself_alone() {
        let mut world = World::new();
        let [one, other] = [0; 2].map(|_| world.spawn(Player).id());
        let mob = world.spawn_empty().id();
        for pvp in [true, false] {
            let rules = GameRules {
                pvp,
                ..GameRules::default()
            };
            world.insert_resource(rules);
            assert_eq!(may_hurt(&world, one, other), pvp);
            assert!(may_affect(&world, one, other), "a potion that heals");
            assert!(may_hurt(&world, one, one) && may_hurt(&world, one, mob));
            assert!(may_hurt(&world, mob, one));
        }
    }
}
