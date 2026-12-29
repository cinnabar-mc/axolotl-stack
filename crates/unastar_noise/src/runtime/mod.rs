//! Seeded Overworld router compiled from local data at startup.

mod biome;
mod compile;
mod eval;
mod fill;
mod input;
mod interval;
#[path = "../../codegen/data/biome_parameters.rs"]
mod parameters;
mod plan;
mod schema;
#[cfg(test)]
mod tests;

use biome::quantize_clamped;
use compile::{AXES, Id, Router, Settings};
use eval::Scratch;
pub use fill::{CellBox, CellWrite, TerrainBlock};
use fill::{CornerColumnCache, LayerSummary};
pub use input::{Resources, resolve_inputs};
use plan::Plan;
use std::path::Path;
use unastar_packs::cache::Cache;

#[derive(Clone, Copy)]
enum ClimateMode {
    AllConstant,
    SingleVarying(usize),
    MultiVarying,
}

struct Climate {
    slots: [Id; 6],
    plan: Plan,
    tree: biome::Tree,
    mode: ClimateMode,
}

/// Immutable, seed-specific instructions and sampler tables, shared by generation workers.
pub struct Overworld {
    router: Router,
    density: Id,
    corners: Plan,
    material: Plan,
    layers: LayerSummary,
    corner_cache: CornerColumnCache,
    climate: Option<Climate>,
    sea_level: i32,
    width: usize,
    height: usize,
    inputs: [u8; 32],
}

impl Overworld {
    /// Load a local Java data tree or the verified game archive, with an optional biome report.
    pub fn load(
        seed: i64,
        java_data_dir: Option<&Path>,
        java_server_jar: Option<&Path>,
    ) -> Result<Self, String> {
        let (dir, jar) = resolve_inputs(java_data_dir, java_server_jar);
        let resources = jar.map(|jar| Resources::read(&jar, None)).transpose()?;
        Self::load_from(seed, dir.as_deref(), resources.as_ref(), None)
    }

    /// Compile a seed from resources that were read before. The environment has no say. Resources
    /// from `cache` that do not compile are read from their JAR again and replaced there.
    pub fn load_from(
        seed: i64,
        java_data_dir: Option<&Path>,
        resources: Option<&Resources>,
        cache: Option<&Cache>,
    ) -> Result<Self, String> {
        let compile = |resources: Option<&Resources>| {
            input::load(java_data_dir, resources, |input| Self::compile(seed, input))
        };
        compile(resources).or_else(|error| {
            match resources.and_then(|kept| kept.reread(cache, &error)) {
                Some(fresh) => compile(Some(&fresh?)),
                None => Err(error),
            }
        })
    }

    /// SHA-256 of the names and contents this world was compiled from, without the seed.
    pub fn inputs(&self) -> [u8; 32] {
        self.inputs
    }

    /// The source and decoded definitions can be dropped after this returns.
    fn compile(seed: i64, input: &mut input::Input<'_>) -> Result<Self, String> {
        let settings: Settings = input.json("noise_settings", "overworld")?;
        let shape = settings.noise;
        if shape.min_y != crate::overworld_settings::MIN_Y
            || shape.height != crate::overworld_settings::HEIGHT
            || !matches!(shape.size_horizontal, 1 | 2 | 4)
            || !matches!(shape.size_vertical, 1 | 2 | 4)
            || !(shape.min_y..shape.min_y + shape.height).contains(&settings.sea_level)
        {
            return Err("unsupported Overworld noise geometry or sea level".into());
        }
        let width = shape.size_horizontal as usize * 4;
        let height = shape.size_vertical as usize * 4;
        let router = Router::compile(seed, input, &settings.noise_router)?;
        let density = router.roots["final_density"].slot;
        let material = router.graph.plan(&[density], true);
        if material.sources.len() > 64 {
            return Err("excessive interpolation sources".into());
        }
        let corners = router.graph.plan(&material.sources, false);
        let layers = LayerSummary::analyze(&router.graph, density, height, settings.sea_level);
        let rows = crate::overworld_settings::HEIGHT as usize / height + 1;
        let corner_cache = CornerColumnCache::new(material.sources.len() * rows);
        let climate = if let Some(report) = input.report()? {
            let mut slots = [0; 6];
            for (slot, name) in slots.iter_mut().zip(AXES) {
                *slot = router
                    .roots
                    .get(name)
                    .ok_or_else(|| format!("missing climate axis {name}"))?
                    .slot;
            }
            let plan = router.graph.plan(&slots, false);
            let mut varying_count = 0usize;
            let mut first_varying = 0usize;
            for (axis, &slot) in slots.iter().enumerate() {
                if plan.varies[slot] {
                    varying_count += 1;
                    first_varying = axis;
                }
            }
            let mode = match varying_count {
                0 => ClimateMode::AllConstant,
                1 => ClimateMode::SingleVarying(first_varying),
                _ => ClimateMode::MultiVarying,
            };
            Some(Climate {
                slots,
                plan,
                tree: biome::Tree::load(&report)?,
                mode,
            })
        } else {
            None
        };
        Ok(Self {
            router,
            density,
            material,
            corners,
            layers,
            corner_cache,
            climate,
            sea_level: settings.sea_level,
            width,
            height,
            inputs: input.digest(),
        })
    }

    /// The waterline from the selected noise settings.
    pub fn sea_level(&self) -> i32 {
        self.sea_level
    }

    /// Whether climate points were supplied alongside the noise tables.
    pub fn has_biomes(&self) -> bool {
        self.climate.is_some()
    }

    /// Bind report identifiers to the server's palette at startup.
    pub fn biome_names(&self) -> &[String] {
        self.climate
            .as_ref()
            .map_or(&[], |climate| climate.tree.names.as_slice())
    }

    /// Raw density before the chunk's interpolation stage.
    pub fn density4(&self, x: i32, ys: [i32; 4], z: i32) -> [f64; 4] {
        let mut scratch = self.scratch();
        self.run(
            &self.router.roots["final_density"].plan,
            &mut scratch,
            x,
            ys,
            z,
        );
        scratch.regs[self.density].to_array()
    }

    /// Sample an arbitrary number of raw heights, reusing column registers.
    pub fn density_column(&self, x: i32, start: i32, step: i32, z: i32, out: &mut [f64]) {
        let graph = &self.router.graph;
        let mut scratch = self.scratch();
        let plan = &self.router.roots["final_density"].plan;
        graph.run(&plan.column, &mut scratch, x, [0; 4], z);
        for (i, batch) in out.chunks_mut(4).enumerate() {
            let ys = std::array::from_fn(|lane| {
                start.wrapping_add(step.wrapping_mul((i * 4 + lane) as i32))
            });
            graph.run(&plan.batch, &mut scratch, x, ys, z);
            batch.copy_from_slice(&scratch.regs[self.density].as_array()[..batch.len()]);
        }
    }

    /// Sample a named router field, including auxiliary fluid and vein samplers.
    pub fn sample4(&self, name: &str, x: i32, ys: [i32; 4], z: i32) -> Option<[f64; 4]> {
        let graph = &self.router.graph;
        let mut scratch = self.scratch();
        if name == "preliminary_surface_level"
            && let Some(surface) = &self.router.surface
        {
            self.run(&surface.upper.plan, &mut scratch, x, ys, z);
            let upper = scratch.regs[surface.upper.slot].to_array();
            let plan = &surface.density.plan;
            graph.run(&plan.column, &mut scratch, x, [0; 4], z);
            return Some(upper.map(|bound| {
                let mut y = (bound.clamp(-4096., 4096.) / f64::from(surface.step)).floor() as i32
                    * surface.step;
                while y >= surface.lower {
                    let ys = std::array::from_fn(|lane| y - lane as i32 * surface.step);
                    graph.run(&plan.batch, &mut scratch, x, ys, z);
                    for (v, at) in scratch.regs[surface.density.slot]
                        .to_array()
                        .into_iter()
                        .zip(ys)
                    {
                        if at >= surface.lower && v > 0. {
                            return f64::from(at);
                        }
                    }
                    y -= 4 * surface.step;
                }
                f64::from(surface.lower)
            }));
        }
        let field = self.router.roots.get(name)?;
        self.run(&field.plan, &mut scratch, x, ys, z);
        Some(scratch.regs[field.slot].to_array())
    }

    /// Cold search at absolute block coordinates, or None without a climate report.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<&str> {
        let climate = self.climate.as_ref()?;
        let mut scratch = self.scratch();
        self.run(&climate.plan, &mut scratch, x, [y; 4], z);
        Some(
            climate
                .tree
                .find(climate.slots.map(|slot| scratch.regs[slot][0]), &mut None),
        )
    }

    /// Visit quart biomes in ascending section, X, Y, Z order, retaining the previous winner.
    ///
    /// Samples and quantizes all Y-invariant climate axes once per `(qx, qz)` column into
    /// compact stack storage, then searches the R-tree in native tie-breaking order.
    pub fn fill_biomes(&self, x: i32, z: i32, mut set: impl FnMut(usize, usize, usize, &str)) {
        let Some(climate) = &self.climate else {
            return;
        };
        let mut scratch = self.scratch();
        let graph = &self.router.graph;
        let sections = crate::overworld_settings::HEIGHT as usize / 16;
        let quarts_y = sections * 4;
        let slots = climate.slots;
        let plan = &climate.plan;
        let tree = &climate.tree;
        let mut previous = None;
        let mut prev_target: Option<[i32; 7]> = None;

        match climate.mode {
            ClimateMode::AllConstant => {
                let mut fixed = [[[0i32; 7]; 4]; 4];
                for (qx, row) in fixed.iter_mut().enumerate() {
                    for (qz, cell) in row.iter_mut().enumerate() {
                        let (bx, bz) = (x + qx as i32 * 4, z + qz as i32 * 4);
                        graph.run(&plan.column, &mut scratch, bx, [0; 4], bz);
                        for (axis, &slot) in slots.iter().enumerate() {
                            cell[axis] = quantize_clamped(scratch.regs[slot][0]);
                        }
                    }
                }
                for section in 0..sections {
                    for (qx, row) in fixed.iter().enumerate() {
                        for ly in 0..4 {
                            let qy = section * 4 + ly;
                            for (qz, target) in row.iter().enumerate() {
                                let name = if prev_target == Some(*target) {
                                    tree.leaf_name(previous.unwrap())
                                } else {
                                    prev_target = Some(*target);
                                    tree.find_quantized(target, &mut previous)
                                };
                                set(qx, qy, qz, name);
                            }
                        }
                    }
                }
            }
            ClimateMode::SingleVarying(var_axis) => {
                let mut fixed = [[[0i32; 7]; 4]; 4];
                let mut var_vals = [[[0i32; 96]; 4]; 4];
                debug_assert_eq!(quarts_y, 96);
                let var_slot = slots[var_axis];
                for qx in 0..4 {
                    for qz in 0..4 {
                        let (bx, bz) = (x + qx as i32 * 4, z + qz as i32 * 4);
                        graph.run(&plan.column, &mut scratch, bx, [0; 4], bz);
                        for (axis, &slot) in slots.iter().enumerate() {
                            if axis != var_axis {
                                fixed[qx][qz][axis] = quantize_clamped(scratch.regs[slot][0]);
                            }
                        }
                        let col = &mut var_vals[qx][qz];
                        for qy_base in (0..quarts_y).step_by(4) {
                            let ys = std::array::from_fn(|lane| {
                                crate::overworld_settings::MIN_Y + (qy_base + lane) as i32 * 4
                            });
                            graph.run(&plan.batch, &mut scratch, bx, ys, bz);
                            let vals = scratch.regs[var_slot].to_array();
                            for lane in 0..4 {
                                col[qy_base + lane] = quantize_clamped(vals[lane]);
                            }
                        }
                    }
                }
                for section in 0..sections {
                    for qx in 0..4 {
                        for ly in 0..4 {
                            let qy = section * 4 + ly;
                            for qz in 0..4 {
                                let mut target = fixed[qx][qz];
                                target[var_axis] = var_vals[qx][qz][qy];
                                let name = if prev_target == Some(target) {
                                    tree.leaf_name(previous.unwrap())
                                } else {
                                    prev_target = Some(target);
                                    tree.find_quantized(&target, &mut previous)
                                };
                                set(qx, qy, qz, name);
                            }
                        }
                    }
                }
            }
            ClimateMode::MultiVarying => {
                let mut targets = vec![[0i32; 7]; sections * 64];
                for qx in 0..4 {
                    for qz in 0..4 {
                        let (bx, bz) = (x + qx as i32 * 4, z + qz as i32 * 4);
                        graph.run(&plan.column, &mut scratch, bx, [0; 4], bz);
                        let mut base_target = [0i32; 7];
                        for (axis, &slot) in slots.iter().enumerate() {
                            if !plan.varies[slot] {
                                base_target[axis] = quantize_clamped(scratch.regs[slot][0]);
                            }
                        }
                        for (section, chunk) in targets.chunks_exact_mut(64).enumerate() {
                            let ys = std::array::from_fn(|lane| {
                                crate::overworld_settings::MIN_Y
                                    + section as i32 * 16
                                    + lane as i32 * 4
                            });
                            graph.run(&plan.batch, &mut scratch, bx, ys, bz);
                            for lane in 0..4 {
                                let mut t = base_target;
                                for (axis, &slot) in slots.iter().enumerate() {
                                    if plan.varies[slot] {
                                        t[axis] = quantize_clamped(scratch.regs[slot][lane]);
                                    }
                                }
                                chunk[qx * 16 + lane * 4 + qz] = t;
                            }
                        }
                    }
                }
                for (i, target) in targets.iter().enumerate() {
                    let name = if prev_target == Some(*target) {
                        tree.leaf_name(previous.unwrap())
                    } else {
                        prev_target = Some(*target);
                        tree.find_quantized(target, &mut previous)
                    };
                    set(i / 16 % 4, i / 64 * 4 + i / 4 % 4, i % 4, name);
                }
            }
        }
    }

    /// Reference base `fill_biomes` (eager naive tape + per-quart `f64` target table + stateful
    /// `section -> X -> Y -> Z` search) for exact parity tests and vs-base benchmarking.
    #[cfg(test)]
    pub(super) fn fill_biomes_naive(
        &self,
        x: i32,
        z: i32,
        mut set: impl FnMut(usize, usize, usize, &str),
    ) {
        let Some(climate) = &self.climate else {
            return;
        };
        let mut previous = None;
        let mut r = vec![eval::V::splat(0.); self.router.graph.ops.len()];
        let graph = &self.router.graph;
        let sections = crate::overworld_settings::HEIGHT as usize / 16;
        let mut targets = vec![[0.; 6]; sections * 64];
        for qx in 0..4 {
            for qz in 0..4 {
                let (bx, bz) = (x + qx as i32 * 4, z + qz as i32 * 4);
                graph.run_naive(&climate.plan.naive_column, &mut r, bx, [0; 4], bz);
                for (section, targets) in targets.chunks_exact_mut(64).enumerate() {
                    let ys = std::array::from_fn(|lane| {
                        crate::overworld_settings::MIN_Y + section as i32 * 16 + lane as i32 * 4
                    });
                    graph.run_naive(&climate.plan.naive_batch, &mut r, bx, ys, bz);
                    for lane in 0..4 {
                        targets[qx * 16 + lane * 4 + qz] = climate.slots.map(|id| r[id][lane]);
                    }
                }
            }
        }
        for (i, target) in targets.into_iter().enumerate() {
            set(
                i / 16 % 4,
                i / 64 * 4 + i / 4 % 4,
                i % 4,
                climate.tree.find(target, &mut previous),
            );
        }
    }

    /// Scratch storage belongs to one evaluation, never to the shared world.
    fn scratch(&self) -> Scratch {
        Scratch::new(self.router.graph.ops.len())
    }

    /// Evaluate both scopes for one independent batch.
    fn run(&self, plan: &Plan, scratch: &mut Scratch, x: i32, ys: [i32; 4], z: i32) {
        self.router.graph.run(&plan.column, scratch, x, [0; 4], z);
        self.router.graph.run(&plan.batch, scratch, x, ys, z);
    }
}
