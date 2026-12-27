//! Resolve names once and emit operands before their consumers.

use super::input::Input;
use super::schema::{
    DensityFunctionArg as Arg, DensityFunctionDef as Def, NoiseParams, SplineDef, SplineValue,
};
use crate::{BlendedNoise, NativeDoublePerlinNoise, PositionalRandomFactory, random_hash::hash_of};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};

pub(super) type Id = usize;
pub(super) const AXES: [&str; 6] = [
    "temperature",
    "vegetation",
    "continents",
    "erosion",
    "depth",
    "ridges",
];

#[derive(Deserialize)]
pub(super) struct Settings {
    pub noise: Shape,
    pub sea_level: i32,
    pub noise_router: BTreeMap<String, Arg>,
}

#[derive(Deserialize)]
pub(super) struct Shape {
    pub min_y: i32,
    pub height: i32,
    pub size_horizontal: i32,
    pub size_vertical: i32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Knot {
    pub at: f32,
    pub slope: f32,
    pub value: Id,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Op {
    Const(f64),
    Add(Id, Id),
    Mul(Id, Id),
    Min(Id, Id),
    Max(Id, Id),
    Clamp(Id, f64, f64),
    Abs(Id),
    Square(Id),
    Cube(Id),
    Squeeze(Id),
    Negative(Id, f64),
    Invert(Id),
    Range(Id, f64, f64, Id, Id),
    Gradient(f64, f64, f64, f64),
    Noise(Id, f64, f64),
    Shifted(Id, f64, f64, [Id; 3]),
    ShiftA(Id),
    ShiftB(Id),
    Shift(Id),
    Weird(Id, Id, bool),
    Blended(Id),
    Spline(Id, Id),
    Interpolate(Id),
}

#[derive(Default)]
pub(super) struct Graph {
    pub ops: Vec<Op>,
    pub noises: Vec<NativeDoublePerlinNoise>,
    pub blended: Vec<BlendedNoise>,
    pub splines: Vec<Vec<Knot>>,
}

/// Instructions for one set of roots. Column work runs once per X/Z pair.
#[derive(Default)]
pub(super) struct Plan {
    pub column: Vec<Id>,
    pub batch: Vec<Id>,
    pub sources: Vec<Id>,
}

impl Graph {
    /// Mark only reachable slots, stopping at cached interpolation inputs for block fills.
    pub fn plan(&self, roots: &[Id], material: bool) -> Plan {
        let mut live = vec![false; self.ops.len()];
        let mut plan = Plan::default();
        for &root in roots {
            live[root] = true;
        }
        for (id, &op) in self.ops.iter().enumerate().rev() {
            if !live[id] {
                continue;
            }
            if material && matches!(op, Op::Interpolate(_)) {
                plan.sources.push(id);
                live[id] = false;
            } else {
                self.visit_inputs(op, |child| live[child] = true);
            }
        }
        let mut varies = vec![false; self.ops.len()];
        for &id in &plan.sources {
            varies[id] = true;
        }
        for (id, &op) in self.ops.iter().enumerate() {
            if !live[id] {
                continue;
            }
            let mut variable = match op {
                Op::Noise(_, _, ys) | Op::Shifted(_, _, ys, _) => ys != 0.0,
                Op::Gradient(..) | Op::Blended(_) | Op::Shift(_) | Op::Weird(..) => true,
                _ => false,
            };
            self.visit_inputs(op, |child| variable |= varies[child]);
            varies[id] = variable;
            if variable {
                plan.batch.push(id);
            } else {
                plan.column.push(id);
            }
        }
        plan
    }

    /// Visit register operands, excluding indices into the noise and spline pools.
    fn visit_inputs(&self, op: Op, mut visit: impl FnMut(Id)) {
        use Op::*;
        match op {
            Add(a, b) | Mul(a, b) | Min(a, b) | Max(a, b) => {
                visit(a);
                visit(b);
            }
            Clamp(a, ..)
            | Abs(a)
            | Square(a)
            | Cube(a)
            | Squeeze(a)
            | Negative(a, _)
            | Invert(a)
            | Weird(a, ..)
            | Interpolate(a) => visit(a),
            Range(a, _, _, b, c) => {
                visit(a);
                visit(b);
                visit(c);
            }
            Shifted(_, _, _, args) => args.into_iter().for_each(visit),
            Spline(a, idx) => {
                visit(a);
                for p in &self.splines[idx] {
                    visit(p.value);
                }
            }
            Const(_) | Noise(..) | ShiftA(_) | ShiftB(_) | Shift(_) | Blended(_) | Gradient(..) => {
            }
        }
    }
}

pub(super) struct Field {
    pub slot: Id,
    pub plan: Plan,
}

pub(super) struct Surface {
    pub density: Field,
    pub upper: Field,
    pub lower: i32,
    pub step: i32,
}

pub(super) struct Router {
    pub graph: Graph,
    pub roots: BTreeMap<String, Field>,
    pub surface: Option<Surface>,
}

struct Compiler<'a, 'b> {
    input: &'a mut Input<'b>,
    factory: PositionalRandomFactory,
    graph: Graph,
    refs: HashMap<String, Option<Id>>,
    noises: HashMap<String, Id>,
    budget: usize,
}

impl Router {
    /// A top-surface search has its own Y loop, outside the pointwise tape.
    pub fn compile(
        seed: i64,
        input: &mut Input<'_>,
        fields: &BTreeMap<String, Arg>,
    ) -> Result<Self, String> {
        if fields.len() > 32 || !fields.contains_key("final_density") {
            return Err("invalid noise_router or missing final_density".into());
        }
        let mut c = Compiler {
            input,
            factory: PositionalRandomFactory::new(seed),
            graph: Graph::default(),
            refs: HashMap::new(),
            noises: HashMap::new(),
            budget: 32768,
        };
        let mut roots = BTreeMap::new();
        let mut surface = None;
        for (name, arg) in fields {
            if name == "preliminary_surface_level"
                && let Arg::Inline(def) = arg
                && let Def::FindTopSurface {
                    density,
                    lower_bound,
                    upper_bound,
                    cell_height,
                } = def.as_ref()
            {
                if !(1..=64).contains(cell_height) || !(-4096..=4096).contains(lower_bound) {
                    return Err("invalid surface search".into());
                }
                surface = Some(Surface {
                    density: c.field(density)?,
                    upper: c.field(upper_bound)?,
                    lower: *lower_bound,
                    step: *cell_height,
                });
            } else {
                roots.insert(
                    name.clone(),
                    c.field(arg)
                        .map_err(|e| format!("noise_router.{name}: {e}"))?,
                );
            }
        }
        Ok(Self {
            graph: c.graph,
            roots,
            surface,
        })
    }
}

impl Compiler<'_, '_> {
    /// Prepare each public entry point once, including infrequent router fields.
    fn field(&mut self, arg: &Arg) -> Result<Field, String> {
        let slot = self.arg(arg, 0)?;
        Ok(Field {
            slot,
            plan: self.graph.plan(&[slot], false),
        })
    }

    /// Merge repeated operations after their children have been interned.
    fn emit(&mut self, op: Op) -> Result<Id, String> {
        // Reciprocal distinguishes opposite zero signs.
        if let Some(index) = self.graph.ops.iter().position(|&v| match (v, op) {
            (Op::Const(a), Op::Const(b)) => a.to_bits() == b.to_bits(),
            (Op::Clamp(x, a, b), Op::Clamp(y, c, d)) => {
                x == y && a.to_bits() == c.to_bits() && b.to_bits() == d.to_bits()
            }
            (Op::Gradient(x, y, a, b), Op::Gradient(u, w, c, d)) => {
                [x, y, a, b].map(f64::to_bits) == [u, w, c, d].map(f64::to_bits)
            }
            _ => v == op,
        }) {
            return Ok(index);
        }
        let id = self.graph.ops.len();
        if id >= 4096 {
            return Err("density graph exceeds 4096 instructions".into());
        }
        self.graph.ops.push(op);
        Ok(id)
    }

    /// Seed the same named stream for inline and referenced samplers.
    fn noise(&mut self, key: &str) -> Result<Id, String> {
        let key = qualified(key);
        if let Some(&id) = self.noises.get(&key) {
            return Ok(id);
        }
        let NoiseParams {
            first_octave: first,
            amplitudes,
        } = self.input.json("noise", &key)?;
        if amplitudes.is_empty()
            || amplitudes.len() > 33
            || !(-16..=16).contains(&first)
            || first + amplitudes.len() as i32 > 17
            || self.noises.len() >= 128
        {
            return Err(format!("invalid or excessive noise octaves: {key}"));
        }
        let mut rng = self.factory.from_hash(hash_of(&key));
        let id = self.graph.noises.len();
        self.graph.noises.push(NativeDoublePerlinNoise::new_java(
            &mut rng,
            &amplitudes,
            first,
        ));
        self.noises.insert(key, id);
        Ok(id)
    }

    /// A pending name is an ancestor, so revisiting it is a cycle.
    fn arg(&mut self, arg: &Arg, depth: usize) -> Result<Id, String> {
        if depth >= 96 || self.budget == 0 {
            return Err("density graph exceeds depth or work limit".into());
        }
        self.budget -= 1;
        match arg {
            Arg::Constant(n) => self.emit(Op::Const(*n)),
            Arg::Reference(name) => {
                let key = qualified(name);
                if let Some(slot) = self.refs.get(&key) {
                    return slot.ok_or_else(|| format!("cyclic density function {key}"));
                }
                self.refs.insert(key.clone(), None);
                let value = self.input.json("density_function", &key)?;
                let id = self.arg(&value, depth + 1)?;
                self.refs.insert(key, Some(id));
                Ok(id)
            }
            Arg::Inline(def) => self.def(def, depth + 1),
        }
    }

    /// Control values are registers too, including nested splines.
    fn spline(&mut self, spline: &SplineDef, depth: usize) -> Result<Id, String> {
        let coord = self.arg(&spline.coordinate, depth)?;
        if spline.points.is_empty() || spline.points.len() > self.budget {
            return Err("invalid spline point count".into());
        }
        self.budget -= spline.points.len();
        let mut knots = Vec::new();
        let mut last = f32::NEG_INFINITY;
        for p in &spline.points {
            let at = p.location as f32;
            let slope = p.derivative as f32;
            if !at.is_finite() || at <= last || !slope.is_finite() {
                return Err("invalid spline knots".into());
            }
            last = at;
            let value = match &p.value {
                SplineValue::Constant(n) if (*n as f32).is_finite() => self.emit(Op::Const(*n))?,
                SplineValue::Constant(_) => return Err("invalid spline value".into()),
                SplineValue::Nested(inner) => self.spline(inner, depth + 1)?,
            };
            knots.push(Knot { at, slope, value });
        }
        let idx = self.graph.splines.len();
        self.graph.splines.push(knots);
        self.emit(Op::Spline(coord, idx))
    }

    /// Erase only caches whose inputs already share a register.
    fn def(&mut self, def: &Def, d: usize) -> Result<Id, String> {
        use Def::*;
        let op = match def {
            Constant { argument } => Op::Const(*argument),
            Add {
                argument1: a,
                argument2: b,
            } => Op::Add(self.arg(a, d)?, self.arg(b, d)?),
            Mul {
                argument1: a,
                argument2: b,
            } => Op::Mul(self.arg(a, d)?, self.arg(b, d)?),
            Min {
                argument1: a,
                argument2: b,
            } => Op::Min(self.arg(a, d)?, self.arg(b, d)?),
            Max {
                argument1: a,
                argument2: b,
            } => Op::Max(self.arg(a, d)?, self.arg(b, d)?),
            Clamp { input, min, max } => {
                if min > max {
                    return Err("inverted clamp".into());
                }
                Op::Clamp(self.arg(input, d)?, *min, *max)
            }
            Abs { argument } => Op::Abs(self.arg(argument, d)?),
            Square { argument } => Op::Square(self.arg(argument, d)?),
            Cube { argument } => Op::Cube(self.arg(argument, d)?),
            Squeeze { argument } => Op::Squeeze(self.arg(argument, d)?),
            Invert { argument } => Op::Invert(self.arg(argument, d)?),
            HalfNegative { argument } => Op::Negative(self.arg(argument, d)?, 0.5),
            QuarterNegative { argument } => Op::Negative(self.arg(argument, d)?, 0.25),
            Noise {
                noise,
                xz_scale,
                y_scale,
            } => Op::Noise(self.noise(noise)?, *xz_scale, *y_scale),
            ShiftedNoise {
                noise,
                shift_x,
                shift_y,
                shift_z,
                xz_scale,
                y_scale,
            } => Op::Shifted(
                self.noise(noise)?,
                *xz_scale,
                *y_scale,
                [
                    self.arg(shift_x, d)?,
                    self.arg(shift_y, d)?,
                    self.arg(shift_z, d)?,
                ],
            ),
            YClampedGradient {
                from_y,
                to_y,
                from_value,
                to_value,
            } => {
                if from_y >= to_y {
                    return Err("inverted gradient".into());
                }
                Op::Gradient(f64::from(*from_y), f64::from(*to_y), *from_value, *to_value)
            }
            FlatCache { argument }
            | Cache2D { argument }
            | CacheOnce { argument }
            | BlendDensity { argument } => return self.arg(argument, d),
            Interpolated { argument } => Op::Interpolate(self.arg(argument, d)?),
            BlendAlpha {} => Op::Const(1.),
            BlendOffset {} => Op::Const(0.),
            RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => Op::Range(
                self.arg(input, d)?,
                *min_inclusive,
                *max_exclusive,
                self.arg(when_in_range, d)?,
                self.arg(when_out_of_range, d)?,
            ),
            Spline { spline } => return self.spline(spline, d),
            WeirdScaledSampler {
                input,
                noise,
                rarity_value_mapper,
            } => Op::Weird(
                self.arg(input, d)?,
                self.noise(noise)?,
                match rarity_value_mapper.as_str() {
                    "type_1" => true,
                    "type_2" => false,
                    _ => return Err("unknown rarity mapper".into()),
                },
            ),
            ShiftA { argument } => Op::ShiftA(self.noise(argument)?),
            ShiftB { argument } => Op::ShiftB(self.noise(argument)?),
            Shift { argument } => Op::Shift(self.noise(argument)?),
            OldBlendedNoise {
                xz_scale,
                y_scale,
                xz_factor,
                y_factor,
                smear_scale_multiplier,
            } => {
                if *xz_factor <= 0. || *y_factor <= 0. || self.graph.blended.len() >= 8 {
                    return Err("invalid or excessive blended noise".into());
                }
                let mut rng = self.factory.from_hash(hash_of("minecraft:terrain"));
                let id = self.graph.blended.len();
                self.graph.blended.push(BlendedNoise::new(
                    &mut rng,
                    *xz_scale,
                    *y_scale,
                    *xz_factor,
                    *y_factor,
                    *smear_scale_multiplier,
                ));
                Op::Blended(id)
            }
            EndIslands {} | FindTopSurface { .. } => {
                return Err("unsupported nested Overworld density function".into());
            }
        };
        self.emit(op)
    }
}

/// Short resource keys default to the vanilla namespace.
fn qualified(key: &str) -> String {
    if key.contains(':') {
        key.to_owned()
    } else {
        format!("minecraft:{key}")
    }
}
