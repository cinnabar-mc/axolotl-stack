//! Bounded, synchronous land navigation over the physics collision geometry.
//!
//! This is a conservative geometric search, not a reproduction of native goal
//! timing. Nodes lie at actual shape-top heights in the middle of the columns
//! a body covers ([`lattice`]): at column centres for a body less than a block
//! wide, at block edges for one of one to two blocks, as BDS's mobs walk. The
//! exact start is a node too ([`Search::footing`]: for a body that hangs over a
//! ledge, the ground it rests on), and the exact goal of a body with nodes at
//! column centres; a wider one goes to a node beside it. Edges lead to the
//! four side nodes and to the four diagonal ones between two sides that are
//! walkable without climbing; they use a lift / horizontal sweep / settle
//! corridor and do not cut corners, cross unsupported gaps, swim, fly, or
//! predict a ballistic jump. Open nodes are expanded by the distance walked plus
//! [`PATH_ESTIMATE_WEIGHT`](crate::entity::mob::constants::PATH_ESTIMATE_WEIGHT) times the straight distance left, so paths head
//! straight for the goal, along diagonals where it lies off a block axis, as
//! BDS paths do. A state whose collision the caller waives
//! ([`WalkBlockRole::Collides`], a door the mob opens or breaks) is crossed as
//! if it were empty. Move control must execute the returned step/jump
//! transitions and replan when the world changes.
//!
//! Runtime-state permissions are supplied by the caller, normally as indexed
//! tables compiled from actor navigation policy. This module performs no block
//! name/property lookup of its own. The shared `collision_state` helper uses
//! immutable startup-resolved connection facts and numeric state transitions;
//! permissions are asked for the state it returns, so both halves of a door
//! are open or closed together.
//!
//! Scaffolding, and powder snow for a body that stands on it, carry a body on
//! their top but let it through from inside, as the physics step does
//! (`systems::physics::contact`): such a top supports a node and blocks no
//! corridor, and so does the surface of lava for a body that walks on it.
//! Ladders and vines are not climbed deliberately: public references say no
//! mob seeks them out, and a mob walking into one climbs by its physics.

pub(crate) mod swim;

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use glam::{DVec3, IVec3};

use super::components::PhysicsBody;
use super::systems::physics::BlockSource;
use super::systems::physics::contact::standing_top;
use crate::registry::collision::{Aabb, block_collision_boxes, collision_state};

const EPSILON: f64 = 1.0e-7;

/// How far from the block edges, on both axes, the nodes of a body `width`
/// blocks wide lie: in the middle of the `⌊width + 1⌋` columns it covers.
///
/// BDS 1.26.51's spiders and grown polar bears (1.4 wide) walk along whole
/// coordinates and stop on them, its cave spiders and cubs (0.7) on halves.
pub(crate) fn lattice(width: f64) -> f64 {
    ((width + 1.0).floor() * 0.5).fract()
}

/// The columns along one axis that touch the coordinate `at`: two on a block
/// edge.
fn touching(at: f64) -> std::ops::RangeInclusive<i32> {
    at.ceil() as i32 - 1..=at.floor() as i32
}

/// Why a runtime state is being checked. A support state can be dangerous even
/// though its collision box only touches, rather than intersects, the body.
/// `Collides` asks whether the state's collision shape counts at all; `false`
/// makes the search pass through it (no obstruction, no support).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkBlockRole {
    Occupied,
    Support,
    Collides,
}

/// Feet positions are exact, supported world positions, not block coordinates.
/// Range bounds the Chebyshev distance of node feet and lift apexes from start.
/// `node_budget` bounds retained search nodes, including start, not elapsed time.
/// The exact-goal connector does not consume a retained node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WalkPathRequest {
    pub start: DVec3,
    pub goal: DVec3,
    pub max_range: f64,
    pub node_budget: usize,
    /// Additional caller restriction; also capped by `PhysicsBody::step_height`.
    pub step_height: f64,
    /// Available vertical jump lift; zero disables jumps. Horizontal gap jumps
    /// are deliberately unsupported. This is a geometric capability, not speed
    /// or a promise that a particular controller's jump impulse can execute it.
    pub jump_height: f64,
    pub max_drop: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkPathOutcome {
    Found,
    /// No route in this bounded, conservative column-centre graph. Also used
    /// for invalid/nonfinite inputs or an unsupported/obstructed exact endpoint.
    Unreachable,
    /// A valid unvisited node could not be retained under the node budget and
    /// the retained graph contained no route. No partial route is published.
    BudgetExceeded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkMovement {
    Walk,
    Step,
    Jump,
    Drop,
    /// Swimming toward the waypoint (`navigation::swim`).
    Swim,
    /// Flying toward the waypoint (`mob::ai::flight`).
    Fly,
}

/// One supported destination. For the edge from the preceding point, a clear
/// corridor was checked by lifting at the preceding feet by `lift_height`,
/// translating horizontally, then settling vertically to `feet`. Thus an
/// ascending edge is NOT a straight-line interpolation through the step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WalkWaypoint {
    pub feet: DVec3,
    pub movement: WalkMovement,
    pub lift_height: f64,
}

/// Caller-owned output. Includes exact start and goal on success; is empty on
/// every failure. Clearing or performing another search retains its capacity.
#[derive(Debug, Default)]
pub(crate) struct WalkNavigation {
    pub waypoints: Vec<WalkWaypoint>,
    /// The goal a walk was searched for: a body with its nodes at block edges
    /// ends beside it. `None` when the last waypoint is all there is to know.
    asked: Option<DVec3>,
}

impl WalkNavigation {
    #[cfg(test)]
    pub fn new(waypoints: Vec<WalkWaypoint>) -> Self {
        Self {
            waypoints,
            asked: None,
        }
    }

    pub fn clear(&mut self) {
        self.waypoints.clear();
        self.asked = None;
    }

    /// Where the path leads to. Ask this, not the last waypoint, for the block
    /// a mob is sent to.
    pub fn goal(&self) -> Option<DVec3> {
        self.asked
            .or_else(|| self.waypoints.last().map(|end| end.feet))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct NodeKey([u64; 3]);

impl NodeKey {
    fn new(feet: DVec3) -> Self {
        // Canonicalise signed zero so an exact start cannot create a duplicate.
        Self(
            feet.to_array()
                .map(|v| if v == 0.0 { 0 } else { v.to_bits() }),
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct Node {
    point: WalkWaypoint,
    parent: Option<usize>,
    /// Distance walked from the start along the parent chain.
    cost: f64,
    /// Expanded; its cost is final.
    closed: bool,
}

/// An open node in the search frontier: the lowest `estimate` pops first,
/// equal estimates in push order.
#[derive(Debug, Clone, Copy)]
struct Open {
    estimate: f64,
    order: usize,
    node: usize,
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // `BinaryHeap` pops the greatest: reverse both keys.
        other
            .estimate
            .total_cmp(&self.estimate)
            .then(other.order.cmp(&self.order))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Open {}

/// Columns searched around a node's column: its own (so an off-centre exact
/// start joins the lattice without snapping through geometry), the four
/// sides, then the four diagonals.
const NEIGHBOURS: [(i32, i32); 9] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (-1, 0),
    (0, -1),
    (1, 1),
    (-1, 1),
    (-1, -1),
    (1, -1),
];
/// The two sides (indices into the four sides of [`NEIGHBOURS`]) between
/// which each diagonal lies.
const DIAGONAL_SIDES: [(usize, usize); 4] = [(0, 1), (2, 1), (2, 3), (0, 3)];

#[derive(Debug, Clone, Copy)]
struct CachedBlock {
    first: usize,
    count: usize,
    /// Boxes after the `count` collision boxes that carry a body on their
    /// top and block nothing ([`standing_top`]).
    tops: usize,
    occupied_allowed: bool,
    support_allowed: bool,
}

/// Reused across searches, but not across simultaneous searches. The geometry
/// cache is cleared at search entry so block edits and permission changes take
/// effect immediately. Nodes, the node index, the frontier, native boxes and
/// interval work buffers use retained storage; there is no owned allocation
/// per node/edge.
#[derive(Debug, Default)]
pub(crate) struct NavigationScratch {
    nodes: Vec<Node>,
    index: HashMap<NodeKey, usize>,
    open: BinaryHeap<Open>,
    blocks: HashMap<IVec3, CachedBlock>,
    boxes: Vec<Aabb>,
    local_boxes: Vec<Aabb>,
    heights: Vec<f64>,
    intervals: Vec<(f64, f64)>,
    /// The nodes the last request kept, all its searches together
    /// (`mob::ai::path::find_path`).
    pub spent: usize,
}

impl NavigationScratch {
    /// The nodes the last search kept.
    pub fn nodes_kept(&self) -> usize {
        self.nodes.len()
    }
}

/// Search an eight-connected walking graph best first: an open node's
/// estimate is the distance walked to it plus
/// [`PATH_ESTIMATE_WEIGHT`](crate::entity::mob::constants::PATH_ESTIMATE_WEIGHT) times
/// its straight distance to the goal; equal estimates expand in discovery
/// order, so results are deterministic. A diagonal is only taken between two
/// sides that are themselves reachable without climbing. The predicate must
/// be a pure decision on a typed runtime ID and role; air must be permitted
/// as `Occupied` for ordinary land movement. Unloaded and unknown states are
/// always forbidden, regardless of the predicate.
///
/// A body with its nodes at block edges heads for the node beside the goal
/// ([`Search::goal_node`]), not for the exact goal. One that rests on a block
/// with its centre past the edge starts from the edge ([`Search::footing`]).
///
/// Native shape tops provide partial-height support. Body width/height apply
/// to every swept corridor, including endpoint connectors. Centre-line support
/// must cover the entire edge (at endpoint heights or between them); forbidden
/// support touching the swept footprint also rejects the edge conservatively.
/// [`find_weighed_path`] where a step costs its length only.
#[cfg(test)]
pub(crate) fn find_walk_path(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    request: WalkPathRequest,
    scratch: &mut NavigationScratch,
    output: &mut WalkNavigation,
    permitted: impl Fn(u32, WalkBlockRole) -> bool,
) -> WalkPathOutcome {
    let weight = crate::entity::mob::constants::PATH_ESTIMATE_WEIGHT;
    let ahead = |feet: DVec3, goal: DVec3| weight * feet.distance(goal);
    let weigh = |_: DVec3, _: WalkMovement| 0.0;
    find_weighed_path(
        blocks, body, request, scratch, output, permitted, weigh, ahead,
    )
}

/// A valid geometric route is required even when start and goal share a cell.
/// No nearest-reachable target or unchecked straight-line fallback is returned.
/// A step to some feet costs its length and what `weigh` adds for it, zero or
/// more; `ahead` guesses what the rest of the way costs from some feet to the
/// node searched for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_weighed_path(
    blocks: &impl BlockSource,
    body: &PhysicsBody,
    request: WalkPathRequest,
    scratch: &mut NavigationScratch,
    output: &mut WalkNavigation,
    permitted: impl Fn(u32, WalkBlockRole) -> bool,
    weigh: impl Fn(DVec3, WalkMovement) -> f64,
    ahead: impl Fn(DVec3, DVec3) -> f64,
) -> WalkPathOutcome {
    output.clear();
    scratch.nodes.clear();
    scratch.index.clear();
    scratch.open.clear();
    scratch.blocks.clear();
    scratch.boxes.clear();
    scratch.local_boxes.clear();
    scratch.heights.clear();
    scratch.intervals.clear();
    if !valid_request(body, request) {
        return WalkPathOutcome::Unreachable;
    }
    let mut search = Search {
        blocks,
        body,
        request,
        lattice: lattice(body.width),
        scratch,
        permitted,
    };
    let Some(start) = search.footing(request.start) else {
        return WalkPathOutcome::Unreachable;
    };
    search.request.start = start;
    let asked = request.goal;
    let request = WalkPathRequest {
        start,
        goal: search.goal_node(asked),
        ..request
    };
    if !search.in_range(request.goal) || !search.standable(request.goal) {
        return WalkPathOutcome::Unreachable;
    }
    if request.node_budget == 0 {
        return WalkPathOutcome::BudgetExceeded;
    }
    search.scratch.nodes.reserve(request.node_budget);
    search.scratch.index.reserve(request.node_budget);
    search.scratch.nodes.push(Node {
        point: WalkWaypoint {
            feet: request.start,
            movement: WalkMovement::Walk,
            lift_height: 0.0,
        },
        parent: None,
        cost: 0.0,
        closed: false,
    });
    search.scratch.index.insert(NodeKey::new(request.start), 0);
    search.scratch.open.push(Open {
        estimate: 0.0,
        order: 0,
        node: 0,
    });
    let mut pushed = 1;
    let mut exhausted = false;
    while let Some(Open { node: cursor, .. }) = search.scratch.open.pop() {
        if search.scratch.nodes[cursor].closed {
            // A stale entry of a node reached again more cheaply.
            continue;
        }
        search.scratch.nodes[cursor].closed = true;
        let from = search.scratch.nodes[cursor].point.feet;
        let walked = search.scratch.nodes[cursor].cost;
        // An exact-goal connector is an ordinary fully checked edge, not a
        // fallback. Restrict its horizontal reach to a neighbouring column.
        if (from.x - request.goal.x).abs() <= 1.5
            && (from.z - request.goal.z).abs() <= 1.5
            && let Some(goal) = search.edge(from, request.goal)
        {
            let mut length = usize::from(from != request.goal);
            let mut parent = Some(cursor);
            while let Some(index) = parent {
                length += 1;
                parent = search.scratch.nodes[index].parent;
            }
            output.waypoints.reserve(length);
            let mut parent = Some(cursor);
            while let Some(index) = parent {
                let node = search.scratch.nodes[index];
                output.waypoints.push(node.point);
                parent = node.parent;
            }
            output.waypoints.reverse();
            if from != request.goal {
                output.waypoints.push(goal);
            }
            output.asked = Some(asked);
            return WalkPathOutcome::Found;
        }
        let column = from.floor().as_ivec3();
        // Whether each side has an edge that does not climb.
        let mut level_sides = [false; 4];
        for (n, (dx, dz)) in NEIGHBOURS.into_iter().enumerate() {
            let side = n.checked_sub(1).filter(|&side| side < 4);
            if let Some((a, b)) = n.checked_sub(5).map(|d| DIAGONAL_SIDES[d])
                && !(level_sides[a] && level_sides[b])
            {
                continue;
            }
            let x = f64::from(column.x + dx) + search.lattice;
            let z = f64::from(column.z + dz) + search.lattice;
            search.candidate_heights(x, z, from.y);
            for i in 0..search.scratch.heights.len() {
                let to = DVec3::new(x, search.scratch.heights[i], z);
                if !search.in_range(to) {
                    continue;
                }
                let known = search.scratch.index.get(&NodeKey::new(to)).copied();
                let closed = known.is_some_and(|k| search.scratch.nodes[k].closed);
                // A closed side still decides whether its diagonals are open.
                if closed && side.is_none() {
                    continue;
                }
                let Some(point) = search.edge(from, to) else {
                    continue;
                };
                if let Some(side) = side
                    && to.y <= from.y + EPSILON
                {
                    level_sides[side] = true;
                }
                if closed {
                    continue;
                }
                let cost = walked + from.distance(to) + weigh(to, point.movement);
                let node = match known {
                    Some(k) if cost + EPSILON < search.scratch.nodes[k].cost => {
                        let node = &mut search.scratch.nodes[k];
                        node.point = point;
                        node.parent = Some(cursor);
                        node.cost = cost;
                        k
                    }
                    Some(_) => continue,
                    None if search.scratch.nodes.len() == request.node_budget => {
                        exhausted = true;
                        continue;
                    }
                    None => {
                        let k = search.scratch.nodes.len();
                        search.scratch.nodes.push(Node {
                            point,
                            parent: Some(cursor),
                            cost,
                            closed: false,
                        });
                        search.scratch.index.insert(NodeKey::new(to), k);
                        k
                    }
                };
                search.scratch.open.push(Open {
                    estimate: cost + ahead(to, request.goal),
                    order: pushed,
                    node,
                });
                pushed += 1;
            }
        }
    }
    if exhausted {
        WalkPathOutcome::BudgetExceeded
    } else {
        WalkPathOutcome::Unreachable
    }
}

fn valid_request(body: &PhysicsBody, r: WalkPathRequest) -> bool {
    if !r.start.is_finite()
        || !r.goal.is_finite()
        || !body.width.is_finite()
        || !body.height.is_finite()
        || body.width <= 0.0
        || body.height <= 0.0
        || ![
            r.max_range,
            r.step_height,
            r.jump_height,
            r.max_drop,
            body.step_height,
        ]
        .into_iter()
        .all(|n| n.is_finite() && n >= 0.0)
    {
        return false;
    }
    // Leave room for the body and the extra native fence/wall layer before
    // converting query bounds to i32 block coordinates.
    let margin = r.max_range + body.width + body.height + 4.0;
    let limit = f64::from(i32::MAX) - margin;
    limit > 0.0 && r.start.abs().max_element() < limit && r.goal.abs().max_element() < limit
}

struct Search<'a, B, P> {
    blocks: &'a B,
    body: &'a PhysicsBody,
    request: WalkPathRequest,
    /// Where the body's nodes lie ([`lattice`]).
    lattice: f64,
    scratch: &'a mut NavigationScratch,
    permitted: P,
}

impl<B: BlockSource, P: Fn(u32, WalkBlockRole) -> bool> Search<'_, B, P> {
    fn in_range(&self, feet: DVec3) -> bool {
        (feet - self.request.start).abs().max_element() <= self.request.max_range + EPSILON
    }

    /// The node a body goes to for `goal`. With nodes at block edges it is the
    /// far corner of the goal's column, as BDS's polar bears stop at (1, 1)
    /// for a player at (0.5, 0.5), or the first other corner the body can
    /// stand on.
    fn goal_node(&mut self, goal: DVec3) -> DVec3 {
        if self.lattice > 0.25 {
            return goal;
        }
        let column = goal.floor();
        [(1.0, 1.0), (0.0, 1.0), (1.0, 0.0), (0.0, 0.0)]
            .into_iter()
            .map(|(dx, dz)| DVec3::new(column.x + dx, goal.y, column.z + dz))
            .find(|node| self.in_range(*node) && self.standable(*node))
            .unwrap_or(goal)
    }

    /// Where a body at `feet` starts from: from there, if there is ground
    /// under its centre. One that hangs over a ledge rests on it all the same
    /// (mobs come to rest like that, and are pushed there), and starts from the
    /// nearest ground under its box that it can get to. `None` for a body that
    /// rests on nothing or has no room.
    fn footing(&mut self, feet: DVec3) -> Option<DVec3> {
        let body = self.body_box(feet);
        if !self.clear_area(body) {
            return None;
        }
        if self.supported_segment(feet, feet) {
            return Some(feet);
        }
        let min = body.min.floor().as_ivec3();
        let max = (body.max.ceil() - DVec3::ONE).as_ivec3();
        let mut nearest = None;
        // From fences and walls, which reach above their block, upwards.
        for y in min.y - 2..=min.y {
            for x in min.x..=max.x {
                for z in min.z..=max.z {
                    let cached = self.cached_block(IVec3::new(x, y, z));
                    for i in cached.first..cached.first + cached.count + cached.tops {
                        let shape = self.scratch.boxes[i];
                        if (shape.max.y - feet.y).abs() > EPSILON
                            || shape.min.x >= body.max.x
                            || shape.max.x <= body.min.x
                            || shape.min.z >= body.max.z
                            || shape.max.z <= body.min.z
                        {
                            continue;
                        }
                        let to = DVec3::new(
                            feet.x.clamp(shape.min.x, shape.max.x),
                            feet.y,
                            feet.z.clamp(shape.min.z, shape.max.z),
                        );
                        let far = feet.distance_squared(to);
                        if nearest.is_none_or(|(best, _)| far < best)
                            && self.clear_area(body.expand_towards(to - feet))
                            && self.supported_segment(to, to)
                        {
                            nearest = Some((far, to));
                        }
                    }
                }
            }
        }
        nearest.map(|(_, to)| to)
    }

    fn body_box(&self, feet: DVec3) -> Aabb {
        Aabb::from_feet(feet, self.body.width, self.body.height)
    }

    fn cached_block(&mut self, pos: IVec3) -> CachedBlock {
        if let Some(cached) = self.scratch.blocks.get(&pos) {
            return *cached;
        }
        let state = self
            .blocks
            .block_at(pos)
            .filter(|id| self.blocks.registry().get_by_runtime_id(*id).is_some())
            .map(|id| {
                collision_state(self.blocks.registry(), pos, id, |p| self.blocks.block_at(p))
            });
        self.scratch.local_boxes.clear();
        match state {
            Some(state) if (self.permitted)(state, WalkBlockRole::Collides) => {
                block_collision_boxes(state, &mut self.scratch.local_boxes);
            }
            Some(_) => {}
            None => self
                .scratch
                .local_boxes
                .push(Aabb::new(DVec3::ZERO, DVec3::ONE)),
        }
        let count = self.scratch.local_boxes.len();
        if let Some(top) = state.and_then(|state| standing_top(self.blocks, pos, state, self.body))
        {
            self.scratch
                .local_boxes
                .push(Aabb::new(DVec3::Y * top, DVec3::new(1.0, top, 1.0)));
        }
        let cached = CachedBlock {
            first: self.scratch.boxes.len(),
            count,
            tops: self.scratch.local_boxes.len() - count,
            occupied_allowed: state.is_some_and(|id| (self.permitted)(id, WalkBlockRole::Occupied)),
            support_allowed: state.is_some_and(|id| (self.permitted)(id, WalkBlockRole::Support)),
        };
        self.scratch.boxes.extend(
            self.scratch
                .local_boxes
                .iter()
                .map(|shape| shape.offset(pos.as_dvec3())),
        );
        self.scratch.blocks.insert(pos, cached);
        cached
    }

    fn clear_area(&mut self, area: Aabb) -> bool {
        let min = area.min.floor().as_ivec3();
        let max = (area.max.ceil() - DVec3::ONE).as_ivec3();
        // Match physics' extra lower layer for fences/walls extending above
        // their owning voxel. Permissions concern positive voxel overlap only.
        for y in (min.y - 1)..=max.y {
            for x in min.x..=max.x {
                for z in min.z..=max.z {
                    let pos = IVec3::new(x, y, z);
                    let cached = self.cached_block(pos);
                    let voxel = Aabb::new(pos.as_dvec3(), pos.as_dvec3() + DVec3::ONE);
                    if voxel.intersects(&area) && !cached.occupied_allowed {
                        return false;
                    }
                    for i in cached.first..cached.first + cached.count {
                        if self.scratch.boxes[i].intersects(&area) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    fn standable(&mut self, feet: DVec3) -> bool {
        if !self.clear_area(self.body_box(feet)) {
            return false;
        }
        self.supported_segment(feet, feet)
    }

    fn candidate_heights(&mut self, x: f64, z: f64, from_y: f64) {
        self.scratch.heights.clear();
        let lower =
            (from_y - self.request.max_drop).max(self.request.start.y - self.request.max_range);
        let upper = (from_y
            + self
                .request
                .step_height
                .min(self.body.step_height)
                .max(self.request.jump_height))
        .min(self.request.start.y + self.request.max_range);
        for y in (lower.floor() as i32 - 2)..=upper.floor() as i32 {
            for (bx, bz) in touching(x).flat_map(|bx| touching(z).map(move |bz| (bx, bz))) {
                let cached = self.cached_block(IVec3::new(bx, y, bz));
                if !cached.support_allowed {
                    continue;
                }
                for i in cached.first..cached.first + cached.count + cached.tops {
                    let shape = self.scratch.boxes[i];
                    if shape.min.x <= x
                        && x <= shape.max.x
                        && shape.min.z <= z
                        && z <= shape.max.z
                        && lower - EPSILON <= shape.max.y
                        && shape.max.y <= upper + EPSILON
                    {
                        self.scratch.heights.push(shape.max.y);
                    }
                }
            }
        }
        self.scratch.heights.sort_by(f64::total_cmp);
        self.scratch
            .heights
            .dedup_by(|a, b| (*a - *b).abs() <= EPSILON);
    }

    fn edge(&mut self, from: DVec3, to: DVec3) -> Option<WalkWaypoint> {
        let dy = to.y - from.y;
        let step = self.request.step_height.min(self.body.step_height);
        let (movement, lift_height) = if dy > EPSILON {
            if dy <= step + EPSILON {
                (WalkMovement::Step, dy)
            } else if dy <= self.request.jump_height + EPSILON {
                (WalkMovement::Jump, self.request.jump_height)
            } else {
                return None;
            }
        } else if dy < -EPSILON {
            if -dy > self.request.max_drop + EPSILON {
                return None;
            }
            (WalkMovement::Drop, 0.0)
        } else {
            (WalkMovement::Walk, dy.max(0.0))
        };
        let raised = from + DVec3::Y * lift_height;
        let across = DVec3::new(to.x, raised.y, to.z);
        if !self.in_range(to)
            || !self.in_range(raised)
            || !self.standable(to)
            || !self.clear_area(self.body_box(from).expand_towards(DVec3::Y * lift_height))
            || !self.clear_area(self.body_box(raised).expand_towards(across - raised))
            || !self.clear_area(self.body_box(across).expand_towards(to - across))
            || !self.supported_segment(from, to)
        {
            return None;
        }
        Some(WalkWaypoint {
            feet: to,
            movement,
            lift_height,
        })
    }

    fn supported_segment(&mut self, from: DVec3, to: DVec3) -> bool {
        self.scratch.intervals.clear();
        let half = self.body.width * 0.5;
        let low_y = from.y.min(to.y);
        let high_y = from.y.max(to.y);
        let min = from.min(to) - DVec3::new(half, 0.0, half);
        let max = from.max(to) + DVec3::new(half, 0.0, half);
        for y in (low_y.floor() as i32 - 2)..=high_y.floor() as i32 {
            for x in min.x.floor() as i32..max.x.ceil() as i32 {
                for z in min.z.floor() as i32..max.z.ceil() as i32 {
                    let cached = self.cached_block(IVec3::new(x, y, z));
                    for i in cached.first..cached.first + cached.count + cached.tops {
                        let shape = self.scratch.boxes[i];
                        if shape.max.y < low_y - EPSILON
                            || shape.max.y > high_y + EPSILON
                            || shape.min.x >= max.x
                            || shape.max.x <= min.x
                            || shape.min.z >= max.z
                            || shape.max.z <= min.z
                        {
                            continue;
                        }
                        if !cached.support_allowed {
                            return false;
                        }
                        if let Some(interval) = support_interval(shape, from, to) {
                            self.scratch.intervals.push(interval);
                        }
                    }
                }
            }
        }
        self.scratch
            .intervals
            .sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut covered = 0.0;
        for &(begin, end) in &self.scratch.intervals {
            if begin > covered + EPSILON {
                return false;
            }
            covered = covered.max(end);
            if covered >= 1.0 - EPSILON {
                return true;
            }
        }
        false
    }
}

/// Exact parameter interval for the centre line above a shape's top rectangle.
/// Unioning these intervals avoids sample spacing that could skip narrow gaps.
fn support_interval(shape: Aabb, from: DVec3, to: DVec3) -> Option<(f64, f64)> {
    let mut begin: f64 = 0.0;
    let mut end: f64 = 1.0;
    for (start, delta, min, max) in [
        (from.x, to.x - from.x, shape.min.x, shape.max.x),
        (from.z, to.z - from.z, shape.min.z, shape.max.z),
    ] {
        if delta == 0.0 {
            if start < min || start > max {
                return None;
            }
        } else {
            let a = (min - start) / delta;
            let b = (max - start) / delta;
            begin = begin.max(a.min(b));
            end = end.min(a.max(b));
        }
    }
    (begin <= end).then_some((begin, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::systems::physics::{collect_block_boxes, tests::TestBlocks};
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    use crate::world::chunk::blocks::AIR;

    fn request(start: DVec3, goal: DVec3) -> WalkPathRequest {
        WalkPathRequest {
            start,
            goal,
            max_range: 8.0,
            node_budget: 1024,
            step_height: 0.6,
            jump_height: 0.0,
            max_drop: 1.0,
        }
    }

    fn find(
        blocks: &impl BlockSource,
        body: &PhysicsBody,
        request: WalkPathRequest,
    ) -> (WalkPathOutcome, WalkNavigation) {
        let mut output = WalkNavigation::default();
        let outcome = find_walk_path(
            blocks,
            body,
            request,
            &mut NavigationScratch::default(),
            &mut output,
            |_, _| true,
        );
        (outcome, output)
    }

    fn assert_clear_corridors(
        blocks: &impl BlockSource,
        body: &PhysicsBody,
        path: &WalkNavigation,
    ) {
        let mut boxes = Vec::new();
        for edge in path.waypoints.windows(2) {
            let from = edge[0].feet;
            let point = edge[1];
            let raised = from + DVec3::Y * point.lift_height;
            let across = DVec3::new(point.feet.x, raised.y, point.feet.z);
            for (start, end) in [(from, raised), (raised, across), (across, point.feet)] {
                boxes.clear();
                collect_block_boxes(
                    blocks,
                    Aabb::from_feet(start, body.width, body.height).expand_towards(end - start),
                    &mut boxes,
                );
                assert!(boxes.is_empty(), "blocked corridor: {start:?} -> {end:?}");
            }
        }
    }

    #[test]
    fn wall_detour_has_clear_edges_and_exact_endpoints() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        for z in -1..=1 {
            for y in 1..=3 {
                blocks.set(IVec3::new(1, y, z), "minecraft:stone");
            }
        }
        let body = PhysicsBody::living(0.9, 1.4);
        let r = request(DVec3::new(-0.2, 1.0, 0.3), DVec3::new(3.2, 1.0, 0.7));
        let (outcome, output) = find(&blocks, &body, r);
        assert_eq!(outcome, WalkPathOutcome::Found);
        assert_eq!(output.waypoints.first().unwrap().feet, r.start);
        assert_eq!(output.waypoints.last().unwrap().feet, r.goal);
        assert!(
            output
                .waypoints
                .iter()
                .any(|p| p.feet.z < -1.0 || p.feet.z > 2.0)
        );
        assert_clear_corridors(&blocks, &body, &output);
        let (_, repeated) = find(&blocks, &body, r);
        assert_eq!(output.waypoints, repeated.waypoints);
    }

    #[test]
    fn open_ground_paths_walk_the_diagonal() {
        let blocks = TestBlocks::floor("minecraft:stone", 0);
        let body = PhysicsBody::living(0.9, 1.4);
        let r = request(DVec3::new(0.5, 1.0, 0.5), DVec3::new(3.5, 1.0, 3.5));
        let (outcome, output) = find(&blocks, &body, r);
        assert_eq!(outcome, WalkPathOutcome::Found);
        let steps: Vec<DVec3> = output
            .waypoints
            .windows(2)
            .map(|edge| edge[1].feet - edge[0].feet)
            .collect();
        assert_eq!(
            steps,
            vec![DVec3::new(1.0, 0.0, 1.0); 3],
            "{:?}",
            output.waypoints
        );
        assert_clear_corridors(&blocks, &body, &output);
    }

    /// Scaffolding and powder snow have no collision, so a gap they fill is
    /// crossed only by the bodies their tops carry.
    #[test]
    fn scaffolding_bridges_a_gap_and_powder_snow_one_for_light_bodies() {
        let mut light = PhysicsBody::living(0.4, 0.3);
        light.blocks.stands_on_powder_snow = true;
        let heavy = PhysicsBody::living(0.4, 0.3);
        for (block, body, crosses) in [
            ("minecraft:scaffolding", heavy, true),
            ("minecraft:powder_snow", light, true),
            ("minecraft:powder_snow", heavy, false),
        ] {
            let mut blocks = TestBlocks::default();
            for x in 0..=4 {
                let name = if (1..=3).contains(&x) {
                    block
                } else {
                    "minecraft:stone"
                };
                blocks.set(IVec3::new(x, 0, 0), name);
            }
            let r = request(DVec3::new(0.5, 1.0, 0.5), DVec3::new(4.5, 1.0, 0.5));
            let (outcome, _) = find(&blocks, &body, r);
            assert_eq!(
                outcome == WalkPathOutcome::Found,
                crosses,
                "{block}: {outcome:?}"
            );
        }
        // Scaffolding a body stands in does not wall it in.
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        for z in -4..=4 {
            for y in 1..=2 {
                blocks.set(IVec3::new(2, y, z), "minecraft:scaffolding");
            }
        }
        let r = request(DVec3::new(0.5, 1.0, 0.5), DVec3::new(4.5, 1.0, 0.5));
        let (outcome, _) = find(&blocks, &PhysicsBody::living(0.6, 1.8), r);
        assert_eq!(outcome, WalkPathOutcome::Found);
    }

    #[test]
    fn diagonals_need_both_sides_walkable() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        // Holes on both sides of the diagonal from (0, 0) to (1, 1); the
        // diagonal's own centre line is still supported at the corner.
        blocks.blocks.remove(&IVec3::new(1, 0, 0));
        blocks.blocks.remove(&IVec3::new(0, 0, 1));
        let body = PhysicsBody::living(0.6, 0.7);
        let r = request(DVec3::new(0.5, 1.0, 0.5), DVec3::new(2.5, 1.0, 2.5));
        let (outcome, output) = find(&blocks, &body, r);
        assert_eq!(outcome, WalkPathOutcome::Found);
        assert_ne!(
            output.waypoints[1].feet,
            DVec3::new(1.5, 1.0, 1.5),
            "{:?}",
            output.waypoints
        );
    }

    #[test]
    fn sealed_clear_destination_is_unreachable_without_partial_success() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        for (x, z) in [(1, 0), (3, 0), (2, -1), (2, 1)] {
            for y in 1..=3 {
                blocks.set(IVec3::new(x, y, z), "minecraft:stone");
            }
        }
        let (outcome, output) = find(
            &blocks,
            &PhysicsBody::living(0.9, 1.4),
            request(DVec3::new(-1.5, 1.0, 0.5), DVec3::new(2.5, 1.0, 0.5)),
        );
        assert_eq!(outcome, WalkPathOutcome::Unreachable);
        assert!(output.waypoints.is_empty());
    }

    #[test]
    fn native_clearance_rejects_low_ceiling_and_wide_body() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        blocks.set(IVec3::new(2, 2, 0), "minecraft:stone");
        let r = request(DVec3::new(-1.5, 1.0, 0.5), DVec3::new(2.5, 1.0, 0.5));
        assert_eq!(
            find(&blocks, &PhysicsBody::living(0.9, 1.4), r).0,
            WalkPathOutcome::Unreachable
        );
        assert_eq!(
            find(&blocks, &PhysicsBody::living(0.6, 0.7), r).0,
            WalkPathOutcome::Found
        );
        blocks.blocks.remove(&IVec3::new(2, 2, 0));
        for y in 1..=3 {
            blocks.set(IVec3::new(2, y, -1), "minecraft:stone");
            blocks.set(IVec3::new(2, y, 1), "minecraft:stone");
        }
        assert_eq!(
            find(&blocks, &PhysicsBody::living(1.2, 1.4), r).0,
            WalkPathOutcome::Unreachable
        );
        assert_eq!(
            find(&blocks, &PhysicsBody::living(0.9, 1.4), r).0,
            WalkPathOutcome::Found
        );
    }

    /// A mob over a block wide climbs a one-block ledge and comes down from
    /// it, whichever way the ledge faces.
    #[test]
    fn a_wide_body_walks_up_a_ledge_and_down_again() {
        for (axis, raised) in [
            (DVec3::X, 3..12),
            (DVec3::X, -12..-2),
            (DVec3::Z, 3..12),
            (DVec3::Z, -12..-2),
        ] {
            let mut blocks = TestBlocks::floor("minecraft:stone", 0);
            for along in raised.clone() {
                for across in -12..12 {
                    let pos = if axis.x > 0.0 {
                        IVec3::new(along, 1, across)
                    } else {
                        IVec3::new(across, 1, along)
                    };
                    blocks.set(pos, "minecraft:stone");
                }
            }
            let low = DVec3::new(0.5, 1.0, 0.5);
            let high = if raised.start > 0 { 6.0 } else { -6.0 };
            let high = DVec3::new(0.5, 2.0, 0.5) + axis * high;
            let body = PhysicsBody::living(1.4, 1.4);
            for (start, goal, movement) in [
                (low, high, WalkMovement::Jump),
                (high, low, WalkMovement::Drop),
            ] {
                let r = WalkPathRequest {
                    jump_height: 1.25,
                    ..request(start, goal)
                };
                let (outcome, output) = find(&blocks, &body, r);
                assert_eq!(outcome, WalkPathOutcome::Found, "{start} to {goal}");
                assert_clear_corridors(&blocks, &body, &output);
                let moves = output.waypoints.iter().map(|point| point.movement);
                assert_eq!(moves.filter(|m| *m == movement).count(), 1);
                let end = output.waypoints.last().unwrap().feet;
                assert_eq!(end, goal.floor() + DVec3::new(1.0, 0.0, 1.0));
            }
        }
    }

    /// Stone ground, a block higher where `raised`.
    fn terrace(raised: impl Fn(i32, i32) -> bool) -> TestBlocks {
        let mut blocks = TestBlocks::default();
        for x in -9..=9 {
            for z in -9..=9 {
                blocks.set(IVec3::new(x, 0, z), "minecraft:stone");
                if raised(x, z) {
                    blocks.set(IVec3::new(x, 1, z), "minecraft:stone");
                }
            }
        }
        blocks
    }

    /// A body whose centre is past the edge of what it rests on goes on from
    /// there, to every block around: a hair past a ledge, as far as its box
    /// still holds it, and over a corner. One the ledge no longer holds is in
    /// the air and goes nowhere.
    #[test]
    fn a_body_that_hangs_over_a_ledge_walks_on() {
        let ledge = terrace(|x, _| x <= 0);
        let corner = terrace(|x, z| x <= 0 && z <= 0);
        for width in [0.6, 1.4, 1.9] {
            let body = PhysicsBody::living(width, 1.4);
            let half = width / 2.0;
            for (blocks, past) in [
                (&ledge, DVec3::new(0.0, 0.0, -0.5)),
                (&ledge, DVec3::new(1.0e-4, 0.0, -0.5)),
                (&ledge, DVec3::new(half - 0.01, 0.0, -0.3)),
                (&corner, DVec3::new(1.0e-4, 0.0, 1.0e-4)),
                (&corner, DVec3::new(half - 0.01, 0.0, half - 0.1)),
            ] {
                let edge = DVec3::new(1.0, 2.0, 1.0);
                let start = edge + past;
                for x in (-5..=6).step_by(2) {
                    for z in (-5..=6).step_by(2) {
                        let top = blocks.block_at(IVec3::new(x, 1, z)) != Some(*AIR);
                        let y = if top { 2.0 } else { 1.0 };
                        let goal = DVec3::new(f64::from(x) + 0.5, y, f64::from(z) + 0.5);
                        let r = WalkPathRequest {
                            jump_height: 1.25,
                            ..request(start, goal)
                        };
                        let (outcome, output) = find(blocks, &body, r);
                        let case = format!("{width} wide from {start} to {goal}");
                        assert_eq!(outcome, WalkPathOutcome::Found, "{case}");
                        assert_eq!(output.goal(), Some(goal), "{case}");
                        assert_clear_corridors(blocks, &body, &output);
                        // It starts on the edge it hangs over, not farther in.
                        let first = output.waypoints[0].feet;
                        assert_eq!(first, start.min(edge), "{case}");
                    }
                }
            }
            for (blocks, past) in [
                (&ledge, DVec3::new(half + 1.0e-3, 0.0, -0.5)),
                (&corner, DVec3::new(half + 1.0e-3, 0.0, half - 0.1)),
            ] {
                let start = DVec3::new(1.0, 2.0, 1.0) + past;
                let r = request(start, DVec3::new(-2.5, 2.0, -2.5));
                let (outcome, output) = find(blocks, &body, r);
                assert_eq!(outcome, WalkPathOutcome::Unreachable, "{width}, {start}");
                assert!(output.goal().is_none());
            }
        }
    }

    /// The ground a body hangs over has to be allowed, and free: a fence post
    /// on it keeps the body where it is.
    #[test]
    fn a_body_does_not_start_on_ground_it_cannot_stand_on() {
        let mut corner = terrace(|x, z| x <= 0 && z <= 0);
        let body = PhysicsBody::living(1.4, 1.4);
        let r = request(DVec3::new(1.3, 2.0, 1.4), DVec3::new(3.5, 1.0, 3.5));
        let search = |blocks: &TestBlocks, supports: bool| {
            find_walk_path(
                blocks,
                &body,
                r,
                &mut NavigationScratch::default(),
                &mut WalkNavigation::default(),
                |_, role| supports || role != WalkBlockRole::Support,
            )
        };
        assert_eq!(search(&corner, true), WalkPathOutcome::Found);
        assert_eq!(search(&corner, false), WalkPathOutcome::Unreachable);
        corner.set(IVec3::new(0, 2, 0), "minecraft:oak_fence");
        assert_eq!(search(&corner, true), WalkPathOutcome::Unreachable);
    }

    /// Where BDS 1.26.51's spiders and cave spiders walked straight along one
    /// axis for eight ticks, the other coordinate is that of their nodes here:
    /// whole for the 1.4-wide spider, a half for the 0.7-wide cave spider. The
    /// windows overlap: they are two walks of spiders and nine of cave spiders.
    #[test]
    fn nodes_lie_where_bds_mobs_of_that_width_walk() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("mob/ai/testdata/bds-1.26.51-spider.json")).unwrap();
        for (mob, at_least) in [("minecraft:spider", 30), ("minecraft:cave_spider", 90)] {
            let definition = unastar_data::actor_definitions::get(mob).unwrap();
            let width = definition.components["minecraft:collision_box"]["width"].as_f64();
            let node = lattice(width.unwrap());
            let mut windows = 0;
            let items = fixture["items"].as_array().unwrap().iter();
            for item in items.filter(|item| item["mob"] == mob) {
                let moves: Vec<[f64; 4]> = item["moves"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| std::array::from_fn(|i| row[i].as_f64().unwrap()))
                    .collect();
                for run in moves.windows(8) {
                    let spread = |i: usize| {
                        let values = run.iter().map(|row| row[i]);
                        values.clone().fold(f64::MIN, f64::max) - values.fold(f64::MAX, f64::min)
                    };
                    if run[7][0] - run[0][0] > 7.5 || spread(2) > 1.0e-3 {
                        continue;
                    }
                    for (still, moving) in [(1, 3), (3, 1)] {
                        if spread(still) < 0.004 && spread(moving) > 0.7 {
                            let off = (run[0][still] - node).rem_euclid(1.0);
                            assert!(
                                off.min(1.0 - off) < 0.03,
                                "{mob} walks at {}",
                                run[0][still]
                            );
                            windows += 1;
                        }
                    }
                }
            }
            assert!(windows >= at_least, "{mob}: {windows}");
        }
    }

    #[test]
    fn intermediate_choke_checks_clearance_not_just_endpoints() {
        let mut blocks = TestBlocks::default();
        for x in -4..=4 {
            blocks.set(IVec3::new(x, 0, 0), "minecraft:stone");
        }
        // Only the centre row has ground; neither body can bypass the choke.
        // Both exact endpoints are unobstructed for both body sizes.
        for z in [-1, 1] {
            for y in 1..=3 {
                blocks.set(IVec3::new(1, y, z), "minecraft:stone");
            }
        }
        let r = request(DVec3::new(-2.5, 1.0, 0.5), DVec3::new(3.5, 1.0, 0.5));
        assert_eq!(
            find(&blocks, &PhysicsBody::living(1.2, 0.7), r).0,
            WalkPathOutcome::Unreachable,
        );
        let small = PhysicsBody::living(0.6, 0.7);
        let (outcome, output) = find(&blocks, &small, r);
        assert_eq!(outcome, WalkPathOutcome::Found);
        assert_clear_corridors(&blocks, &small, &output);
        blocks.set(IVec3::new(1, 2, 0), "minecraft:stone");
        assert_eq!(
            find(&blocks, &PhysicsBody::living(0.6, 1.4), r).0,
            WalkPathOutcome::Unreachable,
        );
        assert_eq!(find(&blocks, &small, r).0, WalkPathOutcome::Found);
    }

    struct MissingStrip(TestBlocks);

    impl BlockSource for MissingStrip {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            if pos.x == 1 {
                None
            } else {
                self.0.block_at(pos)
            }
        }
        fn registry(&self) -> &BlockRegistry {
            self.0.registry()
        }
    }

    #[test]
    fn unloaded_columns_are_not_crossed_or_used_as_support() {
        let blocks = MissingStrip(TestBlocks::floor("minecraft:stone", 0));
        let (outcome, output) = find(
            &blocks,
            &PhysicsBody::living(0.9, 1.4),
            request(DVec3::new(-1.5, 1.0, 0.5), DVec3::new(3.5, 1.0, 0.5)),
        );
        assert_eq!(outcome, WalkPathOutcome::Unreachable);
        assert!(output.waypoints.is_empty());
        let r = request(DVec3::new(1.5, 4.0, 0.5), DVec3::new(1.5, 4.0, 0.5));
        assert_eq!(
            find(&blocks, &PhysicsBody::living(0.6, 0.7), r).0,
            WalkPathOutcome::Unreachable
        );
    }

    fn bottom_slab() -> u32 {
        let slab = BlockRegistry::vanilla()
            .get_by_name("minecraft:oak_slab")
            .unwrap();
        slab.with_state_value(
            slab.default_state_id,
            "minecraft:vertical_half",
            StateValue::Str("bottom"),
        )
        .unwrap()
    }

    #[test]
    fn partial_height_support_uses_native_shape_tops_and_step_capability() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        blocks.set_state(IVec3::new(1, 1, 0), bottom_slab());
        let body = PhysicsBody::living(0.9, 1.4);
        let r = request(DVec3::new(-0.5, 1.0, 0.5), DVec3::new(1.5, 1.5, 0.5));
        let (outcome, output) = find(&blocks, &body, r);
        assert_eq!(outcome, WalkPathOutcome::Found);
        let last = output.waypoints.last().unwrap();
        assert_eq!(last.feet.y, 1.5);
        assert_eq!(last.movement, WalkMovement::Step);
        assert!((last.lift_height - 0.5).abs() < EPSILON);
        assert_clear_corridors(&blocks, &body, &output);
        let restricted = WalkPathRequest {
            step_height: 0.4,
            ..r
        };
        assert_eq!(
            find(&blocks, &body, restricted).0,
            WalkPathOutcome::Unreachable
        );
    }

    #[test]
    fn jump_and_drop_require_explicit_capabilities_and_clear_corridors() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        blocks.set(IVec3::new(1, 1, 0), "minecraft:stone");
        let body = PhysicsBody::living(0.6, 0.7);
        let base = request(DVec3::new(0.5, 1.0, 0.5), DVec3::new(1.5, 2.0, 0.5));
        assert_eq!(find(&blocks, &body, base).0, WalkPathOutcome::Unreachable);
        let r = WalkPathRequest {
            jump_height: 1.25,
            ..base
        };
        let (outcome, output) = find(&blocks, &body, r);
        assert_eq!(outcome, WalkPathOutcome::Found);
        assert_eq!(
            output.waypoints.last().unwrap().movement,
            WalkMovement::Jump
        );
        assert_clear_corridors(&blocks, &body, &output);
        let down = WalkPathRequest {
            start: base.goal,
            goal: base.start,
            max_drop: 0.5,
            ..base
        };
        assert_eq!(find(&blocks, &body, down).0, WalkPathOutcome::Unreachable);
        let down = WalkPathRequest {
            max_drop: 1.0,
            ..down
        };
        let (outcome, output) = find(&blocks, &body, down);
        assert_eq!(outcome, WalkPathOutcome::Found);
        assert_eq!(
            output.waypoints.last().unwrap().movement,
            WalkMovement::Drop
        );
        assert_clear_corridors(&blocks, &body, &output);
    }

    #[test]
    fn runtime_policy_rejects_occupied_and_support_states() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        blocks.set(IVec3::new(2, 1, 0), "minecraft:water");
        let water = blocks.block_at(IVec3::new(2, 1, 0)).unwrap();
        let mut output = WalkNavigation::default();
        let mut scratch = NavigationScratch::default();
        let body = PhysicsBody::living(0.6, 0.7);
        let r = request(DVec3::new(-0.5, 1.0, 0.5), DVec3::new(2.5, 1.0, 0.5));
        assert_eq!(
            find_walk_path(
                &blocks,
                &body,
                r,
                &mut scratch,
                &mut output,
                |id, role| role != WalkBlockRole::Occupied || id != water,
            ),
            WalkPathOutcome::Unreachable
        );
        blocks.blocks.remove(&IVec3::new(2, 1, 0));
        let stone = blocks.block_at(IVec3::new(2, 0, 0)).unwrap();
        assert_eq!(
            find_walk_path(
                &blocks,
                &body,
                r,
                &mut scratch,
                &mut output,
                |id, role| role != WalkBlockRole::Support || id != stone,
            ),
            WalkPathOutcome::Unreachable
        );
    }

    #[test]
    fn bounded_search_distinguishes_budget_exhaustion_and_range_failure() {
        let blocks = TestBlocks::floor("minecraft:stone", 0);
        let body = PhysicsBody::living(0.9, 1.4);
        let r = request(DVec3::new(-2.5, 1.0, 0.5), DVec3::new(3.5, 1.0, 0.5));
        let mut scratch = NavigationScratch::default();
        let mut output = WalkNavigation::default();
        assert_eq!(
            find_walk_path(&blocks, &body, r, &mut scratch, &mut output, |_, _| true,),
            WalkPathOutcome::Found
        );
        assert_eq!(
            find_walk_path(
                &blocks,
                &body,
                WalkPathRequest {
                    node_budget: 1,
                    ..r
                },
                &mut scratch,
                &mut output,
                |_, _| true,
            ),
            WalkPathOutcome::BudgetExceeded
        );
        assert!(output.waypoints.is_empty());
        assert_eq!(
            find_walk_path(
                &blocks,
                &body,
                WalkPathRequest {
                    max_range: 2.0,
                    ..r
                },
                &mut scratch,
                &mut output,
                |_, _| true,
            ),
            WalkPathOutcome::Unreachable
        );
        assert!(output.waypoints.is_empty());
    }

    #[test]
    fn unsupported_gap_is_not_skipped_by_an_exact_goal_connector() {
        let mut blocks = TestBlocks::default();
        blocks.set(IVec3::new(0, 0, 0), "minecraft:stone");
        blocks.set(IVec3::new(2, 0, 0), "minecraft:stone");
        let r = request(DVec3::new(0.9, 1.0, 0.5), DVec3::new(2.1, 1.0, 0.5));
        assert_eq!(
            find(&blocks, &PhysicsBody::living(0.2, 0.7), r).0,
            WalkPathOutcome::Unreachable
        );
    }

    #[test]
    fn scratch_cache_is_invalidated_between_searches_without_losing_capacity() {
        let mut blocks = TestBlocks::floor("minecraft:stone", 0);
        let body = PhysicsBody::living(0.9, 1.4);
        let r = request(DVec3::new(-1.5, 1.0, 0.5), DVec3::new(2.5, 1.0, 0.5));
        let mut scratch = NavigationScratch::default();
        let mut output = WalkNavigation::default();
        assert_eq!(
            find_walk_path(&blocks, &body, r, &mut scratch, &mut output, |_, _| true,),
            WalkPathOutcome::Found
        );
        let node_capacity = scratch.nodes.capacity();
        let shape_capacity = scratch.boxes.capacity();
        let output_capacity = output.waypoints.capacity();
        blocks.set(IVec3::new(2, 1, 0), "minecraft:stone");
        assert_eq!(
            find_walk_path(&blocks, &body, r, &mut scratch, &mut output, |_, _| true,),
            WalkPathOutcome::Unreachable
        );
        assert!(output.waypoints.is_empty());
        assert_eq!(scratch.nodes.capacity(), node_capacity);
        assert!(scratch.boxes.capacity() >= shape_capacity);
        assert_eq!(output.waypoints.capacity(), output_capacity);
    }
}
