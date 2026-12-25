//! What a player changes from afar asks what placing or breaking there asks
//! (`nature::zones::may_change_afar`): its abilities, its game mode and the deny
//! block below, for every cell. One table of players against every path.

use unastar_data::actor_identifiers::ActorType;
use unastar_rules::ids::Enchantment;

use super::*;
use crate::command::exec::PermissionLevel;
use crate::entity::components::{ActiveEffect, EffectType, Rotation};
use crate::entity::effects;
use crate::entity::player_life::kill_player;
use crate::entity::projectile::enchanted::ArrowEnchants;
use crate::entity::projectile::{LaunchSpec, ProjectilePotion, launch_with};
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;
use crate::registry::block::{BlockId, StateValue};
use crate::server::game::blocks::set_block;
use crate::server::game::client_packets::permissions::set_access;
use crate::server::game::nature::zones::Doer;
use crate::world::weather::lightning;

/// Who tries, and whether it may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Member,
    Visitor,
    Adventurer,
    /// A member, above deny blocks.
    Denied,
}

const EVERYONE: [Who; 4] = [Who::Member, Who::Visitor, Who::Adventurer, Who::Denied];

impl Harness {
    /// A server with `who` in it.
    fn with(who: Who) -> Self {
        let mut h = harness(Difficulty::Normal);
        let player = h.player;
        let level = if who == Who::Visitor {
            PermissionLevel::Visitor
        } else {
            PermissionLevel::Member
        };
        set_access(h.world(), player, level.into());
        h.set_mode(if who == Who::Adventurer {
            GameMode::Adventure
        } else {
            GameMode::Survival
        });
        if who == Who::Denied {
            let under = h.feet().floor().as_ivec3() - IVec3::Y;
            for x in -4..=8 {
                for z in -4..=4 {
                    set_block(
                        h.world(),
                        under + IVec3::new(x, 0, z),
                        BlockId::DENY.0,
                        false,
                    );
                }
            }
        }
        h
    }

    /// The cell two blocks east of the player's feet, holding `block`, unlit when it is a
    /// campfire.
    fn target(&mut self, block: BlockId) -> IVec3 {
        let at = self.feet().floor().as_ivec3() + IVec3::X * 2;
        let world = self.world();
        let state = world.registry().get(block.0).map(|entry| {
            let state = entry.default_state_id;
            entry
                .with_state_value(state, "extinguished", StateValue::Byte(1))
                .unwrap_or(state)
        });
        set_block(world, at, state.unwrap(), false);
        at
    }

    /// Shoot `actor` at the target and let it land. An arrow that lit TNT may bounce
    /// about the primed one instead, so none is waited for longer.
    fn shoot(&mut self, actor: ActorType, enchants: Option<ArrowEnchants>) {
        let player = self.player;
        let world = self.world();
        // East and down onto the near half of the block; a fireball starts half a block
        // higher and flies straight.
        let pitch = if actor == ActorType::SmallFireball {
            43.0
        } else {
            33.0
        };
        *world.get_mut::<Rotation>(player).unwrap() = Rotation::new(-90.0, pitch);
        let spec = LaunchSpec {
            enchants,
            ..LaunchSpec::default()
        };
        let shot = launch_with(world, player, actor, None, spec).unwrap();
        for _ in 0..40 {
            self.tick();
            let world = self.world();
            if world.get_entity(shot).is_err()
                || world
                    .get::<crate::entity::projectile::Stuck>(shot)
                    .is_some()
            {
                return;
            }
        }
    }

    fn holds(&mut self, at: IVec3, block: BlockId) -> bool {
        let world = self.world();
        world
            .block_at(at)
            .is_some_and(|state| world.registry().is(state, block))
    }

    fn burns(&mut self, campfire: IVec3) -> bool {
        let world = self.world();
        let state = world.block_at(campfire).unwrap();
        let entry = world.registry().get_by_runtime_id(state).unwrap();
        entry.state_value(state, "extinguished") == Some(StateValue::Byte(0))
    }

    /// How many blocks near `middle` are `block`.
    fn near(&mut self, middle: IVec3, block: BlockId) -> usize {
        (-2..=2)
            .flat_map(|x| (-2..=2).flat_map(move |y| (-2..=2).map(move |z| IVec3::new(x, y, z))))
            .filter(|offset| self.holds(middle + *offset, block))
            .count()
    }
}

fn flame() -> Option<ArrowEnchants> {
    let bow = with_enchantments(&stack("minecraft:bow", 1), [(Enchantment::Flame, 1)]);
    ArrowEnchants::of(&bow)
}

#[test]
fn flaming_arrows_light_only_where_their_shooter_may_build() {
    for who in EVERYONE {
        let may = who == Who::Member;
        let mut h = Harness::with(who);
        let tnt = h.target(BlockId::TNT);
        h.shoot(ActorType::Arrow, flame());
        assert_eq!(!h.holds(tnt, BlockId::TNT), may, "{who:?}: TNT");

        let mut h = Harness::with(who);
        let campfire = h.target(BlockId::CAMPFIRE);
        h.shoot(ActorType::Arrow, flame());
        assert_eq!(h.burns(campfire), may, "{who:?}: a campfire");
    }
}

#[test]
fn a_returned_fireball_lights_only_where_its_player_may_build() {
    for who in EVERYONE {
        let mut h = Harness::with(who);
        let campfire = h.target(BlockId::CAMPFIRE);
        h.shoot(ActorType::SmallFireball, None);
        let may = who == Who::Member;
        assert_eq!(h.burns(campfire), may, "{who:?}");
        if !may {
            assert_eq!(
                h.near(campfire, BlockId::FIRE),
                0,
                "{who:?}: fire beside it"
            );
        }
    }
}

#[test]
fn arrows_break_only_what_their_shooter_may() {
    for who in EVERYONE {
        let mut h = Harness::with(who);
        let pot = h.target(BlockId::DECORATED_POT);
        h.shoot(ActorType::Arrow, None);
        let broken = !h.holds(pot, BlockId::DECORATED_POT);
        assert_eq!(broken, who == Who::Member, "{who:?}");
    }
}

/// A pot in the way of an arrow that was saved: its shooter is not here after the
/// restart and is gone, not nobody, so the pot stays. A dispenser's, which has no
/// owner, breaks it as before.
#[test]
fn a_loaded_arrow_whose_shooter_is_away_changes_nothing() {
    use crate::entity::components::Velocity;
    use crate::entity::mob::persistence::loose::SavedOwner;
    use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
    use crate::entity::projectile::ProjectileFlight;
    use crate::world::scoreboard::PlayerUniqueId;
    for owned in [true, false] {
        let mut h = Harness::with(Who::Member);
        let pot = h.target(BlockId::DECORATED_POT);
        let player = h.player;
        let world = h.world();
        let spec = LaunchSpec::default();
        let arrow = launch_with(world, player, ActorType::Arrow, None, spec).unwrap();
        assert!(world.get::<SavedOwner>(arrow).is_some());
        if !owned {
            world
                .entity_mut(arrow)
                .remove::<(SavedOwner, crate::entity::projectile::OwnerKind)>();
            world.get_mut::<ProjectileFlight>(arrow).unwrap().owner = None;
        }
        let record = encode_for_tests(world, arrow);
        world.despawn(arrow);
        // Somebody else is on the server now.
        world.entity_mut(player).insert(PlayerUniqueId(987_654_321));
        let arrow = restore_mob(world, &record).unwrap();
        world.entity_mut(arrow).insert((
            Position(pot.as_dvec3() + DVec3::new(-0.4, 0.5, 0.5)),
            Velocity(DVec3::X),
        ));
        let owner = |h: &mut Harness| h.world().get::<ProjectileFlight>(arrow).map(|f| f.owner);
        assert_eq!(owner(&mut h), Some(None));
        for _ in 0..40 {
            h.tick();
            let world = h.world();
            if world.get::<Position>(arrow).is_none()
                || world
                    .get::<crate::entity::projectile::Stuck>(arrow)
                    .is_some()
            {
                break;
            }
        }
        assert_eq!(
            h.holds(pot, BlockId::DECORATED_POT),
            owned,
            "owned: {owned}"
        );
    }
}

#[test]
fn water_potions_put_out_only_where_their_thrower_may_build() {
    for who in EVERYONE {
        let mut h = Harness::with(who);
        let campfire = h.target(BlockId::CAMPFIRE);
        let lit = {
            let world = h.world();
            let state = world.block_at(campfire).unwrap();
            let entry = world.registry().get_by_runtime_id(state).unwrap();
            entry.with_state_value(state, "extinguished", StateValue::Byte(0))
        };
        set_block(h.world(), campfire, lit.unwrap(), false);
        // A bottle without a potion's data value is water.
        h.shoot(ActorType::SplashPotion, None);
        assert_eq!(!h.burns(campfire), who == Who::Member, "{who:?}");
        let world = h.world();
        assert_eq!(world.query::<&ProjectilePotion>().iter(world).count(), 0);
    }
}

#[test]
fn a_weaving_player_leaves_cobwebs_only_where_it_may_build() {
    for who in EVERYONE {
        let mut h = Harness::with(who);
        let (player, feet) = (h.player, h.feet().floor().as_ivec3());
        let weaving = ActiveEffect::new(0, 3600);
        effects::give(h.world(), player, EffectType::WEAVING, weaving);
        assert!(kill_player(h.world(), player));
        let webs = h.near(feet, BlockId::WEB);
        assert_eq!(webs > 0, who == Who::Member, "{who:?}: {webs}");
    }
}

/// Lightning a player calls lights fires only where it may build; the weather's
/// everywhere.
#[test]
fn called_lightning_lights_only_where_its_caller_may_build() {
    for who in EVERYONE {
        let mut h = Harness::with(who);
        let player = h.player;
        let at = h.feet() + DVec3::X * 5.0;
        let doer = Doer::of(h.world(), player);
        lightning::summon_for(h.world(), at, Some(player), doer);
        let fires = h.near(at.floor().as_ivec3(), BlockId::FIRE);
        assert_eq!(fires > 0, who == Who::Member, "{who:?}: {fires}");
    }
    let mut h = Harness::with(Who::Denied);
    let at = h.feet() + DVec3::X * 5.0;
    lightning::summon(h.world(), at);
    assert!(h.near(at.floor().as_ivec3(), BlockId::FIRE) > 0);
}
