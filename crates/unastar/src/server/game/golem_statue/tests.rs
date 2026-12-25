//! A copper golem ages, turns into a statue and comes back, in a running
//! server.

use super::*;
use crate::ecs::TickCounter;
use crate::entity::components::{DroppedItem, ItemEntityStack, Position};
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::components::PlaceBlockGoal;
use crate::entity::mob::components::sensors::Timer;
use crate::entity::mob::events::fire_event;
use crate::entity::mob::gear::{GearSlot, put_in_slot};
use crate::server::game::capture_replay::Replay;
use crate::server::game::item_use::on_block::use_on_block;
use crate::server::game::{block_use, world_stack};
use crate::world::weather::lightning;

/// On the replay's stone floor, in reach of the player.
const SPOT: IVec3 = IVec3::new(2, -60, 0);

fn golems(h: &mut Replay) -> Vec<Entity> {
    let world = h.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == GOLEM)
        .map(|(golem, _)| golem)
        .collect()
}

fn oxidation(h: &mut Replay, golem: Entity) -> String {
    let properties = h.world().get::<ActorProperties>(golem).unwrap();
    let slot = properties.layout().slot("minecraft:oxidation_level");
    let slot = slot.unwrap();
    let value = properties.value(&slot).unwrap();
    properties
        .layout()
        .enum_value(&slot, value)
        .unwrap()
        .to_owned()
}

/// Let the golem's hours pass.
fn age(h: &mut Replay, golem: Entity) {
    let now = h.world().resource::<TickCounter>().current;
    let mut timer = h.world().get_mut::<Timer>(golem).expect("it ages");
    assert!(timer.deadline > now + 20 * 25_000, "after 25,200 seconds");
    timer.deadline = now;
    for _ in 0..3 {
        h.tick();
    }
}

fn fire(h: &mut Replay, golem: Entity, event: &str) {
    let kind = h.world().get::<MobKind>(golem).unwrap().0.clone();
    let event = kind.events.event(event).expect("defined");
    fire_event(h.world(), golem, &event, None).unwrap();
}

fn block(h: &mut Replay) -> String {
    let state = block_at(h.world(), (SPOT.x, SPOT.y, SPOT.z)).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    entry.string_id.trim_start_matches("minecraft:").to_owned()
}

fn pose_at(h: &mut Replay) -> i32 {
    pose(&block_actors::read(h.world(), SPOT).expect("a statue's actor"))
}

fn use_item(h: &mut Replay, item: &str) -> bool {
    let stack = world_stack(h.world(), item, 1).expect(item);
    h.put(0, stack);
    let player = h.player;
    let used = use_on_block(h.world(), player, SPOT, 1);
    h.tick();
    used
}

fn drops(h: &mut Replay) -> Vec<String> {
    let world = h.world();
    let mut names: Vec<String> = world
        .query_filtered::<&ItemEntityStack, With<DroppedItem>>()
        .iter(world)
        .map(|stack| stack.0.item_id().to_owned())
        .collect();
    names.sort();
    names
}

/// `timer`, `place_block`, `instant_despawn`, `spawn_entity`: three times
/// seven hours oxidise a golem, then it stands still as a statue facing its
/// way. It drops what it held, its flower and its lead. The statue changes its pose for
/// an empty hand, waxes and is scraped like copper, and an axe on the clean
/// statue gives the same golem back, without the flower.
#[test]
fn a_golem_turns_into_a_statue_and_back() {
    let mut h = Replay::new();
    let feet = SPOT.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    let golem = spawn_mob(h.world(), GOLEM, feet, -90.0, SpawnCause::Spawned).unwrap();
    name_mob(h.world(), golem, "Bolt", None);
    let stone = world_stack(h.world(), "minecraft:stone", 3).unwrap();
    put_in_slot(h.world(), golem, GearSlot::Mainhand, stone);
    fire(&mut h, golem, "minecraft:on_take_flower");
    h.tick();
    for stage in ["exposed", "weathered", "oxidized"] {
        age(&mut h, golem);
        assert_eq!(oxidation(&mut h, golem), stage);
    }
    assert!(h.world().get::<Timer>(golem).is_none(), "it ages no more");
    // It stands where it was, looking east.
    let world = h.world();
    world.get_mut::<Position>(golem).unwrap().0 = feet;
    world.get_mut::<Rotation>(golem).unwrap().yaw = -90.0;
    let mut goal = world.get_mut::<PlaceBlockGoal>(golem).unwrap();
    assert!((goal.chance - 0.0058).abs() < 1.0e-6);
    goal.chance = 1.0;
    let player = h.player;
    assert!(crate::entity::mob::leash::attach(h.world(), golem, player));
    for _ in 0..4 {
        h.tick();
    }
    assert!(golems(&mut h).is_empty());
    assert_eq!(block(&mut h), "oxidized_copper_golem_statue");
    let (statue, state) = statue_at(h.world(), SPOT).unwrap();
    assert_eq!(
        statue.state_value(state, FACING),
        Some(StateValue::Str("east"))
    );
    assert_eq!(
        drops(&mut h),
        ["minecraft:lead", "minecraft:poppy", "minecraft:stone"]
    );

    let before = pose_at(&mut h);
    assert!((0..POSES).contains(&before));
    h.clear();
    let player = h.player;
    for turn in 1..=POSES {
        assert_eq!(block_use::used(h.world(), player, SPOT), Some(false));
        assert_eq!(pose_at(&mut h), (before + turn) % POSES);
    }
    for (item, into) in [
        ("minecraft:honeycomb", "waxed_oxidized_copper_golem_statue"),
        ("minecraft:iron_axe", "oxidized_copper_golem_statue"),
        ("minecraft:iron_axe", "weathered_copper_golem_statue"),
        ("minecraft:iron_axe", "exposed_copper_golem_statue"),
        ("minecraft:iron_axe", "copper_golem_statue"),
    ] {
        assert!(use_item(&mut h, item), "{item}");
        assert_eq!(block(&mut h), into);
        assert_eq!(pose_at(&mut h), before, "{into} is the same statue");
    }
    assert!(use_item(&mut h, "minecraft:iron_axe"));
    assert_eq!(block(&mut h), "air");
    let back = golems(&mut h);
    let [golem] = back[..] else {
        panic!("{} golems", back.len());
    };
    assert_eq!(name_tag(h.world(), golem).as_deref(), Some("Bolt"));
    assert_eq!(oxidation(&mut h, golem), "unoxidized");
    let properties = h.world().get::<ActorProperties>(golem).unwrap();
    let slot = properties.layout().slot(HAS_FLOWER).unwrap();
    assert_eq!(
        properties.value(&slot).unwrap(),
        crate::entity::definition::properties::PropertyValue::Bool(false)
    );
    h.tick();
    assert!(h.world().get::<Timer>(golem).is_some(), "it ages again");
    assert!(h.world().get::<PlaceBlockGoal>(golem).is_none());
}

/// Lightning takes the oxidation off a statue, which keeps its golem and its pose;
/// a waxed one stays as it is, like other waxed copper.
#[test]
fn lightning_cleans_a_statue_but_not_a_waxed_one() {
    for stage in ["", "exposed_", "weathered_", "oxidized_"] {
        for waxed in [false, true] {
            let mut h = Replay::new();
            let wax = if waxed { "waxed_" } else { "" };
            let name = format!("{wax}{stage}copper_golem_statue");
            h.set(SPOT, &format!("minecraft:{name}"));
            block_actors::give_default(h.world(), SPOT);
            let feet = SPOT.as_dvec3() + DVec3::new(3.5, 0.0, 0.5);
            let golem = spawn_mob(h.world(), GOLEM, feet, 0.0, SpawnCause::Spawned).unwrap();
            take_in(h.world(), SPOT, golem);
            h.world().despawn(golem);
            set_pose(h.world(), SPOT, |_| 2);
            let top = SPOT.as_dvec3() + DVec3::new(0.5, 1.0, 0.5);
            lightning::summon(h.world(), top);
            let left = if waxed {
                name.as_str()
            } else {
                "copper_golem_statue"
            };
            assert_eq!(block(&mut h), left, "{name}");
            assert_eq!(pose_at(&mut h), 2, "{name}");
            let actor = block_actors::read(h.world(), SPOT).unwrap();
            assert!(saved_golem(&actor).is_some(), "{name}");
        }
    }
}

/// A statue nobody turned into gives a new golem; one whose saved golem is
/// broken too.
#[test]
fn a_statue_without_a_golem_gives_a_new_one() {
    for saved in [
        None,
        Some(NBTTag::Compound(tag::Compound(HashMap::new()))),
        Some(int(3)),
    ] {
        let mut h = Replay::new();
        h.set(SPOT, "minecraft:copper_golem_statue");
        block_actors::give_default(h.world(), SPOT);
        if let Some(saved) = saved {
            let mut actor = block_actors::read(h.world(), SPOT).unwrap();
            let broken = HashMap::from([(
                "SaveData".to_owned(),
                NBTTag::Compound(tag::Compound(HashMap::from([(
                    "definitions".to_owned(),
                    saved,
                )]))),
            )]);
            actor
                .0
                .insert("Actor".into(), NBTTag::Compound(tag::Compound(broken)));
            store(h.world(), SPOT, actor);
        }
        assert!(use_item(&mut h, "minecraft:iron_axe"));
        assert_eq!(golems(&mut h).len(), 1);
        assert_eq!(block(&mut h), "air");
    }
}

/// A broken statue keeps its pose and its golem in the item, and the statue placed
/// from it has both. What a client makes up for a golem is none.
#[test]
fn a_statue_keeps_its_golem_as_an_item() {
    let mut h = Replay::new();
    h.set(SPOT, "minecraft:copper_golem_statue");
    block_actors::give_default(h.world(), SPOT);
    assert_eq!(comparator_signal(h.world(), SPOT), Some(1));
    assert!(item(h.world(), SPOT).is_none(), "it is like a new one");

    let feet = SPOT.as_dvec3() + DVec3::new(3.5, 0.0, 0.5);
    let golem = spawn_mob(h.world(), GOLEM, feet, 0.0, SpawnCause::Spawned).unwrap();
    name_mob(h.world(), golem, "Bolt", None);
    take_in(h.world(), SPOT, golem);
    set_pose(h.world(), SPOT, |_| 2);
    assert_eq!(comparator_signal(h.world(), SPOT), Some(3));
    let kept = item(h.world(), SPOT).expect("it has a pose and a golem");
    assert_eq!(kept.count, 1);

    let (statue, _) = statue_at(h.world(), SPOT).unwrap();
    let dressed = |held: &ItemStack| {
        let mut actor = default_compound(&statue.string_id, SPOT).unwrap();
        dress(Some(held), statue, &mut actor);
        actor
    };
    let actor = dressed(&kept);
    assert_eq!(pose(&actor), 2);
    let saved = saved_golem(&actor).expect("the golem");
    assert!(matches!(saved.0.get("CustomName"), Some(NBTTag::String(name)) if name.0 == "Bolt"));

    let plain = world_stack(h.world(), &statue.string_id, 1).unwrap();
    let made_up = HashMap::from([
        ("Pose".to_owned(), int(-1)),
        ("Actor".to_owned(), int(1)),
        ("Items".to_owned(), int(1)),
    ]);
    let made_up = try_with_item_tag(&plain, &tag::Compound(made_up)).unwrap();
    let actor = dressed(&made_up);
    assert_eq!(pose(&actor), 3);
    assert!(saved_golem(&actor).is_none() && !actor.0.contains_key("Items"));
}
