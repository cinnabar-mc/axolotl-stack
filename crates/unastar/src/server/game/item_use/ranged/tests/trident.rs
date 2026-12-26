//! Tridents through the item-use queue. The numbers beside the packs' damage are
//! the provisional ones of `entity::projectile::trident`.

use glam::IVec3;
use jolyne::valentine::McpePacketData;

use super::*;
use crate::entity::components::ItemEntityStack;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::MobBrain;
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::projectile::trident::{Spinning, TRIDENT};
use crate::item::enchant::with_enchantments;

fn trident(enchants: &[(Enchantment, u8)]) -> ItemStack {
    with_enchantments(&stack(TRIDENT, 1), enchants.iter().copied())
}

impl Range {
    fn wield(&mut self, weapon: ItemStack, pitch: f32) {
        let player = self.player;
        let world = self.world();
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(0, weapon).unwrap();
        world.get_mut::<Rotation>(player).unwrap().pitch = pitch;
    }

    fn hurl(&mut self, ticks: usize) {
        self.send(UseRequest::UseAir);
        self.ticks(ticks - 1);
        self.send(UseRequest::Release);
    }

    fn still_cow(&mut self, z: f64) -> Entity {
        let cow = self.cow(DVec3::new(4.5, 64.0, z));
        let health = Health {
            current: 100.0,
            max: 100.0,
        };
        let mut cow = self.world().entity_mut(cow);
        cow.insert(health).remove::<MobBrain>();
        cow.id()
    }

    fn missing(&mut self, mob: Entity) -> f32 {
        100.0 - self.world().get::<Health>(mob).unwrap().current
    }

    /// Tridents in the world: flying or stuck, on the ground, and in the hotbar.
    fn tridents(&mut self) -> (usize, usize, usize) {
        let held = usize::from(self.slot(0).item_id() == TRIDENT);
        let world = self.world();
        let flying = world
            .query::<&MobKind>()
            .iter(world)
            .filter(|kind| &*kind.0.identifier == "minecraft:thrown_trident")
            .count();
        let lying = world
            .query::<&ItemEntityStack>()
            .iter(world)
            .filter(|item| item.0.item_id() == TRIDENT)
            .count();
        (flying, lying, held)
    }
}

#[test]
fn a_thrown_trident_hurts_once_and_is_picked_up_again() {
    let mut r = range(&[]);
    r.wield(trident(&[]), 6.0);
    let cow = r.still_cow(9.5);
    r.ticks(1);
    r.hurl(5);
    assert_eq!(r.tridents(), (0, 0, 1), "it was not drawn long enough");
    r.hurl(12);
    r.ticks(40);
    assert_eq!(r.tridents(), (1, 0, 0));
    assert_eq!(r.missing(cow), 8.0);
    let stuck = r
        .world()
        .query_filtered::<&Position, With<Stuck>>()
        .single(r.world())
        .expect("one that stuck")
        .0;
    let player = r.player;
    r.world().get_mut::<Position>(player).unwrap().0 =
        stuck + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
    r.ticks(2);
    assert_eq!(r.tridents(), (0, 0, 1));
    assert_eq!(durability_damage(&r.slot(0)), 1);
}

#[test]
fn a_worn_out_trident_is_not_thrown_and_so_never_lost() {
    let mut r = range(&[]);
    let max = stack(TRIDENT, 1)
        .item()
        .map(crate::server::game::durability::max_durability)
        .unwrap();
    let worn = crate::item::enchant::with_durability_damage(&trident(&[]), max);
    r.wield(worn, 30.0);
    r.hurl(12);
    assert_eq!(r.tridents(), (0, 0, 1));
}

#[test]
fn loyalty_brings_a_trident_back_or_leaves_it_where_nobody_waits() {
    let mut r = range(&[]);
    r.wield(trident(&[(Enchantment::Loyalty, 3)]), 30.0);
    r.hurl(12);
    assert_eq!(r.tridents(), (1, 0, 0));
    r.ticks(100);
    assert_eq!(r.tridents(), (0, 0, 1));
    assert_eq!(durability_damage(&r.slot(0)), 1);

    r.hurl(12);
    let player = r.player;
    // It dies while the trident is away.
    r.world().get_mut::<Health>(player).unwrap().current = 0.0;
    r.ticks(30);
    assert_eq!(r.tridents(), (0, 1, 0));
}

#[test]
fn riptide_takes_a_wet_player_along_and_throws_nothing() {
    let mut r = range(&[]);
    r.wield(trident(&[(Enchantment::Riptide, 3)]), 0.0);
    let player = r.player;
    let eye = r.world().get::<Position>(player).unwrap().0;
    let motion = PlayerMotion::spawned(eye);
    r.world().entity_mut(player).insert(motion);
    r.send(UseRequest::UseAir);
    assert!(r.world().get::<ItemUsing>(player).is_none(), "on dry land");

    crate::server::game::blocks::set_block(r.world(), IVec3::new(4, 64, 2), *blocks::WATER, false);
    r.hurl(12);
    assert!(r.world().get::<Spinning>(player).is_some());
    assert_eq!(r.tridents(), (0, 0, 1));
    assert_eq!(durability_damage(&r.slot(0)), 1);
    // The input that starts the spin may come after the release, once.
    let spin = |r: &mut Range| {
        let mut motion = r.world().get_mut::<PlayerMotion>(player).unwrap();
        motion.riptide.launch(0.0, 0.0).is_some()
    };
    assert!(spin(&mut r) && !spin(&mut r));
    // It runs into a cow, which ends the spin.
    let cow = r.still_cow(5.5);
    r.world().get_mut::<Position>(player).unwrap().0.z = 5.0;
    r.ticks(2);
    assert_eq!(r.missing(cow), 8.0);
    assert!(r.world().get::<Spinning>(player).is_none());
}

/// A client that starts the spin and never lets go has let go: it pays, and draws
/// anew before it spins again. Before ten ticks nothing pushes.
#[test]
fn a_spin_is_the_release() {
    let mut r = range(&[]);
    r.wield(trident(&[(Enchantment::Riptide, 1)]), 0.0);
    let player = r.player;
    let eye = r.world().get::<Position>(player).unwrap().0;
    let motion = PlayerMotion::spawned(eye);
    r.world().entity_mut(player).insert(motion);
    crate::server::game::blocks::set_block(r.world(), IVec3::new(4, 64, 2), *blocks::WATER, false);
    // An input that starts the spin, and what `packet_apply` does right after it.
    let spin = |r: &mut Range| {
        let mut motion = r.world().get_mut::<PlayerMotion>(player).unwrap();
        let spun = motion.riptide.launch(0.0, 0.0).is_some();
        crate::entity::projectile::trident::pay_for_spin(r.world(), player);
        spun
    };
    r.send(UseRequest::UseAir);
    r.ticks(5);
    assert!(!spin(&mut r), "not drawn long enough");
    r.ticks(8);
    assert!(spin(&mut r));
    r.ticks(1);
    let world = r.world();
    assert!(world.get::<ItemUsing>(player).is_none());
    assert!(world.get::<Spinning>(player).is_some());
    assert_eq!(durability_damage(&r.slot(0)), 1);
    r.send(UseRequest::Release);
    r.ticks(3);
    assert!(!spin(&mut r));
    assert_eq!(durability_damage(&r.slot(0)), 1);
    // Nor is it free for who uses something else in the same tick.
    r.send(UseRequest::UseAir);
    r.ticks(12);
    assert!(spin(&mut r));
    let world = r.world();
    let mut main = world.get_mut::<MainInventory>(player).unwrap();
    main.0.set_item(1, trident(&[])).unwrap();
    world.get_mut::<HeldSlot>(player).unwrap().0 = 1;
    r.send(UseRequest::UseAir);
    r.ticks(1);
    assert_eq!(durability_damage(&r.slot(0)), 2);
    assert_eq!(durability_damage(&r.slot(1)), 0);
    r.world().get_mut::<HeldSlot>(player).unwrap().0 = 0;
    r.ticks(1);
    // A draw given up has no push left.
    r.send(UseRequest::UseAir);
    r.ticks(12);
    r.world().get_mut::<HeldSlot>(player).unwrap().0 = 1;
    r.ticks(2);
    assert!(!spin(&mut r));
}

/// The push is paid for with the trident that was drawn: moved away or swapped for a
/// lesser one before the input that would start the spin, it gives none.
#[test]
fn a_trident_moved_away_gives_no_push() {
    use crate::entity::projectile::trident::disarm_all_without_trident;
    let drawn = trident(&[(Enchantment::Riptide, 3)]);
    for (swapped_for, spins) in [
        (drawn.clone(), true),
        (trident(&[(Enchantment::Riptide, 1)]), false),
        (trident(&[]), false),
        (ItemStack::empty(), false),
    ] {
        let mut r = range(&[]);
        r.wield(drawn.clone(), 0.0);
        let player = r.player;
        let eye = r.world().get::<Position>(player).unwrap().0;
        r.world()
            .entity_mut(player)
            .insert(PlayerMotion::spawned(eye));
        let water = IVec3::new(4, 64, 2);
        crate::server::game::blocks::set_block(r.world(), water, *blocks::WATER, false);
        r.send(UseRequest::UseAir);
        r.ticks(13);
        let world = r.world();
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(0, swapped_for).unwrap();
        disarm_all_without_trident(world);
        let mut motion = world.get_mut::<PlayerMotion>(player).unwrap();
        assert_eq!(motion.riptide.launch(0.0, 0.0).is_some(), spins);
    }
}

#[test]
fn channeling_calls_lightning_only_in_a_storm() {
    use crate::world::weather::{Weather, WeatherState, set_weather};
    for storm in [false, true] {
        let mut r = range(&[]);
        let plains = unastar_data::biomes::get("minecraft:plains").unwrap().id;
        let world = r.world();
        let mut chunks = world.query::<&mut ChunkData>();
        for mut chunk in chunks.iter_mut(world) {
            chunk.inner.set_biome(plains);
        }
        if storm {
            set_weather(world, Weather::lasting(WeatherState::Thunder, 100_000));
        }
        r.ticks(120);
        while r._rx.try_recv().is_ok() {}
        r.wield(trident(&[(Enchantment::Channeling, 1)]), 6.0);
        let cow = r.still_cow(9.5);
        r.hurl(12);
        r.ticks(4);
        assert!(r.missing(cow) >= 8.0);
        let thunder = std::iter::from_fn(|| r._rx.try_recv().ok()).any(|packet| {
            matches!(packet.data, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == "item.trident.thunder")
        });
        assert_eq!(thunder, storm);
    }
}
