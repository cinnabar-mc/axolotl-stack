//! Seeded Overworld router compiled from local data at startup.

mod biome;
mod compile;
mod eval;
mod fill;
mod input;
#[path = "../../codegen/data/biome_parameters.rs"]
mod parameters;
mod schema;

use compile::{AXES, Id, Plan, Router, Settings};
use eval::V;
pub use input::{Resources, resolve_inputs};
use std::path::Path;
use unastar_packs::cache::Cache;

/// Immutable, seed-specific instructions and sampler tables, shared by generation workers.
pub struct Overworld {
    router: Router,
    density: Id,
    corners: Plan,
    material: Plan,
    climate: Option<([Id; 6], Plan, biome::Tree)>,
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
        let router = Router::compile(seed, input, &settings.noise_router)?;
        let density = router.roots["final_density"].slot;
        let material = router.graph.plan(&[density], true);
        if material.sources.len() > 64 {
            return Err("excessive interpolation sources".into());
        }
        let corners = router.graph.plan(&material.sources, false);
        let climate = if let Some(report) = input.report()? {
            let mut slots = [0; 6];
            for (slot, name) in slots.iter_mut().zip(AXES) {
                *slot = router
                    .roots
                    .get(name)
                    .ok_or_else(|| format!("missing climate axis {name}"))?
                    .slot;
            }
            Some((
                slots,
                router.graph.plan(&slots, false),
                biome::Tree::load(&report)?,
            ))
        } else {
            None
        };
        Ok(Self {
            router,
            density,
            material,
            corners,
            climate,
            sea_level: settings.sea_level,
            width: shape.size_horizontal as usize * 4,
            height: shape.size_vertical as usize * 4,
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
            .map_or(&[], |(_, _, tree)| tree.names.as_slice())
    }

    /// Raw density before the chunk's interpolation stage.
    pub fn density4(&self, x: i32, ys: [i32; 4], z: i32) -> [f64; 4] {
        let mut r = self.registers();
        self.run(&self.router.roots["final_density"].plan, &mut r, x, ys, z);
        r[self.density].to_array()
    }

    /// Sample an arbitrary number of raw heights, reusing column registers.
    pub fn density_column(&self, x: i32, start: i32, step: i32, z: i32, out: &mut [f64]) {
        let graph = &self.router.graph;
        let mut r = self.registers();
        let plan = &self.router.roots["final_density"].plan;
        graph.run(&plan.column, &mut r, x, [0; 4], z);
        for (i, batch) in out.chunks_mut(4).enumerate() {
            let ys = std::array::from_fn(|lane| {
                start.wrapping_add(step.wrapping_mul((i * 4 + lane) as i32))
            });
            graph.run(&plan.batch, &mut r, x, ys, z);
            batch.copy_from_slice(&r[self.density].as_array()[..batch.len()]);
        }
    }

    /// Sample a named router field, including auxiliary fluid and vein samplers.
    pub fn sample4(&self, name: &str, x: i32, ys: [i32; 4], z: i32) -> Option<[f64; 4]> {
        let graph = &self.router.graph;
        let mut r = self.registers();
        if name == "preliminary_surface_level"
            && let Some(surface) = &self.router.surface
        {
            self.run(&surface.upper.plan, &mut r, x, ys, z);
            let upper = r[surface.upper.slot].to_array();
            let plan = &surface.density.plan;
            graph.run(&plan.column, &mut r, x, [0; 4], z);
            return Some(upper.map(|bound| {
                let mut y = (bound.clamp(-4096., 4096.) / f64::from(surface.step)).floor() as i32
                    * surface.step;
                while y >= surface.lower {
                    let ys = std::array::from_fn(|lane| y - lane as i32 * surface.step);
                    graph.run(&plan.batch, &mut r, x, ys, z);
                    for (v, at) in r[surface.density.slot].to_array().into_iter().zip(ys) {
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
        self.run(&field.plan, &mut r, x, ys, z);
        Some(r[field.slot].to_array())
    }

    /// Cold search at absolute block coordinates, or None without a climate report.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<&str> {
        let (slots, plan, tree) = self.climate.as_ref()?;
        let mut r = self.registers();
        self.run(plan, &mut r, x, [y; 4], z);
        Some(tree.find(slots.map(|slot| r[slot][0]), &mut None))
    }

    /// Visit quart biomes in ascending section, X, Y, Z order, retaining the previous winner.
    pub fn fill_biomes(&self, x: i32, z: i32, mut set: impl FnMut(usize, usize, usize, &str)) {
        let Some((slots, plan, tree)) = &self.climate else {
            return;
        };
        let mut previous = None;
        let mut r = self.registers();
        let graph = &self.router.graph;
        let sections = crate::overworld_settings::HEIGHT as usize / 16;
        let mut targets = vec![[0.; 6]; sections * 64];
        // Sample by column, then visit the targets in native tie-breaking order.
        for qx in 0..4 {
            for qz in 0..4 {
                let (bx, bz) = (x + qx as i32 * 4, z + qz as i32 * 4);
                graph.run(&plan.column, &mut r, bx, [0; 4], bz);
                for (section, targets) in targets.chunks_exact_mut(64).enumerate() {
                    let ys = std::array::from_fn(|lane| {
                        crate::overworld_settings::MIN_Y + section as i32 * 16 + lane as i32 * 4
                    });
                    graph.run(&plan.batch, &mut r, bx, ys, bz);
                    for lane in 0..4 {
                        targets[qx * 16 + lane * 4 + qz] = slots.map(|id| r[id][lane]);
                    }
                }
            }
        }
        for (i, target) in targets.into_iter().enumerate() {
            set(
                i / 16 % 4,
                i / 64 * 4 + i / 4 % 4,
                i % 4,
                tree.find(target, &mut previous),
            );
        }
    }

    /// Scratch storage belongs to one evaluation, never to the shared world.
    fn registers(&self) -> Vec<V> {
        vec![V::splat(0.); self.router.graph.ops.len()]
    }

    /// Evaluate both scopes for one independent batch.
    fn run(&self, plan: &Plan, r: &mut [V], x: i32, ys: [i32; 4], z: i32) {
        self.router.graph.run(&plan.column, r, x, [0; 4], z);
        self.router.graph.run(&plan.batch, r, x, ys, z);
    }
}
