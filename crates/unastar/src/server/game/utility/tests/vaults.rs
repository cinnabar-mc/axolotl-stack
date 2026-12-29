//! Vaults, opened with a key by a survival player. No capture shows one in use:
//! these hold what the module says.

use std::collections::BTreeMap;

use super::*;
use crate::world::scoreboard::PlayerUniqueId;

const VAULT: &str = "minecraft:vault";
const KEY: &str = "minecraft:trial_key";
const OMINOUS_KEY: &str = "minecraft:ominous_trial_key";
/// Near enough to wake for the player, too far for it to pick up what comes out.
const HERE: IVec3 = IVec3::new(3, -60, 0);
const PLAYER: i64 = -77;

type Counts = BTreeMap<String, u32>;

fn counts<'a>(stacks: impl IntoIterator<Item = &'a ItemStack>) -> Counts {
    let mut counts = Counts::new();
    for stack in stacks {
        *counts.entry(stack.item_id().to_owned()).or_default() += u32::from(stack.count);
    }
    counts
}

impl Arena {
    /// A vault at [`HERE`] that has seen the player, who holds two of `key`.
    fn vault(ominous: u8, key: &str) -> Self {
        let mut arena = Self(Replay::new());
        let player = arena.0.player;
        let id = PlayerUniqueId(PLAYER);
        arena.world().entity_mut(player).insert(id);
        arena.put(HERE, VAULT, "ominous", StateValue::Byte(ominous));
        arena.hold(key, 2);
        arena.ticks(45);
        assert_eq!(arena.vault_state(), "active");
        arena
    }

    fn vault_state(&mut self) -> &'static str {
        match self.state(HERE, "vault_state") {
            StateValue::Str(state) => state,
            other => panic!("{other:?}"),
        }
    }

    fn inside(&mut self) -> Counts {
        counts(&vault::contents(self.world(), HERE))
    }

    fn outside(&mut self) -> Counts {
        let dropped = self.dropped();
        counts(dropped.iter().map(|(stack, _)| stack))
    }

    /// Ticks until the vault has paid and closed.
    fn until_closed(&mut self) {
        for _ in 0..2000 {
            if self.vault_state() == "inactive" {
                return;
            }
            self.ticks(1);
        }
        panic!("it never closed");
    }
}

/// A vault that is awake shows something of its table and whom it sees; asleep it shows
/// nothing. None of it is stored, nor sent with what it still has to throw out.
#[test]
fn a_vault_shows_what_it_may_give() {
    let shown = |packets: &[McpePacketData]| -> Vec<(bool, usize)> {
        let actors = packets.iter().filter_map(|packet| match packet {
            McpePacketData::BlockActorDataPacket(data) => match actor_tag(data) {
                NBTTag::Compound(actor) => Some(actor),
                _ => None,
            },
            _ => None,
        });
        actors
            .filter_map(|actor| {
                let Some(NBTTag::Compound(item)) = actor.0.get("display_item") else {
                    return None;
                };
                assert!(!actor.0.contains_key("items_to_eject"));
                let seen = match actor.0.get("connected_players") {
                    Some(NBTTag::List(ids)) => ids.0.len(),
                    _ => 0,
                };
                Some((item.0.contains_key("Name"), seen))
            })
            .collect()
    };
    let mut arena = Arena::vault(0, KEY);
    arena.0.drain();
    arena.ticks(60);
    assert_eq!(shown(&arena.0.drain()), [(true, 1); 3]);
    let stored = block_actors::read(arena.world(), HERE);
    assert!(stored.is_none_or(|actor| !actor.0.contains_key("display_item")));
    let player = arena.0.player;
    *arena.world().get_mut::<GameMode>(player).unwrap() = GameMode::Spectator;
    arena.ticks(60);
    let packets = arena.0.drain();
    assert_eq!(shown(&packets), [(false, 0)]);
    assert!(level_events(&packets).contains(&9812));
}

/// A key is used up and gives all that the table rolled, stack by stack, once; the
/// vault then sleeps for this player and takes no key of it again.
#[test]
fn a_vault_pays_each_player_once() {
    for (ominous, key) in [(0, KEY), (1, OMINOUS_KEY)] {
        let mut arena = Arena::vault(ominous, key);
        arena.click(HERE, EAST);
        assert_eq!(arena.held().unwrap().count, 1, "{key}");
        assert_eq!(arena.vault_state(), "unlocking");
        let rolled = arena.inside();
        assert!(!rolled.is_empty());
        arena.ticks(5);
        assert_eq!(arena.vault_state(), "unlocking", "it takes its time");
        assert!(arena.outside().is_empty());
        arena.until_closed();
        assert_eq!(arena.outside(), rolled, "{key}");
        assert!(arena.inside().is_empty());
        arena.ticks(60);
        assert_eq!(arena.vault_state(), "inactive", "nobody else is near");

        // Awake for somebody else.
        let state = StateValue::Str("active");
        let vault = BlockRegistry::vanilla().get_by_name(VAULT).unwrap();
        let now = arena.world().block_at(HERE).unwrap();
        let awake = vault.with_state_value(now, "vault_state", state).unwrap();
        set_block(arena.world(), HERE, awake, false);
        arena.click(HERE, EAST);
        assert_eq!(arena.held().unwrap().count, 1, "it was paid");
        assert_eq!(arena.outside(), rolled);
    }
}

#[test]
fn a_vault_takes_only_its_own_key() {
    for (ominous, key) in [(0, OMINOUS_KEY), (1, KEY)] {
        let mut arena = Arena::vault(ominous, key);
        arena.click(HERE, EAST);
        assert_eq!(arena.held().unwrap().count, 2, "{key}");
        assert_eq!(arena.vault_state(), "active");
        assert!(arena.inside().is_empty());
    }
}

/// What a vault still owes is with its chunk when that unloads, and drops when the
/// vault is broken: nothing is lost or paid twice.
#[test]
fn a_vault_owes_nothing_twice() {
    let mut arena = Arena::vault(0, KEY);
    arena.click(HERE, EAST);
    let rolled = arena.inside();
    arena.reload_chunk();
    assert_eq!(arena.inside(), rolled);
    arena.until_closed();
    assert_eq!(arena.outside(), rolled);

    let mut arena = Arena::vault(1, OMINOUS_KEY);
    arena.click(HERE, EAST);
    let rolled = arena.inside();
    arena.ticks(40);
    destroy_block(arena.world(), HERE);
    assert_eq!(arena.outside(), rolled);
    arena.ticks(60);
    assert_eq!(arena.outside(), rolled);
}

/// The players a vault remembers are bounded; the oldest is forgotten first.
#[test]
fn a_vault_remembers_so_many_players() {
    let mut arena = Arena::vault(0, KEY);
    let mut actor = tag::Compound(block_actors::header("Vault", HERE));
    let ids = (1..=500).map(|id| NBTTag::Long(tag::Long(id))).collect();
    actor
        .0
        .insert("rewarded_players".into(), NBTTag::List(tag::List(ids)));
    block_actors::write(arena.world(), HERE, actor).unwrap();
    arena.click(HERE, EAST);
    let paid = vault::rewarded(arena.world(), HERE);
    assert_eq!(paid.len(), 128);
    assert_eq!((paid[0], paid[127]), (374, PLAYER));
}

/// What a full queue kept from a player of a vault that pays reaches it later without what
/// the vault has yet to throw out.
#[test]
fn a_full_queue_tells_nobody_what_a_vault_will_give() {
    use bevy_ecs::system::RunSystemOnce;
    use jolyne::valentine::{McpePacket, UpdateBlockPacket};

    use crate::block_entity::item_to_nbt;
    use crate::entity::components::PlayerSession;
    let mut arena = Arena::vault(0, KEY);
    let mut actor = block_actors::read(arena.world(), HERE)
        .unwrap_or_else(|| tag::Compound(block_actors::header("Vault", HERE)));
    let yet_to_come = item_to_nbt(&crate::item::test_support::stack("minecraft:diamond", 1));
    let yet_to_come = tag::List(vec![NBTTag::Compound(yet_to_come)]);
    let items = NBTTag::List(yet_to_come);
    actor.0.insert("items_to_eject".into(), items);
    block_actors::write(arena.world(), HERE, actor).unwrap();
    arena.0.drain();

    let player = arena.0.player;
    let world = arena.world();
    let session = world.get::<PlayerSession>(player).unwrap();
    let block = || {
        McpePacket::from(UpdateBlockPacket {
            block_position: block_actors::block_pos(HERE),
            ..Default::default()
        })
    };
    while session.send(block()) {}
    arena.0.drain();
    let world = arena.world();
    world
        .run_system_once(crate::server::broadcast::send_owed_blocks)
        .unwrap();
    let packets = arena.0.drain();
    let told: Vec<NBTTag> = packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::BlockActorDataPacket(data) => Some(actor_tag(data)),
            _ => None,
        })
        .collect();
    let [NBTTag::Compound(told)] = told.as_slice() else {
        panic!("one vault, got {told:?}");
    };
    assert!(told.0.contains_key("id"));
    assert!(!told.0.contains_key("items_to_eject"));
}
