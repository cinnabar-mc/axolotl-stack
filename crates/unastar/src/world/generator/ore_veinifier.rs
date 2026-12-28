//! Ore vein generation system for underground ore veins with filler blocks.
//!
//! This module implements Java Edition's OreVeinifier system which creates
//! large ore veins (copper and iron) with associated filler blocks (granite
//! and tuff respectively). This is where tuff and granite underground come from!
//!
//! ## Vein Types
//!
//! | Type   | Ore Block           | Raw Ore Block    | Filler Block | Y Range  |
//! |--------|---------------------|------------------|--------------|----------|
//! | COPPER | COPPER_ORE          | RAW_COPPER_BLOCK | GRANITE      | 0 to 50  |
//! | IRON   | DEEPSLATE_IRON_ORE  | RAW_IRON_BLOCK   | TUFF         | -60 to -8|
//!
//! ## Algorithm Overview
//!
//! The vein system uses three noise functions from the NoiseRouter:
//! - `vein_toggle` - Determines which vein type (positive = copper, negative = iron)
//! - `vein_ridged` - Creates ridged patterns for vein shape
//! - `vein_gap` - Adds gaps/breaks in veins
//!
//! At each position:
//! 1. Check if within Y range for a vein type
//! 2. Apply edge roundoff near Y boundaries
//! 3. Check veininess threshold (0.4)
//! 4. Random solidness check (0.7)
//! 5. Check ridged noise for vein shape
//! 6. Determine ore vs filler based on richness and gap noise

use crate::world::generator::density::FunctionContext;
use crate::world::generator::xoroshiro::PositionalRandomFactory;
use unastar_noise::features::java_blocks::states;

// ========== Constants from Java ==========

/// Veininess threshold - noise must exceed this for a vein to exist.
const VEININESS_THRESHOLD: f64 = 0.4;

/// Number of blocks from Y boundary where edge roundoff begins.
const EDGE_ROUNDOFF_BEGIN: i32 = 20;

/// Maximum edge roundoff value applied near Y boundaries.
const MAX_EDGE_ROUNDOFF: f64 = 0.2;

/// Probability of placing solid block in vein (vs skipping).
const VEIN_SOLIDNESS: f32 = 0.7;

/// Minimum richness for ore placement (at veininess threshold).
const MIN_RICHNESS: f64 = 0.1;

/// Maximum richness for ore placement (at high veininess).
const MAX_RICHNESS: f64 = 0.3;

/// Veininess threshold for maximum richness.
const MAX_RICHNESS_THRESHOLD: f64 = 0.6;

/// Chance of placing raw ore block instead of normal ore.
const CHANCE_OF_RAW_ORE_BLOCK: f32 = 0.02;

/// Gap noise threshold below which ore is skipped.
const SKIP_ORE_IF_GAP_NOISE_IS_BELOW: f64 = -0.3;

// ========== Vein Types ==========

/// Type of ore vein with associated blocks and Y range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VeinType {
    /// Copper veins with granite filler (Y: 0 to 50).
    Copper,
    /// Iron veins with tuff filler (Y: -60 to -8).
    Iron,
}

impl VeinType {
    /// Canonical Java ore state; the edition conversion happens after generation.
    pub fn ore(&self) -> u32 {
        match self {
            VeinType::Copper => u32::from(states::COPPER_ORE.0),
            VeinType::Iron => u32::from(states::DEEPSLATE_IRON_ORE.0),
        }
    }

    /// Get the raw ore block for this vein type.
    pub fn raw_ore_block(&self) -> u32 {
        match self {
            VeinType::Copper => u32::from(states::RAW_COPPER_BLOCK.0),
            VeinType::Iron => u32::from(states::RAW_IRON_BLOCK.0),
        }
    }

    /// Get the filler block for this vein type.
    pub fn filler(&self) -> u32 {
        match self {
            VeinType::Copper => u32::from(states::GRANITE.0),
            VeinType::Iron => u32::from(states::TUFF.0),
        }
    }

    /// Get the minimum Y coordinate for this vein type.
    pub fn min_y(&self) -> i32 {
        match self {
            VeinType::Copper => 0,
            VeinType::Iron => -60,
        }
    }

    /// Get the maximum Y coordinate for this vein type.
    pub fn max_y(&self) -> i32 {
        match self {
            VeinType::Copper => 50,
            VeinType::Iron => -8,
        }
    }
}

// ========== Ore Veinifier ==========

/// Native material decisions consume the active noise-cell sampler directly.
/// No duplicate corner buffer or unused registry reference is retained.
pub struct NativeOreVeinifier {
    ore_random: PositionalRandomFactory,
}

impl NativeOreVeinifier {
    pub fn new(ore_random: PositionalRandomFactory) -> Self {
        Self { ore_random }
    }

    /// `ridged` and `gap` remain lazy so failed thresholds do not sample them.
    #[inline]
    pub fn compute_with_samples(
        &self,
        ctx: &FunctionContext,
        toggle: f64,
        ridged: impl FnOnce() -> f64,
        gap: impl FnOnce() -> f64,
    ) -> Option<u32> {
        if !(-60..=50).contains(&ctx.block_y) {
            return None;
        }
        compute_material(ctx, &self.ore_random, toggle, ridged, gap)
    }
}

#[inline]
fn compute_material(
    ctx: &FunctionContext,
    ore_random: &PositionalRandomFactory,
    toggle: f64,
    ridged: impl FnOnce() -> f64,
    gap: impl FnOnce() -> f64,
) -> Option<u32> {
    let y = ctx.block_y;
    let vein_type = if toggle >= 0.0 {
        VeinType::Copper
    } else {
        VeinType::Iron
    };
    let dist_to_max = vein_type.max_y() - y;
    let dist_to_min = y - vein_type.min_y();
    if dist_to_min < 0 || dist_to_max < 0 {
        return None;
    }
    let edge_roundoff = clamp_map(
        dist_to_min.min(dist_to_max) as f64,
        0.0,
        EDGE_ROUNDOFF_BEGIN as f64,
        -MAX_EDGE_ROUNDOFF,
        0.0,
    );
    let veininess = toggle.abs();
    if veininess + edge_roundoff < VEININESS_THRESHOLD {
        return None;
    }
    let mut rng = ore_random.at(ctx.block_x, y, ctx.block_z);
    if rng.next_float() > VEIN_SOLIDNESS || ridged() >= 0.0 {
        return None;
    }
    let richness = clamp_map(
        veininess,
        VEININESS_THRESHOLD,
        MAX_RICHNESS_THRESHOLD,
        MIN_RICHNESS,
        MAX_RICHNESS,
    );
    let draw = rng.next_float();
    if f64::from(draw) < richness && gap() > SKIP_ORE_IF_GAP_NOISE_IS_BELOW {
        if rng.next_float() < CHANCE_OF_RAW_ORE_BLOCK {
            Some(vein_type.raw_ore_block())
        } else {
            Some(vein_type.ore())
        }
    } else {
        Some(vein_type.filler())
    }
}

// ========== Helper Functions ==========

/// Clamp and map a value from one range to another.
///
/// Equivalent to Java's Mth.clampedMap(value, fromMin, fromMax, toMin, toMax).
#[inline]
fn clamp_map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    let clamped = value.clamp(from_min, from_max);
    let t = (clamped - from_min) / (from_max - from_min);
    to_min + t * (to_max - to_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_richness_keeps_the_double_threshold_and_lazy_gap() {
        let factory = PositionalRandomFactory::new(0);
        let (ctx, draw, raw) = (0..4096)
            .find_map(|x| {
                let ctx = FunctionContext::new(x, 25, 0);
                let mut rng = factory.at(x, 25, 0);
                if rng.next_float() > VEIN_SOLIDNESS {
                    return None;
                }
                let draw = rng.next_float();
                (draw > 0.1 && draw < 0.3)
                    .then(|| (ctx, draw, rng.next_float() < CHANCE_OF_RAW_ORE_BLOCK))
            })
            .expect("deterministic positional stream has a richness-boundary sample");
        // A real f32 draw lies just below this f64 threshold, but rounding the
        // threshold back to f32 makes equality and incorrectly chooses filler.
        let richness = f64::from(draw) + 1e-10;
        let toggle = VEININESS_THRESHOLD
            + (richness - MIN_RICHNESS) / (MAX_RICHNESS - MIN_RICHNESS)
                * (MAX_RICHNESS_THRESHOLD - VEININESS_THRESHOLD);
        let gap_calls = std::cell::Cell::new(0);
        let native = NativeOreVeinifier::new(factory.clone());
        let actual = native.compute_with_samples(
            &ctx,
            toggle,
            || -0.1,
            || {
                gap_calls.set(gap_calls.get() + 1);
                1.0
            },
        );
        assert_eq!(
            actual,
            Some(if raw {
                u32::from(states::RAW_COPPER_BLOCK.0)
            } else {
                u32::from(states::COPPER_ORE.0)
            })
        );
        assert_eq!(gap_calls.get(), 1);
        assert!(
            draw >= richness as f32,
            "f32 rounding collapses the draw onto the richness boundary"
        );
        assert_eq!(
            native.compute_with_samples(
                &ctx,
                0.0,
                || panic!("failed veininess sampled ridged noise"),
                || panic!("failed veininess sampled gap noise")
            ),
            None
        );
    }

    #[test]
    fn test_clamp_map() {
        // At min: should return to_min
        assert!((clamp_map(0.0, 0.0, 20.0, -0.2, 0.0) - (-0.2)).abs() < 0.001);
        // At max: should return to_max
        assert!((clamp_map(20.0, 0.0, 20.0, -0.2, 0.0) - 0.0).abs() < 0.001);
        // Midpoint
        assert!((clamp_map(10.0, 0.0, 20.0, -0.2, 0.0) - (-0.1)).abs() < 0.001);
        // Below min: clamp to min
        assert!((clamp_map(-5.0, 0.0, 20.0, -0.2, 0.0) - (-0.2)).abs() < 0.001);
        // Above max: clamp to max
        assert!((clamp_map(30.0, 0.0, 20.0, -0.2, 0.0) - 0.0).abs() < 0.001);
    }
}
