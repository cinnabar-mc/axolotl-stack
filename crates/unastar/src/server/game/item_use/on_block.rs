//! Using the held item on a block: hoes, shovels, axes, honeycomb, shears,
//! flint and steel, fire charges, bone meal and buckets.
//!
//! The behaviour pack has no data for what these items do to blocks, so the
//! rules are written here. Block identities come from the block registry
//! (stripped logs are the registered `stripped_*` blocks, copper ageing and
//! wax follow the registered `exposed_`/`weathered_`/`oxidized_`/`waxed_`
//! names, [`crate::server::game::copper`]) so no conversion table is retyped.
//!
//! What hoes, shovels, axes, honeycomb and shears do (blocks, sounds, level
//! events, drops, the arm swing), their wear (1 per use, with Unbreaking's
//! tool chance) and what BDS sends the player match a BDS 1.26.51 capture
//! (`tools/bds-sweep/scripts/tool-use.txt`, `item_use/tool_use_tests.rs`):
//! a survival use that did something is answered like a placement, with
//! the click corrections and the player's inventory (which shows the wear
//! or count); a creative one with the inventory alone. Bone meal growth
//! amounts follow public references, recorded in `docs/quirks/bds.md`.

use std::cell::RefCell;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;

use super::{give_or_drop, held, set_slot};
use unastar_rules::ids::Enchantment;

use crate::entity::EntityRandom;
use crate::entity::components::GameMode;
use crate::entity::mob::constants::{
    LEVEL_EVENT_COPPER_SCRAPE, LEVEL_EVENT_WAX_OFF, LEVEL_EVENT_WAX_ON,
};
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::painting;
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::block::BlockId;
use crate::registry::block::{BlockEntry, LiquidKind, StateValue};
use crate::registry::item::ItemEntry;
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::together::{tell, together};
use crate::server::game::blocks::{block_at, set_block, write_block};
use crate::server::game::copper::{self, Scrape};
use crate::server::game::durability::wear_held_predicted;
use crate::server::game::growth;
use crate::server::game::liquids::{Poured, evaporate, place_source};
use crate::server::game::lodestone;
use crate::server::game::placement::is_replaceable;
use crate::server::game::types::BlockRegistryResource;
use crate::server::game::utility::announce_campfire;
use crate::server::game::vibration::{GameEvent, at_block};

/// The bottom face of a block click (protocol order).
const DOWN: u8 = 0;
const UP: u8 = 1;

/// Use the held item on the clicked block. Returns whether the item did
/// something (then nothing is placed).
pub fn use_on_block(world: &mut World, player: Entity, clicked: IVec3, face: u8) -> bool {
    // A jukebox takes a disc or gives one back, also to an empty hand.
    if crate::server::game::jukebox::use_jukebox(world, player, clicked, face) {
        return true;
    }
    let Some((slot, stack)) = held(world, player) else {
        return false;
    };
    let Some(entry) = stack.item().cloned() else {
        return false;
    };
    let Some(registry) = world
        .get_resource::<BlockRegistryResource>()
        .map(|r| r.0.clone())
    else {
        return false;
    };
    let Some(state) = block_at(world, (clicked.x, clicked.y, clicked.z)) else {
        return false;
    };
    let Some(block) = registry.get_by_runtime_id(state).cloned() else {
        return false;
    };
    let ctx = Use {
        player,
        slot,
        stack: &stack,
        registry: &registry,
        clicked,
        face,
        state,
        block: &block,
        sounds: RefCell::default(),
    };
    together(world, |world| {
        let used = apply(world, &ctx, &entry);
        tell(world);
        for sound in ctx.sounds.take() {
            play_level_sound(world, sound.maker, sound.at, sound.name, sound.data);
        }
        used
    })
}

/// What the item `entry` of `ctx` does to the block it is used on; whether it did
/// anything. The changed blocks and the sounds go out after this ([`Use::sound`]).
fn apply(world: &mut World, ctx: &Use, entry: &ItemEntry) -> bool {
    let id = entry.identifier();
    if entry.has_tag("minecraft:is_hoe") {
        return till(world, ctx);
    }
    if entry.has_tag("minecraft:is_shovel") {
        return flatten(world, ctx);
    }
    if entry.has_tag("minecraft:is_axe") {
        return strip_or_scrape(world, ctx);
    }
    match id {
        "minecraft:shears" => carve(world, ctx),
        "minecraft:honeycomb" => wax(world, ctx),
        "minecraft:brush" => {
            crate::server::game::utility::brush(world, ctx.player, ctx.clicked, ctx.face)
        }
        id if is_fire_starter(id) => ignite(world, ctx),
        "minecraft:bone_meal" => fertilize(world, ctx),
        "minecraft:firework_rocket" => launch_rocket(world, ctx),
        painting::IDENTIFIER => hang_painting(world, ctx),
        "minecraft:compass" | lodestone::LODESTONE_COMPASS => link_compass(world, ctx),
        "minecraft:bucket" => fill_bucket(world, ctx),
        "minecraft:water_bucket" | "minecraft:lava_bucket" | "minecraft:powder_snow_bucket" => {
            empty_bucket(world, ctx)
        }
        id if super::fish_bucket::is_fish_bucket(id) => super::fish_bucket::empty(
            world,
            ctx.player,
            ctx.slot,
            ctx.stack,
            [ctx.clicked, ctx.target()],
        ),
        crate::entity::mob::armor_stand::place::ITEM => stand_up(world, ctx),
        id if crate::entity::vehicle::place::places(world, id) => set_down(world, ctx, id),
        "minecraft:end_crystal" => place_crystal(world, ctx),
        id if crate::entity::cushion::places(id) => lay_cushion(world, ctx, id),
        _ if has_fire_aspect(ctx.stack) => kindle(world, ctx),
        _ => false,
    }
}

struct Use<'a> {
    player: Entity,
    slot: u8,
    stack: &'a ItemStack,
    registry: &'a BlockRegistry,
    clicked: IVec3,
    face: u8,
    state: u32,
    block: &'a BlockEntry,
    /// What is heard of the use when its blocks have been told.
    sounds: RefCell<Vec<Heard>>,
}

/// A sound of a use.
struct Heard {
    maker: Option<Entity>,
    at: DVec3,
    name: &'static str,
    data: i32,
}

impl Use<'_> {
    /// The use is heard at `at`: after the click corrections and the changed
    /// block, as in every BDS 1.26.51 recording of a click.
    fn sound(&self, maker: Option<Entity>, at: DVec3, name: &'static str, data: i32) {
        self.sounds.borrow_mut().push(Heard {
            maker,
            at,
            name,
            data,
        });
    }

    fn block_name(&self) -> &str {
        &self.block.string_id
    }

    fn target(&self) -> IVec3 {
        self.clicked + face_offset(self.face)
    }

    fn is_air(&self, world: &World, pos: IVec3) -> bool {
        block_at(world, (pos.x, pos.y, pos.z))
            .and_then(|id| self.registry.get_by_runtime_id(id))
            .is_some_and(|b| b.block_id() == BlockId::AIR)
    }

    /// The clicked block, a `kind`, once it burns; `None` when it does already.
    fn lit(&self, kind: Lightable) -> Option<u32> {
        let (property, value) = match kind {
            Lightable::Campfire => ("extinguished", 0),
            Lightable::Candle => ("lit", 1),
        };
        self.block
            .with_state_value(self.state, property, StateValue::Byte(value))
            .filter(|lit| *lit != self.state)
    }

    fn default_state(&self, name: &str) -> Option<u32> {
        self.registry.default_state_id_by_name(name)
    }
}

fn face_offset(face: u8) -> IVec3 {
    match face {
        0 => IVec3::NEG_Y,
        1 => IVec3::Y,
        2 => IVec3::NEG_Z,
        3 => IVec3::Z,
        4 => IVec3::NEG_X,
        _ => IVec3::X,
    }
}

fn centre(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// Replace the clicked block and play the item-use-on sound with the new
/// block, as tilling, flattening and stripping do.
fn convert(world: &mut World, ctx: &Use, new_state: u32) {
    set_block(world, ctx.clicked, new_state, false);
    at_block(world, ctx.clicked, GameEvent::BlockChange, Some(ctx.player));
    let wire = crate::server::game::types::block_network_ids(world).to_wire(new_state);
    ctx.sound(
        Some(ctx.player),
        centre(ctx.clicked),
        "item.use.on",
        wire as i32,
    );
}

/// Where a bucket's sound plays: at the player's feet, not at the block
/// (BDS 1.26.51 capture of `tools/bds-sweep/scripts/buckets-eggs.txt`).
fn feet(world: &World, player: Entity) -> DVec3 {
    world
        .get::<crate::entity::components::Position>(player)
        .map_or(DVec3::ZERO, |eye| {
            eye.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT
        })
}

/// The arm swing BDS sends the player who tilled or stripped a block
/// (tool-use capture: hoes and axes on logs only, not shovels, shears,
/// honeycomb or axes on copper).
fn swing(world: &World, ctx: &Use) {
    crate::entity::mob::interaction::interact::swing_arm(world, ctx.player, "useitem");
}

/// How BDS answers a use that changed the clicked block: a survival one as
/// it answers a placement, with the click corrections and the player's
/// inventory, which carries the item's new wear or count (the client
/// predicts both, so no slot update is sent); a creative one with the
/// inventory alone.
fn answer(world: &World, ctx: &Use) {
    if world.get::<GameMode>(ctx.player) != Some(&GameMode::Creative) {
        crate::server::game::blocks::click_corrections(world, ctx.player, ctx.clicked, ctx.face);
    }
    crate::server::game::inventory::resync_inventory(world, ctx.player);
}

/// One point of wear on the held tool, then [`answer`].
fn wear_and_answer(world: &mut World, ctx: &Use) {
    wear_held_predicted(world, ctx.player, 1);
    answer(world, ctx);
}

/// Use up one of the held item outside creative.
fn use_one(world: &mut World, ctx: &Use) {
    if world.get::<GameMode>(ctx.player) != Some(&GameMode::Creative) {
        set_slot(world, ctx.player, ctx.slot, ctx.stack.grow(-1));
    }
}

/// Firework rocket: one flies up from the clicked face
/// (`entity::projectile::firework`).
fn launch_rocket(world: &mut World, ctx: &Use) -> bool {
    use crate::entity::projectile::firework::launch_from_block;
    if !launch_from_block(world, ctx.stack, ctx.clicked, face_offset(ctx.face)) {
        return false;
    }
    use_one(world, ctx);
    answer(world, ctx);
    true
}

/// End crystal: one stands on the clicked block, whichever side was clicked
/// (`entity::end_crystal`).
fn place_crystal(world: &mut World, ctx: &Use) -> bool {
    if !crate::entity::end_crystal::place_on(world, ctx.clicked) {
        return false;
    }
    use_one(world, ctx);
    answer(world, ctx);
    crate::entity::dragon::fight::crystal_placed(world);
    true
}

/// Cushion: it lies on top of the clicked block (`entity::cushion`).
fn lay_cushion(world: &mut World, ctx: &Use, item: &str) -> bool {
    if ctx.face != UP || !crate::entity::cushion::place_on(world, ctx.player, item, ctx.clicked) {
        return false;
    }
    use_one(world, ctx);
    answer(world, ctx);
    true
}

/// Minecart and boat items: the vehicle on the clicked rail, water or ground
/// (`entity::vehicle::place`).
fn set_down(world: &mut World, ctx: &Use, item: &str) -> bool {
    use crate::entity::vehicle::place::use_on_block;
    if !use_on_block(world, ctx.player, item, ctx.clicked, face_offset(ctx.face)) {
        return false;
    }
    use_one(world, ctx);
    answer(world, ctx);
    true
}

/// Compass: on a lodestone it points there from now on.
fn link_compass(world: &mut World, ctx: &Use) -> bool {
    if !lodestone::link(world, ctx.player, ctx.slot, ctx.stack, ctx.clicked) {
        return false;
    }
    answer(world, ctx);
    true
}

/// Painting: one of the largest that fit hangs on the clicked face.
fn hang_painting(world: &mut World, ctx: &Use) -> bool {
    if !painting::hang(world, ctx.clicked, ctx.face) {
        return false;
    }
    use_one(world, ctx);
    answer(world, ctx);
    true
}

/// Armor stand: into the clicked block if that gives way, else beside it,
/// but not hanging from a ceiling (`entity::mob::armor_stand::place`).
fn stand_up(world: &mut World, ctx: &Use) -> bool {
    use crate::entity::mob::armor_stand::place::by_player;
    let pos = if is_replaceable(ctx.block, ctx.state) {
        ctx.clicked
    } else {
        ctx.target()
    };
    if ctx.face == DOWN || !by_player(world, ctx.player, pos) {
        return false;
    }
    use_one(world, ctx);
    answer(world, ctx);
    true
}

/// Hoe: grass, dirt and dirt paths become farmland, coarse dirt and rooted
/// dirt become dirt (rooted dirt drops hanging roots), from any face but
/// the bottom and only with air above.
fn till(world: &mut World, ctx: &Use) -> bool {
    if ctx.face == DOWN || !ctx.is_air(world, ctx.clicked + IVec3::Y) {
        return false;
    }
    let (into, drop) = match ctx.block_name() {
        "minecraft:grass_block" | "minecraft:dirt" | "minecraft:grass_path" => {
            ("minecraft:farmland", None)
        }
        "minecraft:coarse_dirt" => ("minecraft:dirt", None),
        "minecraft:dirt_with_roots" => ("minecraft:dirt", Some("minecraft:hanging_roots")),
        _ => return false,
    };
    let Some(state) = ctx.default_state(into) else {
        return false;
    };
    convert(world, ctx, state);
    swing(world, ctx);
    if let Some(drop) = drop.and_then(|name| crate::server::game::world_stack(world, name, 1)) {
        crate::server::game::block_drops::pop_resource(world, ctx.clicked + IVec3::Y, drop);
    }
    wear_and_answer(world, ctx);
    true
}

/// Shovel: grass, dirt, coarse dirt, podzol, mycelium and rooted dirt
/// become a dirt path (not from below, only with air above); a lit
/// campfire is put out.
fn flatten(world: &mut World, ctx: &Use) -> bool {
    if matches!(
        ctx.block_name(),
        "minecraft:campfire" | "minecraft:soul_campfire"
    ) {
        if !put_out_clicked(world, ctx, Some(ctx.player)) {
            return false;
        }
        wear_and_answer(world, ctx);
        return true;
    }
    if ctx
        .registry
        .get_by_name("minecraft:snow_layer")
        .is_some_and(|snow| snow.id == ctx.block.id)
    {
        return dig_snow(world, ctx);
    }
    if ctx.face == DOWN
        || !ctx.is_air(world, ctx.clicked + IVec3::Y)
        || !matches!(
            ctx.block_name(),
            "minecraft:grass_block"
                | "minecraft:dirt"
                | "minecraft:coarse_dirt"
                | "minecraft:podzol"
                | "minecraft:mycelium"
                | "minecraft:dirt_with_roots"
        )
    {
        return false;
    }
    let Some(state) = ctx.default_state("minecraft:grass_path") else {
        return false;
    };
    convert(world, ctx, state);
    wear_and_answer(world, ctx);
    true
}

/// Shovel on a snow layer: the layer goes, dropping what it drops when
/// broken with the shovel, with the item-use-on sound of the layer (BDS
/// tool-use capture: a one-layer cover dropped one snowball).
fn dig_snow(world: &mut World, ctx: &Use) -> bool {
    let Some(air) = ctx.default_state("minecraft:air") else {
        return false;
    };
    set_block(world, ctx.clicked, air, false);
    at_block(
        world,
        ctx.clicked,
        GameEvent::BlockDestroy,
        Some(ctx.player),
    );
    crate::server::game::drop_block_items(world, ctx.clicked, ctx.state, Some(ctx.stack));
    let wire = crate::server::game::types::block_network_ids(world).to_wire(ctx.state);
    ctx.sound(
        Some(ctx.player),
        centre(ctx.clicked),
        "item.use.on",
        wire as i32,
    );
    wear_and_answer(world, ctx);
    true
}

/// Replace the clicked copper block with the block `into` (keeping the
/// states they share) and play `event`. A door's other half changes with the
/// clicked one, as when it ages; BDS was not measured on doors, which open
/// unless the player sneaks.
fn change_copper(world: &mut World, ctx: &Use, into: u32, event: i32) -> bool {
    let Some(state) = ctx
        .registry
        .get(into)
        .map(|target| target.state_like(ctx.block, ctx.state))
    else {
        return false;
    };
    let other = copper::other_half(world, ctx.clicked, state);
    write_block(world, ctx.clicked, state, false);
    if let Some((at, state)) = other {
        write_block(world, at, state, false);
        world_changed(world, at, true);
    }
    world_changed(world, ctx.clicked, true);
    at_block(world, ctx.clicked, GameEvent::BlockChange, Some(ctx.player));
    crate::entity::mob::net::sound::level_event(world, centre(ctx.clicked), event, 0);
    true
}

/// Honeycomb: wax a copper block that is not waxed yet, using one.
fn wax(world: &mut World, ctx: &Use) -> bool {
    let Some(waxed) = copper::wax(ctx.block.id) else {
        return false;
    };
    if !change_copper(world, ctx, waxed, LEVEL_EVENT_WAX_ON) {
        return false;
    }
    // No slot update: the inventory of the answer shows the new count.
    crate::server::game::block_actors::consume_held(world, ctx.player);
    answer(world, ctx);
    true
}

/// Axe: strip a log or wood, remove wax, or scrape one oxidation stage.
fn strip_or_scrape(world: &mut World, ctx: &Use) -> bool {
    let name = ctx.block_name().to_owned();
    let stripped = name.strip_prefix("minecraft:").and_then(|base| {
        ctx.registry
            .get_by_name(&format!("minecraft:stripped_{base}"))
    });
    if let Some(stripped) = stripped {
        convert(world, ctx, stripped.state_like(ctx.block, ctx.state));
        swing(world, ctx);
        wear_and_answer(world, ctx);
        return true;
    }
    if crate::server::game::golem_statue::revive(world, ctx.clicked) {
        let at = centre(ctx.clicked);
        crate::entity::mob::net::sound::level_event(world, at, LEVEL_EVENT_COPPER_SCRAPE, 0);
        wear_and_answer(world, ctx);
        return true;
    }
    let Some(scrape) = copper::scrape(ctx.block.id) else {
        return false;
    };
    let event = match scrape {
        Scrape::WaxOff(_) => LEVEL_EVENT_WAX_OFF,
        Scrape::Deoxidize(_) => LEVEL_EVENT_COPPER_SCRAPE,
    };
    if !change_copper(world, ctx, scrape.into_block(), event) {
        return false;
    }
    wear_and_answer(world, ctx);
    true
}

/// Shears on a pumpkin carve it facing the clicked side, or as the carved
/// pumpkin's default state (facing south) from the top or bottom, and drop
/// one pumpkin seed there (BDS tool-use capture, the player looking east).
fn carve(world: &mut World, ctx: &Use) -> bool {
    if ctx.block_name() != "minecraft:pumpkin" {
        return false;
    }
    let Some(pumpkin) = ctx.registry.get_by_name("minecraft:carved_pumpkin") else {
        return false;
    };
    let direction = match ctx.face {
        2 => Some("north"),
        3 => Some("south"),
        4 => Some("west"),
        5 => Some("east"),
        _ => None,
    };
    let Some(carved) = direction.map_or(Some(pumpkin.default_state_id), |direction| {
        pumpkin.with_state_value(
            pumpkin.default_state_id,
            "minecraft:cardinal_direction",
            StateValue::Str(direction),
        )
    }) else {
        return false;
    };
    set_block(world, ctx.clicked, carved, false);
    at_block(world, ctx.clicked, GameEvent::Shear, Some(ctx.player));
    if let Some(seeds) = crate::server::game::world_stack(world, "minecraft:pumpkin_seeds", 1) {
        crate::server::game::block_drops::pop_resource(world, ctx.target(), seeds);
    }
    ctx.sound(Some(ctx.player), centre(ctx.clicked), "pumpkin.carve", -1);
    wear_and_answer(world, ctx);
    true
}

/// What flint and steel or a fire charge lights where it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lightable {
    Campfire,
    Candle,
}

/// What the block `name` is of these.
fn lightable(name: &str) -> Option<Lightable> {
    match name {
        "minecraft:campfire" | "minecraft:soul_campfire" => Some(Lightable::Campfire),
        name if name.ends_with("candle") || name.ends_with("candle_cake") => {
            Some(Lightable::Candle)
        }
        _ => None,
    }
}

/// Whether the item `id` lights what it is used on.
pub(crate) fn is_fire_starter(id: &str) -> bool {
    matches!(id, "minecraft:flint_and_steel" | "minecraft:fire_charge")
}

/// Whether `stack` lights blocks by its Fire Aspect, as weapons and enchanted
/// books do (Minecraft Wiki "Fire Aspect", Bedrock; not measured).
pub(crate) fn has_fire_aspect(stack: &ItemStack) -> bool {
    stack.enchantment_level(Enchantment::FireAspect) > 0
}

/// Fire Aspect on a block: it lights TNT, campfires and candles as flint and
/// steel does, and sets no fire beside anything else.
fn kindle(world: &mut World, ctx: &Use) -> bool {
    let tnt = ctx.block.block_id() == BlockId::TNT;
    (tnt || lightable(ctx.block_name()).is_some_and(|kind| ctx.lit(kind).is_some()))
        && ignite(world, ctx)
}

/// Take a light's cost: flint and steel wears by one, which the client
/// predicts and BDS 1.26.51 shows only in the inventory [`answer`] resends
/// (`testdata/bds-flint-and-steel.jsonl`); a fire charge is used up.
fn pay_for_light(world: &mut World, ctx: &Use, flint: bool) {
    if flint {
        // An enchanted book has nothing to wear and stays.
        wear_held_predicted(world, ctx.player, 1);
    } else {
        use_one(world, ctx);
    }
}

/// Flint and steel or a fire charge: light a campfire or candle, else set
/// fire to the air next to the clicked face (soul fire on soul sand and
/// soul soil). Flint and steel wears, a fire charge is used up.
fn ignite(world: &mut World, ctx: &Use) -> bool {
    let flint = ctx.stack.item_id() != "minecraft:fire_charge";
    // TNT is lit where it stands, the primed TNT carrying the player
    // (BDS 1.26.51 `data/measured/explosions/tnt_lit.json`: the fuse sound,
    // a fire charge's event, the inventory, the click's block updates).
    if crate::server::game::explosion::light_tnt(world, ctx.clicked, ctx.player) {
        if !flint {
            crate::server::game::explosion::fire_charge_lit(world, ctx.clicked);
        }
        pay_for_light(world, ctx, flint);
        answer(world, ctx);
        return true;
    }
    let lightable = lightable(ctx.block_name());
    let lit = lightable.and_then(|kind| ctx.lit(kind));
    // A lit candle and a waterlogged one take nothing: no fire above it, no
    // sound (BDS 1.26.51 `data/measured/candles/candles_lit.json`). A campfire in
    // water does not either.
    let waterlogged = crate::server::game::blocks::layer_at(world, ctx.clicked)
        .and_then(|layer| ctx.registry.liquid_state(layer))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water);
    if lightable.is_some() && waterlogged || lightable == Some(Lightable::Candle) && lit.is_none() {
        return false;
    }
    let (pos, state) = match lit {
        Some(lit) => (ctx.clicked, lit),
        None => {
            let target = ctx.target();
            if !ctx.is_air(world, target) {
                return false;
            }
            let below = block_at(world, (target.x, target.y - 1, target.z))
                .and_then(|id| ctx.registry.get_by_runtime_id(id))
                .map(|b| b.string_id.as_str());
            let fire = if matches!(below, Some("minecraft:soul_sand" | "minecraft:soul_soil")) {
                "minecraft:soul_fire"
            } else {
                "minecraft:fire"
            };
            let Some(state) = ctx.default_state(fire) else {
                return false;
            };
            (target, state)
        }
    };
    crate::server::game::blocks::set_block_batched(world, pos, state);
    if pos != ctx.clicked
        && let Some(mut portals) = world.get_resource_mut::<crate::dimension::portal::PortalWork>()
    {
        portals.lit_by(pos, ctx.player);
    }
    let heard = if pos == ctx.clicked {
        GameEvent::BlockChange
    } else {
        GameEvent::BlockPlace
    };
    at_block(world, pos, heard, Some(ctx.player));
    if lightable == Some(Lightable::Campfire) && pos == ctx.clicked {
        announce_campfire(world, pos);
    }
    // A fire charge lighting a candle sends the same event as on TNT, at
    // the corner of the block on the clicked face, then the same `ignite`
    // as flint and steel (BDS 1.26.51
    // `data/measured/candles/candles_lit.json`); setting fire it plays the
    // ghast's fireball sound.
    let lit_candle = pos == ctx.clicked && lightable == Some(Lightable::Candle);
    if !flint && lit_candle {
        crate::server::game::explosion::fire_charge_lit(world, ctx.target());
    }
    // No actor makes the `ignite` sound (every one captured: unique id -1).
    let (sound_name, maker) = if flint || lit_candle {
        ("ignite", None)
    } else {
        ("mob.ghast.fireball", Some(ctx.player))
    };
    // BDS plays it at the corner of a block lit where it stands and at the
    // centre of new fire (`tools/bds-sweep/scripts/containers-flint.txt`).
    let at = if pos == ctx.clicked {
        pos.as_dvec3()
    } else {
        centre(pos)
    };
    ctx.sound(maker, at, sound_name, -1);
    pay_for_light(world, ctx, flint);
    answer(world, ctx);
    true
}

/// Growth stages a crop with `growth` 0..=7 advances by from bone meal.
fn bone_meal_growth(rng: &mut impl Rng) -> i32 {
    rng.gen_range(2..=4)
}

/// Bone meal: grow a crop or stem by 2-4 stages, or plant grass and flowers
/// around a grass block; everything else grows by [`growth::bone_meal`].
fn fertilize(world: &mut World, ctx: &Use) -> bool {
    let grown = grow_clicked(world, ctx);
    if grown {
        use_one(world, ctx);
        let used = GameEvent::ItemUsed;
        crate::server::game::vibration::by_actor(world, ctx.player, used);
    }
    grown
}

/// Bone meal on the block at `pos` with no player (a dispenser's); whether
/// something grew.
pub(crate) fn grow(world: &mut World, pos: IVec3) -> bool {
    without_player(world, pos, grow_clicked)
}

/// Honeycomb on the block at `pos` with no player; whether it was waxed.
pub(crate) fn wax_at(world: &mut World, pos: IVec3) -> bool {
    without_player(world, pos, |world, ctx| {
        copper::wax(ctx.block.id)
            .is_some_and(|waxed| change_copper(world, ctx, waxed, LEVEL_EVENT_WAX_ON))
    })
}

/// Put out the clicked campfire, for `player` if one does it; whether it burned.
fn put_out_clicked(world: &mut World, ctx: &Use, player: Option<Entity>) -> bool {
    let out = ctx
        .block
        .with_state_value(ctx.state, "extinguished", StateValue::Byte(1))
        .filter(|out| *out != ctx.state);
    let Some(out) = out else {
        return false;
    };
    // BDS sends the campfire's actor data after its block and plays the
    // sound at the block's corner (tool-use capture).
    set_block(world, ctx.clicked, out, false);
    at_block(world, ctx.clicked, GameEvent::BlockChange, player);
    announce_campfire(world, ctx.clicked);
    ctx.sound(player, ctx.clicked.as_dvec3(), "extinguish.fire", -1);
    true
}

/// Water put out the campfire at `pos`, if one burns there. That it looks and
/// sounds as with a shovel is not measured.
pub(crate) fn put_out(world: &mut World, pos: IVec3) {
    without_player(world, pos, |world, ctx| {
        ctx.block_name().ends_with("campfire") && put_out_clicked(world, ctx, None)
    });
}

/// Light the campfire or candle at `pos` with no player; whether it is lit now
/// and was not.
pub(crate) fn light_at(world: &mut World, pos: IVec3) -> bool {
    without_player(world, pos, |world, ctx| {
        let name = ctx.block_name();
        let campfire = name.ends_with("campfire");
        let lit = if campfire {
            ("extinguished", 0)
        } else if name.ends_with("candle") || name.ends_with("candle_cake") {
            ("lit", 1)
        } else {
            return false;
        };
        let wet = crate::server::game::blocks::layer_at(world, pos)
            .is_some_and(|layer| ctx.registry.liquid_state(layer).is_some());
        let next = ctx
            .block
            .with_state_value(ctx.state, lit.0, StateValue::Byte(lit.1))
            .filter(|next| *next != ctx.state && !wet);
        let Some(next) = next else {
            return false;
        };
        set_block(world, pos, next, false);
        if campfire {
            announce_campfire(world, pos);
        }
        at_block(world, pos, GameEvent::BlockChange, None);
        true
    })
}

/// Use an item on the block at `pos` with nobody holding it.
fn without_player(
    world: &mut World,
    pos: IVec3,
    act: impl FnOnce(&mut World, &Use) -> bool,
) -> bool {
    let Some(registry) = world
        .get_resource::<BlockRegistryResource>()
        .map(|r| r.0.clone())
    else {
        return false;
    };
    let Some(state) = block_at(world, (pos.x, pos.y, pos.z)) else {
        return false;
    };
    let Some(block) = registry.get_by_runtime_id(state) else {
        return false;
    };
    let ctx = Use {
        player: Entity::PLACEHOLDER,
        slot: 0,
        stack: &ItemStack::EMPTY,
        registry: &registry,
        clicked: pos,
        face: DOWN,
        state,
        block,
        sounds: RefCell::default(),
    };
    together(world, |world| act(world, &ctx))
}

/// What bone meal does to the clicked block; whether it is used up.
fn grow_clicked(world: &mut World, ctx: &Use) -> bool {
    if let Some(used) = growth::bone_meal(world, ctx.clicked, ctx.state) {
        return used;
    }
    if ctx.block.has_tag("minecraft:crop")
        || matches!(
            ctx.block_name(),
            "minecraft:melon_stem" | "minecraft:pumpkin_stem"
        )
    {
        let Some(StateValue::Int(growth)) = ctx.block.state_value(ctx.state, "growth") else {
            return false;
        };
        if growth >= 7 {
            return false;
        }
        let step = bone_meal_growth(&mut world.get_resource_or_init::<EntityRandom>().0);
        let next = (growth + step).min(7);
        let Some(state) = ctx
            .block
            .with_state_value(ctx.state, "growth", StateValue::Int(next))
        else {
            return false;
        };
        set_block(world, ctx.clicked, state, false);
        true
    } else if ctx.block_name() == "minecraft:grass_block"
        && ctx.is_air(world, ctx.clicked + IVec3::Y)
    {
        grow_grass(world, ctx);
        true
    } else {
        false
    }
}

/// Walks over the grass that one bone meal starts.
const GRASS_WALKS: usize = 48;
/// Every so many of them go a step farther.
const GRASS_WALKS_A_STEP: usize = 8;
/// Chance that a walk to short grass grows it tall.
const GRASS_GROWS_TALL: f64 = 0.15;

/// Grass block bone meal: random walks from the block above over grass, each planting
/// something on air: a flower of the plains one time in eight, else a fern three times in
/// twenty, else short grass, which another walk may grow tall. What comes, how much and
/// how often is BDS 1.26.51's (`plants/bone_meal.json`, 237 clicks on a flat plain); the
/// numbers of the walks are fitted to it, and other biomes have other flowers there.
fn grow_grass(world: &mut World, ctx: &Use) {
    const FLOWERS: [&str; 5] = [
        "minecraft:dandelion",
        "minecraft:poppy",
        "minecraft:oxeye_daisy",
        "minecraft:azure_bluet",
        "minecraft:cornflower",
    ];
    let half = |upper| {
        let tall = ctx.registry.get_by_name("minecraft:tall_grass")?;
        tall.with_state_value(
            tall.default_state_id,
            "upper_block_bit",
            StateValue::Byte(upper),
        )
    };
    let (Some(grass), Some(short), Some(fern), Some(lower), Some(upper)) = (
        ctx.default_state("minecraft:grass_block"),
        ctx.default_state("minecraft:short_grass"),
        ctx.default_state("minecraft:fern"),
        half(0),
        half(1),
    ) else {
        return;
    };
    let flowers = FLOWERS.map(|flower| ctx.default_state(flower).unwrap_or(short));
    let start = ctx.clicked + IVec3::Y;
    'walks: for walk in 0..GRASS_WALKS {
        let mut pos = start;
        for _ in 0..walk.div_ceil(GRASS_WALKS_A_STEP) {
            let step = {
                let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
                IVec3::new(
                    rng.gen_range(-1..=1),
                    rng.gen_range(-1..=1) * rng.gen_range(0..=2) / 2,
                    rng.gen_range(-1..=1),
                )
            };
            pos += step;
            if block_at(world, (pos.x, pos.y - 1, pos.z)) != Some(grass) {
                continue 'walks;
            }
        }
        if block_at(world, (pos.x, pos.y - 1, pos.z)) != Some(grass) {
            continue;
        }
        let rng = &mut world.get_resource_or_init::<EntityRandom>().0;
        let (grows_tall, plant) = (
            rng.gen_bool(GRASS_GROWS_TALL),
            if rng.gen_range(0..8) == 0 {
                flowers[rng.gen_range(0..flowers.len())]
            } else if rng.gen_range(0..20) < 3 {
                fern
            } else {
                short
            },
        );
        if ctx.is_air(world, pos) {
            set_block(world, pos, plant, false);
        } else if grows_tall
            && block_at(world, (pos.x, pos.y, pos.z)) == Some(short)
            && ctx.is_air(world, pos + IVec3::Y)
        {
            set_block(world, pos + IVec3::Y, upper, false);
            set_block(world, pos, lower, false);
        }
    }
}

/// An empty bucket on a still water or lava source, or on powder snow,
/// takes it.
fn fill_bucket(world: &mut World, ctx: &Use) -> bool {
    // Water in a block's liquid layer (a waterlogged block) counts too.
    let liquid = ctx.registry.liquid_state(ctx.state).or_else(|| {
        crate::server::game::blocks::layer_at(world, ctx.clicked)
            .and_then(|layer| ctx.registry.liquid_state(layer))
    });
    let filled = match liquid {
        Some(liquid) if liquid.depth == 0 => match liquid.kind {
            LiquidKind::Water => ("minecraft:water_bucket", "bucket.fill.water"),
            LiquidKind::Lava => ("minecraft:lava_bucket", "bucket.fill.lava"),
        },
        Some(_) => return false,
        None if ctx.block_name() == "minecraft:powder_snow" => {
            ("minecraft:powder_snow_bucket", "bucket.fill.powder_snow")
        }
        None => return false,
    };
    let Some(air) = ctx.default_state("minecraft:air") else {
        return false;
    };
    let Some(bucket) = crate::server::game::world_stack(world, filled.0, 1) else {
        return false;
    };
    if liquid.is_some() {
        if crate::server::game::liquids::take_source(world, ctx.clicked).is_none() {
            return false;
        }
    } else {
        set_block(world, ctx.clicked, air, false);
    }
    ctx.sound(Some(ctx.player), feet(world, ctx.player), filled.1, -1);
    at_block(world, ctx.clicked, GameEvent::FluidPickup, Some(ctx.player));
    if world.get::<GameMode>(ctx.player) != Some(&GameMode::Creative) {
        let rest = ctx.stack.grow(-1);
        if rest.is_empty() {
            set_slot(world, ctx.player, ctx.slot, bucket);
        } else {
            set_slot(world, ctx.player, ctx.slot, rest);
            give_or_drop(world, ctx.player, bucket);
        }
    }
    true
}

/// A filled bucket places its source block in the clicked block when that
/// is a liquid or replaceable (water: into a block that holds water), else
/// next to the clicked face, and becomes an empty bucket. Liquids go
/// through [`crate::server::game::liquids::place_source`], so they flow.
fn empty_bucket(world: &mut World, ctx: &Use) -> bool {
    let (kind, sound_name) = match ctx.stack.item_id() {
        "minecraft:water_bucket" => (Some(LiquidKind::Water), "bucket.empty.water"),
        "minecraft:lava_bucket" => (Some(LiquidKind::Lava), "bucket.empty.lava"),
        _ => (None, "bucket.empty.powder_snow"),
    };
    if let Some(kind) = kind {
        let Some(empty) = crate::server::game::world_stack(world, "minecraft:bucket", 1) else {
            return false;
        };
        // The clicked block takes the liquid (waterlogging) before the face.
        let cells = [ctx.clicked, ctx.target()];
        let Some((cell, poured)) = cells
            .into_iter()
            .find_map(|cell| Some((cell, place_source(world, cell, kind)?)))
        else {
            return false;
        };
        match poured {
            Poured::Placed => {
                ctx.sound(Some(ctx.player), feet(world, ctx.player), sound_name, -1);
                at_block(world, cell, GameEvent::FluidPlace, Some(ctx.player));
            }
            // Nothing but the fizz (BDS 1.26.51, `evaporate`).
            Poured::Evaporated => evaporate::fizz(world, cell),
        }
        if world.get::<GameMode>(ctx.player) != Some(&GameMode::Creative) {
            set_slot(world, ctx.player, ctx.slot, empty);
        }
        return true;
    }
    let replaceable = |pos: IVec3| {
        block_at(world, (pos.x, pos.y, pos.z))
            .and_then(|id| Some((id, ctx.registry.get_by_runtime_id(id)?)))
            .is_some_and(|(id, b)| {
                b.block_id() == BlockId::AIR || ctx.registry.liquid_state(id).is_some()
            })
    };
    let pos = if replaceable(ctx.clicked) {
        ctx.clicked
    } else if replaceable(ctx.target()) {
        ctx.target()
    } else {
        return false;
    };
    let Some(state) = ctx.default_state("minecraft:powder_snow") else {
        return false;
    };
    let Some(empty) = crate::server::game::world_stack(world, "minecraft:bucket", 1) else {
        return false;
    };
    set_block(world, pos, state, false);
    at_block(world, pos, GameEvent::FluidPlace, Some(ctx.player));
    ctx.sound(Some(ctx.player), feet(world, ctx.player), sound_name, -1);
    if world.get::<GameMode>(ctx.player) != Some(&GameMode::Creative) {
        set_slot(world, ctx.player, ctx.slot, empty);
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::entity::components::{HeldSlot, MainInventory, Position};
    use crate::item::enchant::durability_damage;
    use crate::item::test_support::stack;
    use crate::world::ChunkManager;
    use crate::world::ecs::{ChunkData, ChunkPosition};

    /// The top face of a block click.
    const UP: u8 = 1;

    /// A chunk with `block` at (1, 64, 1) and air above, and a survival
    /// player holding `item`.
    fn world_with(block: &str, item: &str, count: u8) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(
            crate::world::WorldConfig::void_spawn_platform(1),
        ));
        world.insert_resource(crate::ecs::events::EventBuffer::default());
        world.insert_resource(crate::server::game::types::ServerConfigResource(
            Default::default(),
        ));
        world.insert_resource(BlockRegistryResource(Arc::new(
            BlockRegistry::vanilla().clone(),
        )));
        let mut items = crate::registry::ItemRegistry::new();
        items.load_vanilla();
        world.insert_resource(crate::server::game::types::ItemRegistryResource(Arc::new(
            items,
        )));
        world.insert_resource(EntityRandom::seeded(3));
        world
            .init_resource::<bevy_ecs::message::Messages<crate::world::ecs::BlockBroadcastEvent>>();
        let mut chunk = crate::world::chunk::Chunk::new(0, 0);
        chunk.set_block(1, 64, 1, state(block));
        let chunk = world.spawn(ChunkData::new(chunk)).id();
        world
            .resource_mut::<ChunkManager>()
            .insert(ChunkPosition::new(0, 0), chunk);
        let mut main = MainInventory::default();
        main.0.set_item(0, stack(item, count)).unwrap();
        let player = world
            .spawn((
                GameMode::Survival,
                Position(DVec3::new(1.5, 66.62, 3.5)),
                main,
                HeldSlot(0),
            ))
            .id();
        (world, player, chunk)
    }

    fn state(name: &str) -> u32 {
        BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .expect(name)
    }

    fn block(world: &World, chunk: Entity, y: i16) -> String {
        let id = world
            .get::<ChunkData>(chunk)
            .unwrap()
            .inner
            .get_block(1, y, 1);
        BlockRegistry::vanilla()
            .get_by_runtime_id(id)
            .unwrap()
            .string_id
            .clone()
    }

    fn held_stack(world: &World, player: Entity) -> ItemStack {
        world
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .item(0)
            .unwrap()
            .clone()
    }

    #[test]
    fn hoes_till_grass_from_above_and_wear() {
        let (mut world, player, chunk) =
            world_with("minecraft:grass_block", "minecraft:iron_hoe", 1);
        assert!(!use_on_block(
            &mut world,
            player,
            IVec3::new(1, 64, 1),
            DOWN
        ));
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 64), "minecraft:farmland");
        assert_eq!(durability_damage(&held_stack(&world, player)), 1);
    }

    /// Coarse and rooted dirt become dirt, not farmland; the roots fall out.
    #[test]
    fn hoes_loosen_coarse_and_rooted_dirt() {
        use crate::entity::components::ItemEntityStack;
        for (soil, roots) in [
            ("minecraft:coarse_dirt", 0),
            ("minecraft:dirt_with_roots", 1),
        ] {
            let (mut world, player, chunk) = world_with(soil, "minecraft:iron_hoe", 1);
            assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
            assert_eq!(block(&world, chunk, 64), "minecraft:dirt", "{soil}");
            let dropped = world
                .query::<&ItemEntityStack>()
                .iter(&world)
                .filter(|stack| stack.0.item_id() == "minecraft:hanging_roots")
                .count();
            assert_eq!(dropped, roots, "{soil}");
        }
    }

    /// Bone meal on grass plants short grass and flowers on the grass around it.
    #[test]
    fn bone_meal_plants_grass_and_flowers() {
        let (mut world, player, chunk) =
            world_with("minecraft:grass_block", "minecraft:bone_meal", 2);
        let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            data.inner
                .set_block(x, 64, z, state("minecraft:grass_block"));
        }
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(held_stack(&world, player).count, 1);
        let data = world.get::<ChunkData>(chunk).unwrap();
        let mut plants = std::collections::BTreeSet::new();
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            assert_eq!(
                data.inner.get_block(x, 64, z),
                state("minecraft:grass_block")
            );
            plants.insert(data.inner.get_block(x, 65, z));
        }
        plants.remove(&state("minecraft:air"));
        assert!(plants.contains(&state("minecraft:short_grass")));
        let known = [
            "minecraft:short_grass",
            "minecraft:fern",
            "minecraft:dandelion",
            "minecraft:poppy",
            "minecraft:oxeye_daisy",
            "minecraft:azure_bluet",
            "minecraft:cornflower",
        ];
        let tall = BlockRegistry::vanilla().get_by_name("minecraft:tall_grass");
        let tall = tall
            .map(|tall| tall.min_state_id..=tall.max_state_id)
            .unwrap();
        plants.retain(|plant| !tall.contains(plant));
        assert!(plants.iter().all(|plant| known.map(state).contains(plant)));
    }

    #[test]
    fn hoes_need_air_above() {
        let (mut world, player, chunk) = world_with("minecraft:dirt", "minecraft:iron_hoe", 1);
        world.get_mut::<ChunkData>(chunk).unwrap().inner.set_block(
            1,
            65,
            1,
            state("minecraft:stone"),
        );
        assert!(!use_on_block(&mut world, player, IVec3::new(1, 64, 1), 2));
        assert_eq!(block(&world, chunk, 64), "minecraft:dirt");
    }

    #[test]
    fn shovels_make_paths() {
        let (mut world, player, chunk) =
            world_with("minecraft:podzol", "minecraft:wooden_shovel", 1);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), 3));
        assert_eq!(block(&world, chunk, 64), "minecraft:grass_path");
    }

    #[test]
    fn axes_strip_wax_and_scrape() {
        for (from, to) in [
            ("minecraft:oak_log", "minecraft:stripped_oak_log"),
            ("minecraft:waxed_exposed_copper", "minecraft:exposed_copper"),
            ("minecraft:weathered_copper", "minecraft:exposed_copper"),
        ] {
            let (mut world, player, chunk) = world_with(from, "minecraft:stone_axe", 1);
            assert!(
                use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP),
                "{from}"
            );
            assert_eq!(block(&world, chunk, 64), to);
        }
        let (mut world, player, _) = world_with("minecraft:copper_block", "minecraft:stone_axe", 1);
        assert!(!use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(durability_damage(&held_stack(&world, player)), 0);
    }

    /// Waxing or scraping either half of a copper door changes both: neither
    /// pops, each keeps its own states and one honeycomb is spent.
    #[test]
    fn copper_doors_change_both_halves() {
        let registry = BlockRegistry::vanilla();
        let halves = |name: &str| {
            let door = registry.get_by_name(name).expect(name);
            let open = door
                .with_state_value(door.default_state_id, "open_bit", StateValue::Byte(1))
                .unwrap();
            [0, 1].map(|upper| {
                door.with_state_value(open, "upper_block_bit", StateValue::Byte(upper))
                    .unwrap()
            })
        };
        for (from, item, to) in [
            (
                "minecraft:copper_door",
                "minecraft:honeycomb",
                "minecraft:waxed_copper_door",
            ),
            (
                "minecraft:weathered_copper_door",
                "minecraft:honeycomb",
                "minecraft:waxed_weathered_copper_door",
            ),
            (
                "minecraft:waxed_exposed_copper_door",
                "minecraft:iron_axe",
                "minecraft:exposed_copper_door",
            ),
            (
                "minecraft:oxidized_copper_door",
                "minecraft:iron_axe",
                "minecraft:weathered_copper_door",
            ),
        ] {
            for clicked in [64, 65] {
                let honeycomb = item == "minecraft:honeycomb";
                let (mut world, player, chunk) =
                    world_with("minecraft:air", item, if honeycomb { 2 } else { 1 });
                let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
                data.inner.set_block(1, 63, 1, state("minecraft:stone"));
                for (y, half) in [64, 65].into_iter().zip(halves(from)) {
                    data.inner.set_block(1, y, 1, half);
                }
                assert!(
                    use_on_block(&mut world, player, IVec3::new(1, clicked, 1), 2),
                    "{from} at {clicked}"
                );
                let data = world.get::<ChunkData>(chunk).unwrap();
                let now = [64, 65].map(|y| data.inner.get_block(1, y, 1));
                assert_eq!(now, halves(to), "{from} at {clicked}");
                let held = held_stack(&world, player);
                let (count, damage) = if honeycomb { (1, 0) } else { (1, 1) };
                assert_eq!(held.count, count, "{from} at {clicked}");
                assert_eq!(durability_damage(&held), damage, "{from} at {clicked}");
            }
        }
    }

    #[test]
    fn flint_and_steel_sets_fire_next_to_the_face() {
        let (mut world, player, chunk) =
            world_with("minecraft:stone", "minecraft:flint_and_steel", 1);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 65), "minecraft:fire");
        let (mut world, player, chunk) =
            world_with("minecraft:soul_sand", "minecraft:fire_charge", 2);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 65), "minecraft:soul_fire");
        assert_eq!(held_stack(&world, player).count, 1);
    }

    #[test]
    fn bone_meal_grows_crops_two_to_four_stages() {
        let (mut world, player, chunk) = world_with("minecraft:wheat", "minecraft:bone_meal", 3);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        let id = world
            .get::<ChunkData>(chunk)
            .unwrap()
            .inner
            .get_block(1, 64, 1);
        let wheat = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
        let Some(StateValue::Int(growth)) = wheat.state_value(id, "growth") else {
            panic!("wheat growth");
        };
        assert!((2..=4).contains(&growth), "{growth}");
        assert_eq!(held_stack(&world, player).count, 2);
    }

    #[test]
    fn buckets_take_and_place_sources() {
        let (mut world, player, chunk) = world_with("minecraft:water", "minecraft:bucket", 2);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 64), "minecraft:air");
        assert_eq!(held_stack(&world, player).count, 1);
        let filled = world
            .get::<MainInventory>(player)
            .unwrap()
            .0
            .item(1)
            .unwrap()
            .clone();
        assert_eq!(filled.item_id(), "minecraft:water_bucket");

        let (mut world, player, chunk) = world_with("minecraft:stone", "minecraft:lava_bucket", 1);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 65), "minecraft:lava");
        assert_eq!(held_stack(&world, player).item_id(), "minecraft:bucket");
    }

    /// A water bucket on a fence fills the fence's liquid layer (BDS 1.26.51,
    /// `liquids/liquids_logged.json` `bucket_on`); an empty bucket takes it back.
    #[test]
    fn buckets_fill_and_empty_a_block_that_holds_water() {
        let layer = |world: &World| {
            let state = crate::server::game::blocks::layer_at(world, IVec3::new(1, 64, 1)).unwrap();
            BlockRegistry::vanilla()
                .get_by_runtime_id(state)
                .unwrap()
                .string_id
                .clone()
        };
        let (mut world, player, chunk) =
            world_with("minecraft:oak_fence", "minecraft:water_bucket", 1);
        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 64), "minecraft:oak_fence");
        assert_eq!(block(&world, chunk, 65), "minecraft:air");
        assert_eq!(layer(&world), "minecraft:water");
        assert_eq!(held_stack(&world, player).item_id(), "minecraft:bucket");

        assert!(use_on_block(&mut world, player, IVec3::new(1, 64, 1), UP));
        assert_eq!(block(&world, chunk, 64), "minecraft:oak_fence");
        assert_eq!(layer(&world), "minecraft:air");
        assert_eq!(
            held_stack(&world, player).item_id(),
            "minecraft:water_bucket"
        );
    }

    #[test]
    fn stripping_keeps_the_log_axis() {
        let registry = BlockRegistry::vanilla();
        let log = registry.get_by_name("minecraft:oak_log").unwrap();
        let sideways = log
            .with_state_value(log.default_state_id, "pillar_axis", StateValue::Str("x"))
            .unwrap();
        let target = registry.get_by_name("minecraft:stripped_oak_log").unwrap();
        let stripped = target.state_like(log, sideways);
        let entry = registry.get_by_runtime_id(stripped).unwrap();
        assert_eq!(entry.string_id, "minecraft:stripped_oak_log");
        assert_eq!(
            entry.state_value(stripped, "pillar_axis"),
            Some(StateValue::Str("x"))
        );
    }
}
