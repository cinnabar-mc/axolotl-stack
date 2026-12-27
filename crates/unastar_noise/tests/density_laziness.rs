#![cfg(feature = "java-data")]
#![feature(portable_simd)]

use std::cell::Cell;
use std::simd::f64x4;
use unastar_noise::{FunctionContext, NoiseRef, NoiseSource, compute_vein_toggle_native_uncached};

#[derive(Default)]
struct CountingNoise {
    samples: Cell<usize>,
}

#[allow(clippy::too_many_arguments)]
impl NoiseSource for CountingNoise {
    const NATIVE_JAVA: bool = true;

    fn sample_beardifier(&self, _: i32, _: i32, _: i32) -> f64 {
        0.0
    }

    fn sample(&self, _noise: NoiseRef, _x: f64, _y: f64, _z: f64) -> f64 {
        self.samples.set(self.samples.get() + 1);
        0.375
    }

    fn sample_4(&self, _noise: NoiseRef, _x: f64x4, _y: f64x4, _z: f64x4) -> f64x4 {
        self.samples.set(self.samples.get() + 1);
        f64x4::splat(0.375)
    }

    fn sample_end_islands(&self, _block_x: i32, _block_z: i32) -> f64 {
        panic!("Overworld density fixture must not sample End islands")
    }

    fn sample_blended_noise(
        &self,
        _x: f64,
        _y: f64,
        _z: f64,
        _xz_scale: f64,
        _y_scale: f64,
        _xz_factor: f64,
        _y_factor: f64,
        _smear_scale_multiplier: f64,
    ) -> f64 {
        0.0
    }

    fn sample_blended_noise_4(
        &self,
        _x: f64,
        _y: f64x4,
        _z: f64,
        _xz_scale: f64,
        _y_scale: f64,
        _xz_factor: f64,
        _y_factor: f64,
        _smear_scale_multiplier: f64,
    ) -> f64x4 {
        f64x4::splat(0.0)
    }
}

#[test]
fn range_choice_does_not_sample_the_unselected_vein_branch() {
    for y in [-64, -61, 51, 319] {
        let noise = CountingNoise::default();
        let value = compute_vein_toggle_native_uncached(&FunctionContext::new(-17, y, 31), &noise);
        assert_eq!(value.to_bits(), 0.0_f64.to_bits(), "y={y}");
        assert_eq!(noise.samples.get(), 0, "unselected noise branch at y={y}");
    }
}

#[test]
fn range_choice_keeps_inclusive_lower_and_exclusive_upper_boundaries() {
    for y in [-60, -59, 0, 49, 50] {
        let noise = CountingNoise::default();
        let value = compute_vein_toggle_native_uncached(&FunctionContext::new(-17, y, 31), &noise);
        assert_eq!(value.to_bits(), 0.375_f64.to_bits(), "y={y}");
        assert_eq!(noise.samples.get(), 1, "selected noise branch at y={y}");
    }
}
