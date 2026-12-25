//! The server's own copy of each player's movement, as BDS 1.26.51 keeps it.
//!
//! BDS does not take a client's word for where its player is: it simulates
//! every `PlayerAuthInput` itself (`unastar_rules::movement`, the simulation
//! the measuring sweep client runs too) and judges the position the client
//! reports against its copy (`unastar_rules::movement::authority`): close
//! positions are taken, others pull the copy towards them, and far ones,
//! or ones it cannot reach, are answered with `CorrectPlayerMovePrediction`
//! carrying the copy's state after that input. The copy is the player's
//! position for everything else: its viewers, its falls, its `MOVING` flag
//! and its exhaustion.
//!
//! A server teleport (command, plugin, ender pearl, chorus fruit) leaves
//! the copy at rest at the destination; the next input is not simulated
//! and a client still reporting its old position from far away is
//! corrected there, so no input sent before the client saw the teleport can
//! undo it. A respawn places the copy at the spawn point and simulates the
//! next input from there (a client close to the spawn point is taken where
//! it is, as on joining: a configured spawn can sit inside a block). A
//! knockback is the copy's velocity from the next input on.
//!
//! **Fail safe.** The copy only judges what the simulation covers and BDS
//! runs of the sweep client confirmed; any other input is trusted ([`Trust`]).
//! That is decided in `unastar_rules::movement::server`, by one rule for every
//! trust a client can bring about: the copy simulates the input all the same,
//! and follows the client only as far as it could have come itself with the
//! blocks, boots or crawl space in question. Its velocity and ground
//! contact are bounded the same way, so a client gains nothing by reporting
//! false ones, and a knockback keeps half of the copy's velocity, not of the
//! reported one (`super::hurt`). Only flight, which the server grants, takes
//! the client at its word (up to [`MAX_TRUSTED_MOVE`], beyond it the input is
//! rejected whole). A teleport is enforced whatever the trust.
//!
//! **No faster than the time goes by.** BDS simulates every input that arrives,
//! so a client that sends more of them moves faster. Here each player may send
//! as many as the time that went by has ticks (`unastar_rules::movement::pace`);
//! one more leaves the copy where it is ([`PlayerMotion::hold`]).
//!
//! A client must never be corrected where BDS would not correct it. The
//! movement differential (`tools/movement-diff`) decides what the simulation
//! covers: what it matches BDS on bit for bit is judged.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    EnumsPlayerAuthInputPacketPayloadInputData as Flag, EnumsRewindType, PlayerInputTick, Vec2,
    Vec3,
};
use jolyne::valentine::{CorrectPlayerMovePredictionPacket, PlayerAuthInputPacket};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use unastar_rules::movement::impulse::Impulse;
use unastar_rules::movement::server::{self, Flags, Input, Motion};
use unastar_rules::movement::{
    Aabb, Among, Block, Body, Controls, Enchantments, NETWORK_OFFSET, Pose, Solid, Terrain,
};

use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{ArmourInventory, EffectType, Effects, GameMode, Position};
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::sleep::Sleeping;
use crate::entity::projectile::riptide::Riptide;
use crate::entity::riding::Riding;
use crate::entity::solid::{self, way_out};
use crate::entity::systems::physics::{border, collect_block_boxes};
use crate::entity::systems::{BlockSource, LayeredBlocks, chunk_layer};
use crate::item::ItemStack;
use crate::registry::BlockRegistry;
use crate::registry::collision;
use crate::world::ChunkManager;
use crate::world::chunk::Borders;
use crate::world::ecs::{ChunkData, world_to_chunk_coords};
use unastar_rules::ids::Enchantment;
pub use unastar_rules::movement::server::{
    Elytra, Judgement, MAX_TRUSTED_MOVE, MovementEffects, MovementGear, Situation, Trust,
};

/// The loaded chunks' blocks, for the movement system.
pub struct LoadedBlocks<'a, 'w, 's> {
    pub manager: &'a ChunkManager,
    pub chunks: &'a Query<'w, 's, &'static ChunkData>,
    pub registry: &'a BlockRegistry,
}

impl LoadedBlocks<'_, '_, '_> {
    /// The loaded chunk holding `pos`.
    fn chunk(&self, pos: IVec3) -> Option<&ChunkData> {
        let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
        self.chunks.get(self.manager.get_by_coords(cx, cz)?).ok()
    }
}

impl BlockSource for LoadedBlocks<'_, '_, '_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        Some(chunk_layer(self.chunk(pos)?, pos, 0))
    }

    fn registry(&self) -> &BlockRegistry {
        self.registry
    }

    fn borders(&self, (cx, cz): (i32, i32)) -> Option<&Borders> {
        let chunk = self.manager.get_by_coords(cx, cz)?;
        self.chunks.get(chunk).ok()?.inner.borders()
    }
}

impl LayeredBlocks for LoadedBlocks<'_, '_, '_> {
    fn second_layer_at(&self, pos: IVec3) -> Option<u32> {
        Some(chunk_layer(self.chunk(pos)?, pos, 1))
    }
}

/// What a block is to the simulation, per runtime id, and whether the
/// simulation reproduces it.
#[derive(Resource, Clone)]
pub struct MotionTable {
    blocks: Arc<[(Block, bool)]>,
}

impl MotionTable {
    pub fn new(registry: &BlockRegistry) -> Self {
        let mut blocks = Vec::new();
        for entry in registry.iter() {
            for id in entry.min_state_id..=entry.max_state_id {
                let index = id as usize;
                if blocks.len() <= index {
                    // Ids the registry does not name are not supported.
                    blocks.resize(index + 1, (Block::AIR, false));
                }
                let block = unastar_data::motion::block(id);
                blocks[index] = (block, block.confirmed());
            }
        }
        Self {
            blocks: blocks.into(),
        }
    }

    /// Whether the simulation reproduces the block `runtime_id`.
    pub fn reproduces(&self, runtime_id: u32) -> bool {
        self.get(runtime_id).1
    }

    fn get(&self, runtime_id: u32) -> (Block, bool) {
        self.blocks
            .get(runtime_id as usize)
            .copied()
            .unwrap_or((Block::AIR, false))
    }
}

/// The world as the simulation reads it: the loaded chunks' blocks, both
/// layers.
pub struct WorldTerrain<'a, B: LayeredBlocks> {
    pub blocks: &'a B,
    pub table: &'a MotionTable,
}

impl<B: LayeredBlocks> WorldTerrain<'_, B> {
    /// The highest pose there is room for at `feet` ([`server::room_at`]). `None`
    /// while the blocks there are not loaded.
    pub fn room_at(&self, feet: [f32; 3]) -> Option<Pose> {
        server::room_at(self, feet)
    }
}

/// The server's collision box of the simulation's `area`.
pub(crate) fn collision_box(area: &Aabb) -> collision::Aabb {
    collision::Aabb::new(
        DVec3::new(
            f64::from(area.min[0]),
            f64::from(area.min[1]),
            f64::from(area.min[2]),
        ),
        DVec3::new(
            f64::from(area.max[0]),
            f64::from(area.max[1]),
            f64::from(area.max[2]),
        ),
    )
}

/// The simulation's box of the server's `b`.
fn simulated(b: collision::Aabb) -> Aabb {
    Aabb {
        min: b.min.as_vec3().to_array(),
        max: b.max.as_vec3().to_array(),
    }
}

/// A terrain that knows its border blocks.
pub trait Bordered: Terrain {
    /// The columns of `chunk` with one ([`BlockSource::borders`]).
    fn borders(&self, chunk: (i32, i32)) -> Option<&Borders>;
}

impl<B: LayeredBlocks> Bordered for WorldTerrain<'_, B> {
    fn borders(&self, chunk: (i32, i32)) -> Option<&Borders> {
        self.blocks.borders(chunk)
    }
}

impl<T: Bordered> Bordered for Among<'_, T> {
    fn borders(&self, chunk: (i32, i32)) -> Option<&Borders> {
        self.terrain.borders(chunk)
    }
}

/// The world as it is to a player that border blocks stop ([`border`]).
struct Walled<'a, T> {
    terrain: &'a T,
    /// The player as the input finds it; `None` for one that they let through.
    body: Option<collision::Aabb>,
}

impl<T: Bordered> Terrain for Walled<'_, T> {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.terrain.collisions(area, out);
        if let Some(body) = &self.body {
            let area = collision_box(area);
            border::walls(
                |chunk| self.terrain.borders(chunk),
                body,
                &area,
                |wall| {
                    // A block on every level, as the simulation asks which one a box is
                    // (`Body::pushed_out`).
                    let levels = wall.min.y.floor() as i32..=wall.max.y.floor() as i32;
                    out.extend(levels.map(|level| {
                        let (low, high) = (f64::from(level), f64::from(level + 1));
                        simulated(collision::Aabb::new(
                            wall.min.with_y(low),
                            wall.max.with_y(high),
                        ))
                    }));
                },
            );
        }
    }

    fn loaded(&self, area: &Aabb) -> bool {
        self.terrain.loaded(area)
    }

    fn block(&self, pos: [i32; 3]) -> Block {
        self.terrain.block(pos)
    }

    fn confirmed(&self, pos: [i32; 3]) -> bool {
        self.terrain.confirmed(pos)
    }

    fn actors(&self, area: &Aabb, out: &mut Vec<Solid>) {
        self.terrain.actors(area, out);
    }
}

impl<B: LayeredBlocks> Terrain for WorldTerrain<'_, B> {
    fn collisions(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        let area = collision_box(area);
        let mut boxes = Vec::new();
        collect_block_boxes(self.blocks, area, &mut boxes);
        // Blocks that are not loaded add nothing (the simulation does not
        // move a body whose surroundings are not loaded).
        boxes.retain(|b| self.blocks.block_at(b.min.floor().as_ivec3()).is_some());
        out.extend(boxes.into_iter().map(simulated));
    }

    fn loaded(&self, area: &Aabb) -> bool {
        // Chunks load whole columns.
        let (min, max) = area.block_range();
        (min[0]..=max[0]).all(|x| {
            (min[2]..=max[2]).all(|z| self.blocks.block_at(IVec3::new(x, min[1], z)).is_some())
        })
    }

    fn block(&self, pos: [i32; 3]) -> Block {
        let pos = IVec3::from_array(pos);
        let Some(id) = self.blocks.block_at(pos) else {
            return Block::AIR;
        };
        let mut block = self.table.get(id).0;
        // A waterlogged block's water is in the second layer.
        if block.liquid.is_none() {
            block.liquid = self
                .blocks
                .second_layer_at(pos)
                .and_then(|id| self.table.get(id).0.liquid);
        }
        block
    }

    fn confirmed(&self, pos: [i32; 3]) -> bool {
        let pos = IVec3::from_array(pos);
        [self.blocks.block_at(pos), self.blocks.second_layer_at(pos)]
            .into_iter()
            .flatten()
            .all(|id| self.table.get(id).1)
    }
}

/// A player's movement effects as the simulation reads them (the one place
/// the authority reads the effect state).
pub fn movement_effects_of(
    effects: Option<&Effects>,
    freezing: Option<&Freezing>,
) -> MovementEffects {
    let cold = freezing.map_or(0.0, |freezing| freezing.0);
    let Some(effects) = effects else {
        return MovementEffects {
            cold,
            ..MovementEffects::default()
        };
    };
    // Levels are amplifiers: 0 is level I.
    let level = |effect| {
        effects
            .get(effect)
            .map_or(0, |effect| effect.level.saturating_add(1))
    };
    MovementEffects {
        jump_boost: level(EffectType::JUMP_BOOST),
        slow_falling: effects.has(EffectType::SLOW_FALLING),
        speed: level(EffectType::SPEED),
        slowness: level(EffectType::SLOWNESS),
        levitation: level(EffectType::LEVITATION),
        weaving: effects.has(EffectType::WEAVING),
        cold,
    }
}

/// What of `armour` changes how its player moves. (A riptide trident does not:
/// the server gives the push of a drawn one, [`PlayerMotion::riptide`].)
pub fn movement_gear_of(armour: Option<&ArmourInventory>) -> MovementGear {
    let worn = |slot: fn(&ArmourInventory) -> &ItemStack, enchantment| {
        armour.map_or(0, |armour| slot(armour).enchantment_level(enchantment))
    };
    MovementGear {
        enchantments: Enchantments {
            depth_strider: worn(ArmourInventory::boots, Enchantment::DepthStrider),
            soul_speed: worn(ArmourInventory::boots, Enchantment::SoulSpeed),
            swift_sneak: worn(ArmourInventory::leggings, Enchantment::SwiftSneak),
        },
        leather_boots: armour
            .is_some_and(|armour| armour.boots().item_id() == "minecraft:leather_boots"),
    }
}

/// The server's copy of a player's movement ([`Motion`]).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PlayerMotion {
    motion: Motion,
    /// The push a drawn riptide trident has for one input.
    pub riptide: Riptide,
    /// Border blocks let the player through. As it is with the next input.
    pub crosses_borders: bool,
}

impl Deref for PlayerMotion {
    type Target = Motion;

    fn deref(&self) -> &Motion {
        &self.motion
    }
}

impl DerefMut for PlayerMotion {
    fn deref_mut(&mut self) -> &mut Motion {
        &mut self.motion
    }
}

/// What one input did to the copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// The eye position after the input.
    pub position: DVec3,
    /// The copy's ground contact after it.
    pub on_ground: bool,
    /// The copy jumped.
    pub jumped: bool,
    /// The copy's velocity after it.
    pub velocity: DVec3,
    /// The correction to send.
    pub correction: Option<CorrectPlayerMovePredictionPacket>,
    pub judgement: Judgement,
    /// How fast, up or down, the copy came into the input, if it glided through it.
    pub glide: Option<f64>,
    /// The copy took a knockback the server gave a while ago.
    pub late_push: bool,
}

impl Outcome {
    /// An input of a player without a copy (no world to simulate in): the
    /// reported position and ground contact.
    pub fn reported(input: &PlayerAuthInputPacket) -> Self {
        let has = |flag| input.input_data.contains(&flag);
        Self {
            position: DVec3::new(
                f64::from(input.position.x),
                f64::from(input.position.y),
                f64::from(input.position.z),
            ),
            on_ground: has(Flag::Verticalcollision),
            jumped: has(Flag::Startjumping),
            // As far as a flying client's is taken, which has no copy to hold
            // it against either.
            velocity: DVec3::new(
                f64::from(input.pos_delta.x),
                f64::from(input.pos_delta.y),
                f64::from(input.pos_delta.z),
            )
            .clamp(DVec3::splat(-4.0), DVec3::splat(4.0)),
            correction: None,
            judgement: Judgement::Trusted(Trust::Unsimulated),
            glide: None,
            late_push: false,
        }
    }
}

/// The way from `from` to `to`.
fn offset(from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|axis| to[axis] - from[axis])
}

/// The server's `Position` (the eyes, [`PLAYER_EYE_HEIGHT`] above the feet)
/// of feet `feet`.
fn eyes(feet: [f32; 3]) -> DVec3 {
    DVec3::new(
        f64::from(feet[0]),
        f64::from(feet[1]) + PLAYER_EYE_HEIGHT,
        f64::from(feet[2]),
    )
}

/// The feet of a server `Position`.
fn feet_of(eye: DVec3) -> [f32; 3] {
    [
        eye.x as f32,
        (eye.y - PLAYER_EYE_HEIGHT) as f32,
        eye.z as f32,
    ]
}

/// The feet of a server `Position` the copy is put at, or `None` for one that
/// is no place, which leaves the copy where it is.
fn place_of(eye: DVec3) -> Option<[f32; 3]> {
    // As the copy keeps it: a large `f64` is no `f32`.
    if !eye.as_vec3().is_finite() {
        tracing::error!(
            ?eye,
            "A player was put at no place; its copy stays where it is"
        );
        return None;
    }
    Some(feet_of(eye))
}

/// The feet of a position a client reports: its wire position, 1.62001
/// above the feet in every pose.
fn feet_of_reported(position: &Vec3) -> [f32; 3] {
    [position.x, position.y - NETWORK_OFFSET, position.z]
}

/// The controls an input reports: move vector as pressed (x strafe, y
/// forward), rotation, and the jump, sneak and sprint keys. The sprint is what the
/// client says it does (`Sprinting`): BDS starts one by that flag, and neither by
/// the held key nor by `StartSprinting` alone (1.26.51, `sprint_never_claimed`,
/// `diagonal_key_only_*`).
pub fn controls(input: &PlayerAuthInputPacket) -> Controls {
    let has = |flag| input.input_data.contains(&flag);
    Controls {
        forward: input.move_vector.y,
        strafe: input.move_vector.x,
        yaw: input.player_rotation.y,
        pitch: input.player_rotation.x,
        jump: has(Flag::Jumping),
        sneak: has(Flag::Sneaking),
        sprint: has(Flag::Sprinting),
    }
}

/// An input as the copy reads it.
fn read(input: &PlayerAuthInputPacket) -> Input {
    let has = |flag| input.input_data.contains(&flag);
    Input {
        feet: feet_of_reported(&input.position),
        velocity: [input.pos_delta.x, input.pos_delta.y, input.pos_delta.z],
        controls: controls(input),
        flags: Flags {
            vertical_collision: has(Flag::Verticalcollision),
            horizontal_collision: has(Flag::Horizontalcollision),
            sprinting: has(Flag::Sprinting),
            start_jumping: has(Flag::Startjumping),
            start_swimming: has(Flag::Startswimming),
            stop_swimming: has(Flag::Stopswimming),
            start_gliding: has(Flag::Startgliding),
            stop_gliding: has(Flag::Stopgliding),
        },
    }
}

/// The players something else than their own inputs can move, with the box of each: not
/// one that rides, sleeps, is dead or passes through blocks.
pub(crate) fn movable_players(world: &mut World) -> Vec<(Entity, collision::Aabb)> {
    let mut players = world.query_filtered::<
        (Entity, &PlayerMotion, Option<&GameMode>),
        (Without<Riding>, Without<Sleeping>, Without<Dead>),
    >();
    players
        .iter(world)
        .filter(|(.., mode)| *mode != Some(&GameMode::Spectator))
        .map(|(player, motion, _)| (player, collision_box(&motion.body.aabb())))
        .collect()
}

/// Something moves `player` by `by` in the server's own tick, as far as there is room for
/// it, and has it fly on at `thrown`: a piston, or the lid of a shulker or of its box.
/// BDS 1.26.51 moves its own copy of the player as any other actor, whatever the client
/// says ([`Motion::moved`]).
pub(crate) fn move_player(world: &mut World, player: Entity, by: DVec3, thrown: Option<DVec3>) {
    let Some((body, crosses)) = world
        .get::<PlayerMotion>(player)
        .map(|motion| (motion.body, motion.crosses_borders))
    else {
        return;
    };
    let others = solid::in_the_way(world, &body, by);
    let room = solid::room(world, collision_box(&body.aabb()), by, &others, crosses);
    let Some(mut motion) = world.get_mut::<PlayerMotion>(player) else {
        return;
    };
    let thrown = thrown.map(|speed| speed.as_vec3().to_array());
    motion.moved(room.as_vec3().to_array(), thrown);
    let eye = eyes(motion.body.feet);
    if let Some(mut position) = world.get_mut::<Position>(player) {
        position.0 = eye;
    }
}

/// Pushes the players in `filled`, which a lid just filled along `step`, out of it that
/// way.
pub(crate) fn push_players_out(world: &mut World, filled: &Aabb, step: DVec3) {
    let filled = collision_box(filled);
    for (player, body) in movable_players(world) {
        if filled.intersects(&body) {
            let way = way_out(&body, &filled, step);
            move_player(world, player, way, None);
        }
    }
}

impl PlayerMotion {
    /// A player that joined at `eye`, at rest.
    pub fn spawned(eye: DVec3) -> Self {
        Self {
            motion: Motion::spawned(feet_of(eye)),
            riptide: Riptide::default(),
            crosses_borders: false,
        }
    }

    /// The server moved the player to `eye` (a teleport): the next input
    /// rests there and is judged against it.
    pub fn teleported(&mut self, eye: DVec3) {
        if let Some(feet) = place_of(eye) {
            self.riptide.disarm();
            self.motion.teleported(feet);
        }
    }

    /// The player is put at `eye` at rest without a teleport: the next input
    /// is simulated from there.
    pub fn placed(&mut self, eye: DVec3) {
        if let Some(feet) = place_of(eye) {
            self.riptide.disarm();
            self.motion.placed(feet);
        }
    }

    /// The player respawned at `eye` ([`Motion::respawned`]).
    pub fn respawned(&mut self, eye: DVec3) {
        if let Some(feet) = place_of(eye) {
            self.riptide.disarm();
            self.motion.respawned(feet);
        }
    }

    /// The server gives the player a velocity ([`Motion::give`]): what is not a
    /// teleport and moves a player comes through here, worked out by the server
    /// and never from what its client reports.
    pub fn give(&mut self, impulse: Impulse) {
        if !impulse.is_finite() {
            tracing::error!(?impulse, "An impulse that is not finite is ignored");
            return;
        }
        self.motion.give(impulse);
    }

    /// `input` starts a riptide spin: the push of the drawn trident, if there is one,
    /// goes on top of the copy's own velocity.
    fn start_spin(&mut self, input: &PlayerAuthInputPacket) {
        let look = &input.player_rotation;
        if input.input_data.contains(&Flag::Startspinattack)
            && let Some(push) = self.riptide.launch(look.y, look.x)
        {
            let own = self.next_velocity();
            self.give(Impulse::To([0, 1, 2].map(|axis| own[axis] + push[axis])));
        }
    }

    /// The player's velocity becomes `velocity` ([`Impulse::To`]): a knockback, a
    /// burst, a throw. `super::hurt` works it out and tells the client.
    pub fn pushed(&mut self, velocity: DVec3) {
        self.give(Impulse::To(velocity.as_vec3().to_array()));
    }

    /// One input, in `situation` ([`Motion::input`]). `None` when it is
    /// rejected whole.
    pub fn input(
        &mut self,
        input: &PlayerAuthInputPacket,
        terrain: &impl Bordered,
        situation: &Situation,
    ) -> Option<Outcome> {
        let tick = input.client_tick.inputtick;
        self.start_spin(input);
        let before = self.body;
        let read = read(input);
        let terrain = Walled {
            terrain,
            body: (!self.crosses_borders).then(|| collision_box(&before.aabb())),
        };
        // Flight is not simulated, and a client is believed by a little: no input ends
        // through a border block or deeper in one, whatever it is taken for.
        let borders = |chunk| terrain.terrain.borders(chunk);
        // Farther than it is believed, a claim leads nowhere (nor does one of no number).
        let way = DVec3::from_array(offset(before.feet, read.feet).map(f64::from));
        let way = if way.length_squared() <= f64::from(MAX_TRUSTED_MOVE * MAX_TRUSTED_MOVE) {
            way
        } else {
            DVec3::ZERO
        };
        let kept = terrain
            .body
            .filter(|body| border::near(borders, &body.expand_towards(way).inflate(DVec3::ONE)))
            .map(|body| (body, self.motion.clone()));
        let mut taken = self.motion.input(&read, &terrain, situation);
        if let Some((body, kept)) = kept {
            let by = DVec3::from_array(offset(before.feet, self.body.feet).map(f64::from));
            if border::stops(borders, body, by) {
                self.motion = kept;
                taken = self.motion.hold(&read);
            }
        }
        if taken.not_finite {
            tracing::error!(
                tick,
                ?before,
                controls = ?controls(input),
                body = ?self.body,
                "The movement simulation gave no finite position or velocity; \
                 the player's copy keeps its last one"
            );
        }
        match taken.judgement {
            Judgement::Refused(_) => return None,
            Judgement::Trusted(trust) => {
                tracing::trace!(trust = ?trust, tick, "Trusted PlayerAuthInput");
            }
            Judgement::Judged(_) => {}
        }
        Some(self.outcome(&taken, tick))
    }

    /// An input the player has no time left for ([`Motion::hold`]): the copy
    /// stays, and a client that says it is elsewhere is corrected. A spin it starts
    /// pushes the next one that is played: the client says so once.
    pub fn hold(&mut self, input: &PlayerAuthInputPacket) -> Outcome {
        self.start_spin(input);
        let held = self.motion.hold(&read(input));
        self.outcome(&held, input.client_tick.inputtick)
    }

    /// What `taken` says of the copy after input `tick`, as the server has it.
    fn outcome(&self, taken: &server::Outcome, tick: u64) -> Outcome {
        Outcome {
            position: eyes(taken.feet),
            on_ground: taken.on_ground,
            jumped: taken.jumped,
            velocity: DVec3::from_array(taken.velocity.map(f64::from)),
            correction: taken
                .correction
                .map(|velocity| correction_packet(&self.body, velocity, tick)),
            judgement: taken.judgement,
            glide: taken.glide.map(f64::from),
            late_push: taken.late_push,
        }
    }
}

/// BDS's correction: the copy's eye position, its velocity after the input
/// and its ground contact, for input `tick`.
fn correction_packet(
    body: &Body,
    velocity: [f32; 3],
    tick: u64,
) -> CorrectPlayerMovePredictionPacket {
    let [x, y, z] = body.network_position();
    CorrectPlayerMovePredictionPacket {
        prediction_type: EnumsRewindType::Player,
        pos: Vec3 { x, y, z },
        pos_delta: Vec3 {
            x: velocity[0],
            y: velocity[1],
            z: velocity[2],
        },
        rotation: Vec2 { x: 0.0, y: 0.0 },
        vehicle_angular_velocity: None,
        on_ground: body.on_ground,
        tick: PlayerInputTick { inputtick: tick },
    }
}
