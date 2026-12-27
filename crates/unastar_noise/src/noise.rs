//! Accurate Perlin and octave noise implementation based on cubiomes.
//! This implementation matches Minecraft's exact terrain generation algorithms.
//!
//! Uses portable SIMD for cross-platform vectorization.

use super::xoroshiro::Xoroshiro128;
use std::simd::Select;
use std::simd::StdFloat;
use std::simd::prelude::*;

mod native;
pub use native::{NativeDoublePerlinNoise, NativeOctave, NativeOctaveNoise};

/// The two draws noise initialisation needs (`nextDouble`, `nextInt(bound)`).
///
/// Implemented by the Xoroshiro source used for terrain and by
/// [`crate::features::random::WorldgenRandom`] (legacy-seeded noises such as
/// the biome info noise and noise-based block state providers).
pub trait NoiseRandom {
    fn noise_next_double(&mut self) -> f64;
    fn noise_next_int(&mut self, bound: u32) -> u32;
}

impl NoiseRandom for Xoroshiro128 {
    #[inline]
    fn noise_next_double(&mut self) -> f64 {
        self.next_double()
    }
    #[inline]
    fn noise_next_int(&mut self, bound: u32) -> u32 {
        self.next_int(bound)
    }
}

/// 3D Perlin noise generator - cubiomes-accurate implementation.
#[derive(Debug, Clone)]
pub struct PerlinNoise {
    /// Permutation of 0..256, written twice: a sum of two entries plus one
    /// indexes it without wrapping.
    pub d: [u8; 512],
    /// X offset
    pub a: f64,
    /// Y offset
    pub b: f64,
    /// Z offset
    pub c: f64,
    /// Amplitude multiplier
    pub amplitude: f64,
    /// Lacunarity (frequency multiplier)
    pub lacunarity: f64,
    /// Precomputed floor(b) mod 256
    h2: u8,
    /// Precomputed b - floor(b)
    d2: f64,
    /// Precomputed smoothstep(d2)
    t2: f64,
}

impl Default for PerlinNoise {
    fn default() -> Self {
        Self {
            d: [0; 512],
            a: 0.0,
            b: 0.0,
            c: 0.0,
            amplitude: 1.0,
            lacunarity: 1.0,
            h2: 0,
            d2: 0.0,
            t2: 0.0,
        }
    }
}

impl PerlinNoise {
    /// Initialize Perlin noise (`ImprovedNoise(RandomSource)`): three offsets, then a
    /// Fisher-Yates shuffle. Works with Xoroshiro and legacy `WorldgenRandom` sources.
    pub fn new<R: NoiseRandom>(rng: &mut R) -> Self {
        let a = rng.noise_next_double() * 256.0;
        let b = rng.noise_next_double() * 256.0;
        let c = rng.noise_next_double() * 256.0;

        // Initialize with identity
        let mut d: [u8; 512] = std::array::from_fn(|i| i as u8);

        // Fisher-Yates shuffle
        for i in 0..256 {
            let j = rng.noise_next_int(256 - i as u32) as usize + i;
            d.swap(i, j);
        }
        d.copy_within(..256, 256);

        // Precompute y-related values
        let (h2, d2) = cell(b);
        let t2 = d2 * d2 * d2 * (d2 * (d2 * 6.0 - 15.0) + 10.0);

        Self {
            d,
            a,
            b,
            c,
            amplitude: 1.0,
            lacunarity: 1.0,
            h2,
            d2,
            t2,
        }
    }

    /// Sample 3D Perlin noise - cubiomes-accurate (scalar).
    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        self.sample_with_lerp::<true>(x, y, z)
    }

    /// Native Java scalar arithmetic without fused interpolation. This is an
    /// explicit edition entrypoint; the calibrated fused sampler stays unchanged.
    #[inline]
    pub fn sample_java(&self, x: f64, y: f64, z: f64) -> f64 {
        self.sample_with_lerp::<false>(x, y, z)
    }

    #[inline]
    fn sample_with_lerp<const FUSED: bool>(&self, x: f64, y: f64, z: f64) -> f64 {
        // Handle y=0 special case (use precomputed values)
        let (d2, h2, t2) = if y == 0.0 {
            (self.d2, self.h2, self.t2)
        } else {
            let (h2, d2) = cell(y + self.b);
            let t2 = d2 * d2 * d2 * (d2 * (d2 * 6.0 - 15.0) + 10.0);
            (d2, h2, t2)
        };

        let (h1, d1) = cell(x + self.a);
        let (h3, d3) = cell(z + self.c);

        let t1 = d1 * d1 * d1 * (d1 * (d1 * 6.0 - 15.0) + 10.0);
        let t3 = d3 * d3 * d3 * (d3 * (d3 * 6.0 - 15.0) + 10.0);

        let corners = self.corners(self.edges(h1), h2, h3);
        interpolate::<FUSED>(corners, [d1, d2, d3], [t1, t2, t3])
    }

    /// Permutation entries of a cell's two X edges.
    #[inline(always)]
    fn edges(&self, xi: u8) -> [u8; 2] {
        let xi = usize::from(xi);
        [self.d[xi], self.d[xi + 1]]
    }

    /// Gradient hashes of a cell's corners: X varies fastest, then Y, then Z.
    #[inline(always)]
    fn corners(&self, [low, high]: [u8; 2], yi: u8, zi: u8) -> [u8; 8] {
        let d = &self.d;
        let sum = |a: u8, b: u8| usize::from(a) + usize::from(b);
        let (a, b) = (sum(low, yi), sum(high, yi));
        let (a0, a1) = (sum(d[a], zi), sum(d[a + 1], zi));
        let (b0, b1) = (sum(d[b], zi), sum(d[b + 1], zi));
        [
            d[a0],
            d[b0],
            d[a1],
            d[b1],
            d[a0 + 1],
            d[b0 + 1],
            d[a1 + 1],
            d[b1 + 1],
        ]
    }

    /// Sample 2D noise (y=0).
    #[inline]
    pub fn sample_2d(&self, x: f64, z: f64) -> f64 {
        self.sample(x, 0.0, z)
    }

    /// Sample noise with Y-smearing (for BlendedNoise).
    ///
    /// This matches Java's ImprovedNoise.noise(d, e, f, g, h) where:
    /// - g = yScale (smear scale)
    /// - h = y * scale (original y for clamping, NOT offset by yo)
    ///
    /// The smearing quantizes the Y fractional part to reduce noise sensitivity
    /// to Y changes, creating vertical stretching in terrain.
    ///
    /// Java algorithm (lines 37-62):
    /// ```java
    /// double j = e + this.yo;  // ONLY the y coord gets yo added
    /// int m = Mth.floor(j);
    /// double p = j - m;        // fractional y after offset
    /// double s;
    /// if (g != 0.0) {
    ///     double r = (h >= 0.0 && h < p) ? h : p;  // h is NOT offset by yo!
    ///     s = Mth.floor(r / g + 1.0E-7F) * g;
    /// } else {
    ///     s = 0.0;
    /// }
    /// return sampleAndLerp(l, m, n, o, p - s, q, p);
    /// ```
    #[inline]
    pub fn sample_smeared(&self, x: f64, y: f64, z: f64, y_scale: f64, y_orig: f64) -> f64 {
        self.sample_smeared_with_lerp::<true>(x, y, z, y_scale, y_orig)
    }

    #[inline]
    fn sample_smeared_with_lerp<const FUSED: bool>(
        &self,
        x: f64,
        y: f64,
        z: f64,
        y_scale: f64,
        y_orig: f64,
    ) -> f64 {
        // Add offsets (only to the sampling coordinates, NOT to y_orig)
        let (h1, d1) = cell(x + self.a);
        let (h2, d2) = cell(y + self.b); // Java: j = e + this.yo, m = Mth.floor(j), p = j - m
        let (h3, d3) = cell(z + self.c);

        // h in Java is NOT offset by yo - it's used directly for comparison
        // y_orig is the unmodified h value (e.g., h*o or e*o from BlendedNoise)
        let h = y_orig;

        // Java smearing logic:
        // if (h >= 0.0 && h < p) r = h; else r = p;
        // s = floor(r / g + epsilon) * g
        let s = if y_scale != 0.0 {
            let r = if h >= 0.0 && h < d2 { h } else { d2 };
            let epsilon = if FUSED {
                1.0e-7_f64
            } else {
                f64::from(1.0e-7_f32)
            };
            (r / y_scale + epsilon).floor() * y_scale
        } else {
            0.0
        };

        // d2_smeared is used for gradient computation
        // d2 (original) is used for smoothstep
        let d2_smeared = d2 - s;

        // Smoothstep uses ORIGINAL d2 (not smeared)
        let t1 = d1 * d1 * d1 * (d1 * (d1 * 6.0 - 15.0) + 10.0);
        let t2 = d2 * d2 * d2 * (d2 * (d2 * 6.0 - 15.0) + 10.0); // original d2
        let t3 = d3 * d3 * d3 * (d3 * (d3 * 6.0 - 15.0) + 10.0);

        // Gradients use SMEARED d2
        let corners = self.corners(self.edges(h1), h2, h3);
        interpolate::<FUSED>(corners, [d1, d2_smeared, d3], [t1, t2, t3])
    }

    /// [`Self::sample_smeared`] at four heights of one X and Z.
    ///
    /// * `y_scale` - Smear scale (same for all lanes)
    /// * `y_orig` - Original Y values for clamping comparison (NOT offset by yo)
    #[inline]
    pub fn sample_smeared_4(&self, x: f64, y: f64x4, z: f64, y_scale: f64, y_orig: f64x4) -> f64x4 {
        self.sample_smeared_4_with_lerp::<true>(x, y, z, y_scale, y_orig)
    }

    #[inline]
    fn sample_smeared_4_with_lerp<const FUSED: bool>(
        &self,
        x: f64,
        y: f64x4,
        z: f64,
        y_scale: f64,
        y_orig: f64x4,
    ) -> f64x4 {
        self.sample_column::<FUSED>(x, y, z, |d2| {
            if y_scale == 0.0 {
                return d2;
            }
            // Java: if (h >= 0.0 && h < p) r = h; else r = p;
            // Java: s = floor(r / g + epsilon) * g
            let scale = f64x4::splat(y_scale);
            let epsilon = f64x4::splat(if FUSED { 1.0e-7 } else { f64::from(1.0e-7_f32) });
            let use_y_orig = y_orig.simd_ge(f64x4::splat(0.0)) & y_orig.simd_lt(d2);
            let r = use_y_orig.select(y_orig, d2);
            d2 - (r / scale + epsilon).floor() * scale
        })
    }

    /// Four heights of one X and Z. The cell's X and Z lookups and fades are
    /// shared by all lanes, and lanes in the same cell share its gradients.
    /// `smear` maps the fractional Y to the one the gradients see.
    #[inline]
    fn sample_column<const FUSED: bool>(
        &self,
        x: f64,
        y: f64x4,
        z: f64,
        smear: impl Fn(f64x4) -> f64x4,
    ) -> f64x4 {
        let (h1, d1) = cell(x + self.a);
        let (h2, d2) = cells(y + f64x4::splat(self.b));
        let (h3, d3) = cell(z + self.c);
        let edges = self.edges(h1);
        let at = [f64x4::splat(d1), smear(d2), f64x4::splat(d3)];
        let fades = [
            f64x4::splat(smoothstep::<FUSED>(d1)),
            smoothstep_simd::<FUSED>(d2),
            f64x4::splat(smoothstep::<FUSED>(d3)),
        ];
        if h2 == [h2[0]; 4] {
            let corners = self.corners(edges, h2[0], h3);
            let corners = corners.map(|hash| u64x4::splat(hash.into()));
            return interpolate_simd::<FUSED>(corners, at, fades);
        }
        let corners = by_corner(h2.map(|h2| self.corners(edges, h2, h3)));
        interpolate_simd::<FUSED>(corners, at, fades)
    }

    /// Sample 4 noise values simultaneously using portable SIMD.
    ///
    /// Takes `f64x4` for all three axes, allowing any combination of inputs:
    /// - 4 different X, same Y (splatted), 4 different Z
    /// - Same X, 4 different Y, same Z
    /// - Any arbitrary combination
    #[inline]
    pub fn sample_4(&self, x: f64x4, y: f64x4, z: f64x4) -> f64x4 {
        self.sample_4_with_lerp::<true>(x, y, z)
    }

    /// Native Java arithmetic in four lanes, without scalar fallbacks or allocations.
    #[inline]
    pub fn sample_java_4(&self, x: f64x4, y: f64x4, z: f64x4) -> f64x4 {
        self.sample_4_with_lerp::<false>(x, y, z)
    }

    #[inline]
    fn sample_4_with_lerp<const FUSED: bool>(&self, x: f64x4, y: f64x4, z: f64x4) -> f64x4 {
        if let (Some(x), Some(z)) = (uniform(x), uniform(z)) {
            return self.sample_column::<FUSED>(x, y, z, |d2| d2);
        }
        let (h1, d1) = cells(x + f64x4::splat(self.a));
        let (h2, d2) = cells(y + f64x4::splat(self.b));
        let (h3, d3) = cells(z + f64x4::splat(self.c));
        let corners = std::array::from_fn(|i| self.corners(self.edges(h1[i]), h2[i], h3[i]));
        interpolate_simd::<FUSED>(
            by_corner(corners),
            [d1, d2, d3],
            [d1, d2, d3].map(smoothstep_simd::<FUSED>),
        )
    }

    /// Convenience: sample 4 points with arrays (converts to SIMD internally).
    #[inline]
    pub fn sample_4_arrays(&self, x: [f64; 4], y: f64, z: [f64; 4]) -> [f64; 4] {
        let result = self.sample_4(f64x4::from_array(x), f64x4::splat(y), f64x4::from_array(z));
        result.to_array()
    }
}

// =============================================================================
// SIMD Helper Functions (Portable)
// =============================================================================

/// The lattice cell of a coordinate modulo 256, and the position inside it.
#[inline(always)]
fn cells(value: f64x4) -> ([u8; 4], f64x4) {
    let floor = value.floor();
    let cell = floor.cast::<i32>().to_array();
    (cell.map(|cell| cell as u8), value - floor)
}

/// The value all four lanes hold, if it is the same to the bit.
#[inline(always)]
fn uniform(value: f64x4) -> Option<f64> {
    let bits = value.to_bits();
    (bits == u64x4::splat(bits[0])).then_some(value[0])
}

/// Turns each lane's corner hashes into each corner's lanes.
#[inline(always)]
fn by_corner(lanes: [[u8; 8]; 4]) -> [u64x4; 8] {
    std::array::from_fn(|corner| u64x4::from_array(lanes.map(|lane| lane[corner].into())))
}

/// Trilinear interpolation of the corners' gradients at `x, y, z` in the cell.
#[inline(always)]
fn interpolate_simd<const FUSED: bool>(
    corners: [u64x4; 8],
    [x, y, z]: [f64x4; 3],
    [t1, t2, t3]: [f64x4; 3],
) -> f64x4 {
    let one = f64x4::splat(1.0);
    let (x1, y1, z1) = (x - one, y - one, z - one);
    let edge = |corner: usize, y: f64x4, z: f64x4| {
        let low = indexed_lerp_simd(corners[corner], x, y, z);
        let high = indexed_lerp_simd(corners[corner + 1], x1, y, z);
        lerp_simd::<FUSED>(t1, low, high)
    };
    let near = lerp_simd::<FUSED>(t2, edge(0, y, z), edge(2, y1, z));
    let far = lerp_simd::<FUSED>(t2, edge(4, y, z1), edge(6, y1, z1));
    lerp_simd::<FUSED>(t3, near, far)
}

/// Smoothstep: t³(t(6t - 15) + 10)
#[inline(always)]
fn smoothstep_simd<const FUSED: bool>(d: f64x4) -> f64x4 {
    let six = f64x4::splat(6.0);
    let fifteen = f64x4::splat(15.0);
    let ten = f64x4::splat(10.0);

    // inner = (d * 6 - 15) * d + 10
    let inner = if FUSED {
        (d * six - fifteen).mul_add(d, ten)
    } else {
        (d * six - fifteen) * d + ten
    };
    // d³ * inner
    let d2 = d * d;
    d2 * d * inner
}

/// Linear interpolation: a + t * (b - a)
#[inline(always)]
fn lerp_simd<const FUSED: bool>(t: f64x4, a: f64x4, b: f64x4) -> f64x4 {
    if FUSED {
        t.mul_add(b - a, a)
    } else {
        a + t * (b - a)
    }
}

/// Branchless gradient selection (SIMD) by the low four bits of `h`.
///
/// Logic matches standard Perlin:
/// - u = (h < 8) ? x : y
/// - v = (h < 4) ? y : ((h == 12 || h == 14) ? x : z)
/// - result = ((h & 1) ? -u : u) + ((h & 2) ? -v : v)
#[inline(always)]
fn indexed_lerp_simd(h: u64x4, x: f64x4, y: f64x4, z: f64x4) -> f64x4 {
    let splat = u64x4::splat;
    let zero = splat(0);
    let u = (h & splat(8)).simd_eq(zero).select(x, y);
    let v = (h & splat(13)).simd_eq(splat(12)).select(x, z);
    let v = (h & splat(12)).simd_eq(zero).select(y, v);
    // Move the sign choices, bits 0 and 1, to the sign bit.
    let negate_u = h << splat(63);
    let negate_v = (h >> splat(1)) << splat(63);
    f64x4::from_bits(u.to_bits() ^ negate_u) + f64x4::from_bits(v.to_bits() ^ negate_v)
}

// =============================================================================
// Scalar Helper Functions
// =============================================================================

/// The lattice cell of a coordinate modulo 256, and the position inside it.
#[inline(always)]
fn cell(value: f64) -> (u8, f64) {
    let floor = value.floor();
    (floor as i32 as u8, value - floor)
}

/// Scalar twin of [`smoothstep_simd`], fused in the same place.
#[inline(always)]
fn smoothstep<const FUSED: bool>(d: f64) -> f64 {
    let inner = if FUSED {
        (d * 6.0 - 15.0).mul_add(d, 10.0)
    } else {
        (d * 6.0 - 15.0) * d + 10.0
    };
    d * d * d * inner
}

/// Trilinear interpolation of the corners' gradients at `x, y, z` in the cell.
#[inline(always)]
fn interpolate<const FUSED: bool>(
    corners: [u8; 8],
    [x, y, z]: [f64; 3],
    [t1, t2, t3]: [f64; 3],
) -> f64 {
    let edge = |corner: usize, y: f64, z: f64| {
        let low = indexed_lerp(corners[corner] & 15, x, y, z);
        let high = indexed_lerp(corners[corner + 1] & 15, x - 1.0, y, z);
        lerp_with::<FUSED>(t1, low, high)
    };
    let near = lerp_with::<FUSED>(t2, edge(0, y, z), edge(2, y - 1.0, z));
    let far = lerp_with::<FUSED>(t2, edge(4, y, z - 1.0), edge(6, y - 1.0, z - 1.0));
    lerp_with::<FUSED>(t3, near, far)
}

/// Indexed gradient function (scalar).
#[inline(always)]
fn indexed_lerp(idx: u8, x: f64, y: f64, z: f64) -> f64 {
    let u = if idx < 8 { x } else { y };
    let v = if idx < 4 {
        y
    } else if idx == 12 || idx == 14 {
        x
    } else {
        z
    };
    // Flipping sign bits keeps the random hash out of the branch predictor.
    let sign = |bit: u8| u64::from(idx >> bit) << 63;
    f64::from_bits(u.to_bits() ^ sign(0)) + f64::from_bits(v.to_bits() ^ sign(1))
}

#[inline(always)]
fn lerp_with<const FUSED: bool>(t: f64, a: f64, b: f64) -> f64 {
    if FUSED {
        t.mul_add(b - a, a)
    } else {
        a + t * (b - a)
    }
}

// =============================================================================
// Octave Noise
// =============================================================================

// Octave streams are resolved once when the sampler is seeded.

/// Multiple octaves of Perlin noise.
#[derive(Debug, Clone, Default)]
pub struct OctaveNoise<O = PerlinNoise> {
    /// Individual octaves
    pub octaves: Vec<O>,
}

impl OctaveNoise {
    /// Create octave noise with given amplitudes (cubiomes-accurate xOctaveInit).
    pub fn new(rng: &mut Xoroshiro128, amplitudes: &[f64], omin: i32) -> Self {
        // Precomputed persistence table for len = 0..10
        let persist_ini: [f64; 11] = [
            0.0,
            1.0,
            0.6666666666666666,
            0.5714285714285714,
            0.5333333333333333,
            0.5161290322580645,
            0.5079365079365079,
            0.503937007874016,
            0.5019607843137255,
            0.5009775171065493,
            0.500_488_281_25,
        ];

        let len = amplitudes.len();

        let persist = if len < persist_ini.len() {
            persist_ini[len]
        } else {
            (1 << len) as f64 / ((1 << len) - 1) as f64
        };

        let octaves = seeded_octaves(rng, amplitudes, omin, persist, |mut noise, amp, persist| {
            noise.amplitude = amp * persist;
            noise
        });

        Self { octaves }
    }

    /// Sample combined octave noise (scalar).
    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut value = 0.0;
        for octave in &self.octaves {
            let lf = octave.lacunarity;
            let ax = x * lf;
            let ay = y * lf;
            let az = z * lf;
            let pv = octave.sample(ax, ay, az);
            value += octave.amplitude * pv;
        }
        value
    }

    /// Sample 4 noise values simultaneously using portable SIMD.
    #[inline]
    pub fn sample_4(&self, x: f64x4, y: f64x4, z: f64x4) -> f64x4 {
        let mut values = f64x4::splat(0.0);

        for octave in &self.octaves {
            let lf = f64x4::splat(octave.lacunarity);
            let amp = f64x4::splat(octave.amplitude);

            // Scale coordinates
            let ax = x * lf;
            let ay = y * lf;
            let az = z * lf;

            // Accumulate with FMA
            values = amp.mul_add(octave.sample_4(ax, ay, az), values);
        }
        values
    }

    /// Convenience: sample 4 points with arrays.
    #[inline]
    pub fn sample_4_arrays(&self, x: [f64; 4], y: f64, z: [f64; 4]) -> [f64; 4] {
        let result = self.sample_4(f64x4::from_array(x), f64x4::splat(y), f64x4::from_array(z));
        result.to_array()
    }
}

fn seeded_octaves<O>(
    rng: &mut Xoroshiro128,
    amplitudes: &[f64],
    omin: i32,
    mut persistence: f64,
    mut weight: impl FnMut(PerlinNoise, f64, f64) -> O,
) -> Vec<O> {
    let x_lo = rng.next_long();
    let x_hi = rng.next_long();
    let mut lacunarity = 1.0;
    let mut octaves = Vec::new();
    for (index, &amplitude) in amplitudes.iter().enumerate() {
        if amplitude != 0.0 {
            let number = omin + index as i32;
            #[cfg(feature = "java-data")]
            let hash = crate::random_hashes::octave(number);
            #[cfg(not(feature = "java-data"))]
            let hash = crate::random_hash::hash_of(&format!("octave_{number}"));
            let mut octave_rng = Xoroshiro128::from_state(x_lo ^ hash.0, x_hi ^ hash.1);
            let mut perlin = PerlinNoise::new(&mut octave_rng);
            perlin.lacunarity = lacunarity;
            octaves.push(weight(perlin, amplitude, persistence));
        }
        lacunarity *= 2.0;
        persistence *= 0.5;
    }
    octaves
}

// =============================================================================
// Double Perlin Noise
// =============================================================================

/// Double Perlin noise (two octave noises combined) - cubiomes-accurate.
#[derive(Debug, Clone, Default)]
pub struct DoublePerlinNoise<O = PerlinNoise> {
    /// Amplitude for combination
    pub amplitude: f64,
    pub frequency: f64,
    /// First octave noise
    pub oct_a: OctaveNoise<O>,
    /// Second octave noise
    pub oct_b: OctaveNoise<O>,
}

impl DoublePerlinNoise {
    /// Create double Perlin noise (cubiomes-accurate xDoublePerlinInit).
    pub fn new(rng: &mut Xoroshiro128, amplitudes: &[f64], omin: i32) -> Self {
        let oct_a = OctaveNoise::new(rng, amplitudes, omin);
        let oct_b = OctaveNoise::new(rng, amplitudes, omin);

        // Count effective octaves (trim zeros)
        let mut len = amplitudes.len() as i32;
        for i in (0..amplitudes.len()).rev() {
            if amplitudes[i] == 0.0 {
                len -= 1;
            } else {
                break;
            }
        }
        for amp in amplitudes {
            if *amp == 0.0 {
                len -= 1;
            } else {
                break;
            }
        }

        // Amplitude lookup: (5/3) * len / (len + 1)
        let amp_ini: [f64; 11] = [
            0.0,
            0.8333333333333334,
            1.1111111111111112,
            1.25,
            1.3333333333333333,
            1.3888888888888888,
            1.4285714285714286,
            1.4583333333333333,
            1.4814814814814814,
            1.5,
            1.5151515151515151,
        ];

        let amplitude = if len >= 0 && (len as usize) < amp_ini.len() {
            amp_ini[len as usize]
        } else if len > 0 {
            (5.0 / 3.0) * len as f64 / (len as f64 + 1.0)
        } else {
            0.0
        };
        let frequency = 2.0f64.powi(omin);

        Self {
            amplitude,
            frequency,
            oct_a,
            oct_b,
        }
    }

    /// Sample double Perlin noise (scalar).
    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        const F: f64 = 337.0 / 331.0;
        let nx = x * self.frequency;
        let ny = y * self.frequency;
        let nz = z * self.frequency;

        let v = self.oct_a.sample(nx, ny, nz) + self.oct_b.sample(nx * F, ny * F, nz * F);
        v * self.amplitude
    }

    /// Sample 4 double Perlin noise values simultaneously using portable SIMD.
    #[inline]
    pub fn sample_4(&self, x: f64x4, y: f64x4, z: f64x4) -> f64x4 {
        let f = f64x4::splat(337.0 / 331.0);
        let freq = f64x4::splat(self.frequency);
        let amp = f64x4::splat(self.amplitude);

        let nx = x * freq;
        let ny = y * freq;
        let nz = z * freq;

        let va = self.oct_a.sample_4(nx, ny, nz);

        // B coordinates (slightly offset frequency)
        let nx_b = nx * f;
        let ny_b = ny * f;
        let nz_b = nz * f;

        let vb = self.oct_b.sample_4(nx_b, ny_b, nz_b);

        (va + vb) * amp
    }

    /// Convenience: sample 4 points with arrays.
    #[inline]
    pub fn sample_4_arrays(&self, x: [f64; 4], y: f64, z: [f64; 4]) -> [f64; 4] {
        let result = self.sample_4(f64x4::from_array(x), f64x4::splat(y), f64x4::from_array(z));
        result.to_array()
    }
}

// =============================================================================
// Blended Noise (OldBlendedNoise / base_3d_noise)
// =============================================================================

/// Legacy blended noise used for base_3d_noise in terrain generation.
///
/// This implements Java's BlendedNoise which blends between two limit noises
/// based on a main noise value. Uses 16 octaves for limit noises and 8 for main.
///
/// The algorithm:
/// 1. Sample mainNoise to get blend factor n (scaled to 0-1)
/// 2. If n >= 1.0, use only maxLimitNoise
/// 3. If n <= 0.0, use only minLimitNoise
/// 4. Otherwise, blend: lerp(n, minLimitNoise/512, maxLimitNoise/512)
/// 5. Final result: result / 128
///
/// Y-Smearing:
/// BlendedNoise uses a special "smearing" technique where the Y fractional part
/// is quantized to reduce sensitivity to Y changes. This creates the characteristic
/// vertical stretching in Minecraft terrain. The smear scale differs between main
/// noise (coarser, k = j/yFactor) and limit noises (finer, j = yMultiplier * smear).
#[derive(Debug, Clone)]
pub struct BlendedNoise {
    /// 16-octave noise for lower limit (octaves -15 to 0)
    min_limit: OctaveNoise,
    /// 16-octave noise for upper limit (octaves -15 to 0)
    max_limit: OctaveNoise,
    /// 8-octave noise for blending (octaves -7 to 0)
    main: OctaveNoise,
    /// Configuration
    xz_multiplier: f64,
    y_multiplier: f64,
    xz_factor: f64,
    y_factor: f64,
    /// Smear scale for limit noises (Java: j = yMultiplier * smearScaleMultiplier)
    limit_smear_scale: f64,
    /// Smear scale for main noise (Java: k = j / yFactor)
    main_smear_scale: f64,
}

impl BlendedNoise {
    /// Base multiplier for coordinates (matches Java's 684.412)
    const BASE_SCALE: f64 = 684.412;

    /// Create BlendedNoise with given parameters.
    ///
    /// This uses a simpler legacy initialization that directly creates Perlin noise
    /// for each octave without the MD5-based seeding used by DoublePerlinNoise.
    pub fn new<R: NoiseRandom>(
        rng: &mut R,
        xz_scale: f64,
        y_scale: f64,
        xz_factor: f64,
        y_factor: f64,
        smear_scale_multiplier: f64,
    ) -> Self {
        // Create 16 octaves for minLimitNoise (octaves -15 to 0)
        let min_limit = Self::create_legacy_octaves(rng, 16);
        // Create 16 octaves for maxLimitNoise (octaves -15 to 0)
        let max_limit = Self::create_legacy_octaves(rng, 16);
        // Create 8 octaves for mainNoise (octaves -7 to 0)
        let main = Self::create_legacy_octaves(rng, 8);

        // Java: j = yMultiplier * smearScaleMultiplier = 684.412 * y_scale * smear
        // Java: k = j / yFactor (smear scale for main noise)
        let limit_smear_scale = Self::BASE_SCALE * y_scale * smear_scale_multiplier; // j
        let main_smear_scale = limit_smear_scale / y_factor; // k

        Self {
            min_limit,
            max_limit,
            main,
            xz_multiplier: Self::BASE_SCALE * xz_scale,
            y_multiplier: Self::BASE_SCALE * y_scale,
            xz_factor,
            y_factor,
            limit_smear_scale, // j - for limit noises
            main_smear_scale,  // k - for main noise
        }
    }

    /// Create legacy octaves for BlendedNoise (no MD5 seeding).
    ///
    /// Java's createLegacyForBlendedNoise just creates sequential Perlin instances.
    fn create_legacy_octaves<R: NoiseRandom>(rng: &mut R, count: usize) -> OctaveNoise {
        let mut octaves = Vec::with_capacity(count);

        for _ in 0..count {
            // Each octave gets its own Perlin noise from the same RNG sequence
            let noise = PerlinNoise::new(rng);
            octaves.push(noise);
        }

        OctaveNoise { octaves }
    }

    /// Sample blended noise at a position (matches Java BlendedNoise.compute).
    ///
    /// The Java algorithm:
    /// 1. Sample mainNoise at coarser scale (divided by factor) to get blend factor n
    /// 2. Blend factor q = (n/10 + 1) / 2, clamped to [0, 1]
    /// 3. If q >= 1: use only maxLimitNoise
    /// 4. If q <= 0: use only minLimitNoise
    /// 5. Otherwise: blend between them
    /// 6. Final: clampedLerp(q, l/512, m/512) / 128
    ///
    /// Y-Smearing:
    /// Both main and limit noises use smeared sampling where the Y fractional part
    /// is quantized to reduce sensitivity to Y changes.
    /// - Main noise: smear scale = k = (yMultiplier * smear) / yFactor
    /// - Limit noises: smear scale = j = yMultiplier * smear
    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        self.sample_with_math::<true>(x, y, z)
    }

    #[inline]
    pub fn sample_java(&self, x: f64, y: f64, z: f64) -> f64 {
        self.sample_with_math::<false>(x, y, z)
    }

    #[inline]
    fn sample_with_math<const FUSED: bool>(&self, x: f64, y: f64, z: f64) -> f64 {
        // Scale coordinates by base multiplier (684.412 * scale)
        // Java: d = x * xzMultiplier, e = y * yMultiplier, f = z * xzMultiplier
        let dx = x * self.xz_multiplier;
        let dy = y * self.y_multiplier;
        let dz = z * self.xz_multiplier;

        // Coarser scale for main noise (divide by factor)
        // Java: g = d / xzFactor, h = e / yFactor, i = f / xzFactor
        let gx = dx / self.xz_factor;
        let gy = dy / self.y_factor;
        let gz = dz / self.xz_factor;

        // Sample main noise (8 octaves) - determines the blend factor
        // Java: for (int p = 0; p < 8; p++) {
        //     n += noise(wrap(g*o), wrap(h*o), wrap(i*o), k*o, h*o) / o;
        //     o /= 2.0;
        // }
        let mut n = 0.0;
        let mut o = 1.0;
        for p in 0..8 {
            if p < self.main.octaves.len() {
                // Main noise uses smeared sampling with k*o as smear scale, h*o as y_orig
                let sampled = self.main.octaves[p].sample_smeared_with_lerp::<FUSED>(
                    wrap_coord_with::<FUSED>(gx * o),
                    wrap_coord_with::<FUSED>(gy * o),
                    wrap_coord_with::<FUSED>(gz * o),
                    self.main_smear_scale * o, // k * o
                    gy * o,                    // h * o (not wrapped, used for clamping)
                );
                n += sampled / o;
            }
            o /= 2.0;
        }

        // Convert main noise to blend factor [0, 1]
        // Java: double q = (n / 10.0 + 1.0) / 2.0;
        let q = (n / 10.0 + 1.0) / 2.0;

        let use_max_only = q >= 1.0;
        let use_min_only = q <= 0.0;

        // Sample limit noises (16 octaves each)
        // Java: for (int r = 0; r < 16; r++) {
        //     l += noise(wrap(d*o), wrap(e*o), wrap(f*o), j*o, e*o) / o;
        //     o /= 2.0;
        // }
        let mut l = 0.0; // minLimitNoise sum
        let mut m = 0.0; // maxLimitNoise sum
        o = 1.0;

        for r in 0..16 {
            // Limit noises use smeared sampling with j*o as smear scale, e*o as y_orig
            if !use_max_only && r < self.min_limit.octaves.len() {
                l += self.min_limit.octaves[r].sample_smeared_with_lerp::<FUSED>(
                    wrap_coord_with::<FUSED>(dx * o),
                    wrap_coord_with::<FUSED>(dy * o),
                    wrap_coord_with::<FUSED>(dz * o),
                    self.limit_smear_scale * o, // j * o
                    dy * o,                     // e * o (not wrapped)
                ) / o;
            }

            if !use_min_only && r < self.max_limit.octaves.len() {
                m += self.max_limit.octaves[r].sample_smeared_with_lerp::<FUSED>(
                    wrap_coord_with::<FUSED>(dx * o),
                    wrap_coord_with::<FUSED>(dy * o),
                    wrap_coord_with::<FUSED>(dz * o),
                    self.limit_smear_scale * o, // j * o
                    dy * o,                     // e * o (not wrapped)
                ) / o;
            }

            o /= 2.0;
        }

        // Java: return Mth.clampedLerp(q, l / 512.0, m / 512.0) / 128.0;
        if FUSED {
            clamped_lerp(q, l / 512.0, m / 512.0) / 128.0
        } else {
            clamped_lerp_java(q, l / 512.0, m / 512.0) / 128.0
        }
    }

    /// Sample blended noise at 4 Y positions (SIMD).
    ///
    /// This is the performance-critical version that properly vectorizes
    /// all noise sampling across 4 Y positions.
    #[inline]
    pub fn sample_4(&self, x: f64, y: f64x4, z: f64) -> f64x4 {
        self.sample_4_with_math::<true>(x, y, z)
    }

    #[inline]
    pub fn sample_java_4(&self, x: f64, y: f64x4, z: f64) -> f64x4 {
        self.sample_4_with_math::<false>(x, y, z)
    }

    #[inline]
    fn sample_4_with_math<const FUSED: bool>(&self, x: f64, y: f64x4, z: f64) -> f64x4 {
        let one = f64x4::splat(1.0);
        let half = f64x4::splat(0.5);
        let ten = f64x4::splat(10.0);
        let zero = f64x4::splat(0.0);

        // Scale coordinates by base multiplier (684.412 * scale)
        let dx = x * self.xz_multiplier;
        let dy = y * f64x4::splat(self.y_multiplier);
        let dz = z * self.xz_multiplier;

        // Coarser scale for main noise (divide by factor)
        let gx = dx / self.xz_factor;
        let gy = if FUSED {
            y * f64x4::splat(self.y_multiplier / self.y_factor)
        } else {
            dy / f64x4::splat(self.y_factor)
        };
        let gz = dz / self.xz_factor;

        // Sample main noise (8 octaves) - determines the blend factor
        let mut n = f64x4::splat(0.0);
        let mut o = 1.0;
        for p in 0..8 {
            if p < self.main.octaves.len() {
                let o_v = f64x4::splat(o);
                // Main noise uses smeared sampling with k*o as smear scale, gy*o as y_orig
                let sampled = self.main.octaves[p].sample_smeared_4_with_lerp::<FUSED>(
                    wrap_coord_with::<FUSED>(gx * o),
                    wrap_coord_simd_with::<FUSED>(gy * o_v),
                    wrap_coord_with::<FUSED>(gz * o),
                    self.main_smear_scale * o, // k * o
                    gy * o_v,                  // h * o (not wrapped, used for clamping)
                );
                n += sampled / o_v;
            }
            o /= 2.0;
        }

        // Convert main noise to blend factor [0, 1]
        // Java: double q = (n / 10.0 + 1.0) / 2.0;
        let q = (n / ten + one) * half;

        // Create masks for early exit conditions
        let use_max_only = q.simd_ge(one);
        let use_min_only = q.simd_le(zero);
        let need_min = !use_max_only;
        let need_max = !use_min_only;
        let (any_min, any_max) = (need_min.any(), need_max.any());

        // Sample limit noises (16 octaves each)
        let mut l = f64x4::splat(0.0); // minLimitNoise sum
        let mut m = f64x4::splat(0.0); // maxLimitNoise sum
        o = 1.0;

        for r in 0..16 {
            let o_v = f64x4::splat(o);
            let inv_o = f64x4::splat(1.0 / o);

            // Both limits sample the same coordinates.
            let orig = dy * o_v; // e * o (not wrapped)
            let wx = wrap_coord_with::<FUSED>(dx * o);
            let wy = wrap_coord_simd_with::<FUSED>(orig);
            let wz = wrap_coord_with::<FUSED>(dz * o);
            let smear = self.limit_smear_scale * o; // j * o

            // Sample min_limit noise if any lane needs it
            if r < self.min_limit.octaves.len() && any_min {
                let sample = self.min_limit.octaves[r]
                    .sample_smeared_4_with_lerp::<FUSED>(wx, wy, wz, smear, orig);
                // Only accumulate for lanes that need min
                l = need_min.select(l + sample * inv_o, l);
            }

            // Sample max_limit noise if any lane needs it
            if r < self.max_limit.octaves.len() && any_max {
                let sample = self.max_limit.octaves[r]
                    .sample_smeared_4_with_lerp::<FUSED>(wx, wy, wz, smear, orig);
                // Only accumulate for lanes that need max
                m = need_max.select(m + sample * inv_o, m);
            }

            o /= 2.0;
        }

        // Java: return Mth.clampedLerp(q, l / 512.0, m / 512.0) / 128.0;
        let l_scaled = l / f64x4::splat(512.0);
        let m_scaled = m / f64x4::splat(512.0);
        if FUSED {
            clamped_lerp_simd(q, l_scaled, m_scaled) / f64x4::splat(128.0)
        } else {
            let result = l_scaled + q * (m_scaled - l_scaled);
            q.simd_lt(zero)
                .select(l_scaled, q.simd_gt(one).select(m_scaled, result))
                / f64x4::splat(128.0)
        }
    }
}

/// Calibrated fused terrain coordinate mapping into [0, 2^25).
/// Native Java entrypoints use the separate centered mapping below.
#[inline]
fn wrap_coord(value: f64) -> f64 {
    const RANGE: f64 = 33554432.0; // 2^25
    value - ((value / RANGE).floor() * RANGE)
}

/// Below this magnitude [`wrap_coord_java`] returns its argument. Half its range
/// would be too much: just under it `value / RANGE + 0.5` rounds up to one.
const UNWRAPPED: f64 = 16_777_215.0;

/// Native centered wrapping, kept separate from the calibrated fused backend.
#[inline]
fn wrap_coord_java(value: f64) -> f64 {
    const RANGE: f64 = 33_554_432.0;
    if value.abs() < UNWRAPPED {
        return value;
    }
    value - (value / RANGE + 0.5).floor() * RANGE
}

#[inline]
fn wrap_coord_java_simd(value: f64x4) -> f64x4 {
    if value.abs().simd_lt(f64x4::splat(UNWRAPPED)).all() {
        return value;
    }
    let range = f64x4::splat(33_554_432.0);
    value - (value / range + f64x4::splat(0.5)).floor() * range
}

/// SIMD version of wrap_coord for 4 values.
#[inline]
fn wrap_coord_simd(value: f64x4) -> f64x4 {
    let range = f64x4::splat(33554432.0); // 2^25
    value - ((value / range).floor() * range)
}

/// Clamped linear interpolation.
#[inline]
fn clamped_lerp(t: f64, a: f64, b: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    a + t * (b - a)
}

#[inline]
fn clamped_lerp_java(t: f64, a: f64, b: f64) -> f64 {
    if t < 0.0 {
        a
    } else if t > 1.0 {
        b
    } else {
        a + t * (b - a)
    }
}

#[inline]
fn wrap_coord_with<const FUSED: bool>(value: f64) -> f64 {
    if FUSED {
        wrap_coord(value)
    } else {
        wrap_coord_java(value)
    }
}

#[inline]
fn wrap_coord_simd_with<const FUSED: bool>(value: f64x4) -> f64x4 {
    if FUSED {
        wrap_coord_simd(value)
    } else {
        wrap_coord_java_simd(value)
    }
}

/// SIMD clamped linear interpolation.
#[inline]
fn clamped_lerp_simd(t: f64x4, a: f64x4, b: f64x4) -> f64x4 {
    let zero = f64x4::splat(0.0);
    let one = f64x4::splat(1.0);
    let t_clamped = t.simd_max(zero).simd_min(one);
    t_clamped.mul_add(b - a, a)
}

// =============================================================================
// Simplex Noise
// =============================================================================

/// Simplex noise generator matching Java's SimplexNoise.
///
/// Used for End island generation and some special terrain features.
#[derive(Debug, Clone)]
pub struct SimplexNoise {
    /// Permutation table (512 entries for easy wrapping).
    p: [i32; 512],
    /// X offset
    pub xo: f64,
    /// Y offset
    pub yo: f64,
    /// Z offset
    pub zo: f64,
}

impl SimplexNoise {
    /// Gradient vectors for simplex noise (16 directions).
    const GRADIENT: [[i32; 3]; 16] = [
        [1, 1, 0],
        [-1, 1, 0],
        [1, -1, 0],
        [-1, -1, 0],
        [1, 0, 1],
        [-1, 0, 1],
        [1, 0, -1],
        [-1, 0, -1],
        [0, 1, 1],
        [0, -1, 1],
        [0, 1, -1],
        [0, -1, -1],
        [1, 1, 0],
        [0, -1, 1],
        [-1, 1, 0],
        [0, -1, -1],
    ];

    /// F2 constant: 0.5 * (sqrt(3) - 1)
    const F2: f64 = 0.3660254037844386;
    /// G2 constant: (3 - sqrt(3)) / 6
    const G2: f64 = 0.21132486540518713;
    /// F3 constant: 1/3
    const F3: f64 = 0.3333333333333333;
    /// G3 constant: 1/6
    const G3: f64 = 0.16666666666666666;

    /// Create a new SimplexNoise (`SimplexNoise(RandomSource)`).
    pub fn new<R: NoiseRandom>(rng: &mut R) -> Self {
        let xo = rng.noise_next_double() * 256.0;
        let yo = rng.noise_next_double() * 256.0;
        let zo = rng.noise_next_double() * 256.0;

        let mut p = [0i32; 512];

        // Initialize with identity permutation
        for (i, slot) in p.iter_mut().enumerate().take(256) {
            *slot = i as i32;
        }

        // Fisher-Yates shuffle (matching Java's exact algorithm)
        for i in 0..256 {
            let j = rng.noise_next_int(256 - i as u32) as usize;
            p.swap(i, j + i);
        }

        Self { p, xo, yo, zo }
    }

    /// Create a SimplexNoise from Java's legacy (LCG) random, as the fixed-seed biome
    /// climate noises are.
    pub fn from_legacy(rng: &mut crate::xoroshiro::JavaRandom) -> Self {
        let xo = rng.next_double() * 256.0;
        let yo = rng.next_double() * 256.0;
        let zo = rng.next_double() * 256.0;
        let mut p = [0i32; 512];
        for (i, slot) in p.iter_mut().enumerate().take(256) {
            *slot = i as i32;
        }
        for i in 0..256 {
            let j = rng.next_int(256 - i as u32) as usize;
            p.swap(i, j + i);
        }
        Self { p, xo, yo, zo }
    }

    /// Get permutation value with wrapping.
    #[inline(always)]
    fn p(&self, i: i32) -> i32 {
        self.p[(i & 0xFF) as usize]
    }

    /// Dot product with gradient vector.
    #[inline(always)]
    fn dot(grad: &[i32; 3], x: f64, y: f64, z: f64) -> f64 {
        grad[0] as f64 * x + grad[1] as f64 * y + grad[2] as f64 * z
    }

    /// Calculate corner contribution for 3D simplex noise.
    #[inline(always)]
    fn get_corner_noise_3d(&self, grad_idx: i32, x: f64, y: f64, z: f64, falloff: f64) -> f64 {
        let h = falloff - x * x - y * y - z * z;
        if h < 0.0 {
            0.0
        } else {
            let h = h * h;
            h * h * Self::dot(&Self::GRADIENT[(grad_idx % 12) as usize], x, y, z)
        }
    }

    /// Sample 2D simplex noise.
    pub fn get_value_2d(&self, x: f64, y: f64) -> f64 {
        let f = (x + y) * Self::F2;
        let i = (x + f).floor() as i32;
        let j = (y + f).floor() as i32;

        let g = (i + j) as f64 * Self::G2;
        let h = i as f64 - g;
        let k = j as f64 - g;
        let l = x - h;
        let m = y - k;

        // Determine which simplex we're in
        let (n, o) = if l > m { (1, 0) } else { (0, 1) };

        // Offsets for middle corner
        let p = l - n as f64 + Self::G2;
        let q = m - o as f64 + Self::G2;

        // Offsets for last corner
        let r = l - 1.0 + 2.0 * Self::G2;
        let s = m - 1.0 + 2.0 * Self::G2;

        // Hash coordinates
        let t = i & 0xFF;
        let u = j & 0xFF;
        let v = (self.p(t + self.p(u)) % 12) as usize;
        let w = (self.p(t + n + self.p(u + o)) % 12) as usize;
        let x_idx = (self.p(t + 1 + self.p(u + 1)) % 12) as usize;

        // Calculate contributions from the three corners
        let corner0 = self.get_corner_noise_3d(v as i32, l, m, 0.0, 0.5);
        let corner1 = self.get_corner_noise_3d(w as i32, p, q, 0.0, 0.5);
        let corner2 = self.get_corner_noise_3d(x_idx as i32, r, s, 0.0, 0.5);

        70.0 * (corner0 + corner1 + corner2)
    }

    /// Sample 3D simplex noise.
    pub fn get_value_3d(&self, x: f64, y: f64, z: f64) -> f64 {
        let h = (x + y + z) * Self::F3;
        let i = (x + h).floor() as i32;
        let j = (y + h).floor() as i32;
        let k = (z + h).floor() as i32;

        let m = (i + j + k) as f64 * Self::G3;
        let n = i as f64 - m;
        let o = j as f64 - m;
        let p = k as f64 - m;
        let q = x - n;
        let r = y - o;
        let s = z - p;

        // Determine which simplex we're in
        let (t, u, v, w, x_off, y_off): (i32, i32, i32, i32, i32, i32);
        if q >= r {
            if r >= s {
                t = 1;
                u = 0;
                v = 0;
                w = 1;
                x_off = 1;
                y_off = 0;
            } else if q >= s {
                t = 1;
                u = 0;
                v = 0;
                w = 1;
                x_off = 0;
                y_off = 1;
            } else {
                t = 0;
                u = 0;
                v = 1;
                w = 1;
                x_off = 0;
                y_off = 1;
            }
        } else if r < s {
            t = 0;
            u = 0;
            v = 1;
            w = 0;
            x_off = 1;
            y_off = 1;
        } else if q < s {
            t = 0;
            u = 1;
            v = 0;
            w = 0;
            x_off = 1;
            y_off = 1;
        } else {
            t = 0;
            u = 1;
            v = 0;
            w = 1;
            x_off = 1;
            y_off = 0;
        }

        // Offsets for second corner
        let z_off = q - t as f64 + Self::G3;
        let aa = r - u as f64 + Self::G3;
        let ab = s - v as f64 + Self::G3;

        // Offsets for third corner
        let ac = q - w as f64 + 2.0 * Self::G3;
        let ad = r - x_off as f64 + 2.0 * Self::G3;
        let ae = s - y_off as f64 + 2.0 * Self::G3;

        // Offsets for fourth corner
        let af = q - 1.0 + 0.5;
        let ag = r - 1.0 + 0.5;
        let ah = s - 1.0 + 0.5;

        // Hash coordinates
        let ai = i & 0xFF;
        let aj = j & 0xFF;
        let ak = k & 0xFF;

        let al = self.p(ai + self.p(aj + self.p(ak))) % 12;
        let am = self.p(ai + t + self.p(aj + u + self.p(ak + v))) % 12;
        let an = self.p(ai + w + self.p(aj + x_off + self.p(ak + y_off))) % 12;
        let ao = self.p(ai + 1 + self.p(aj + 1 + self.p(ak + 1))) % 12;

        // Calculate contributions from the four corners
        let ap = self.get_corner_noise_3d(al, q, r, s, 0.6);
        let aq = self.get_corner_noise_3d(am, z_off, aa, ab, 0.6);
        let ar = self.get_corner_noise_3d(an, ac, ad, ae, 0.6);
        let as_ = self.get_corner_noise_3d(ao, af, ag, ah, 0.6);

        32.0 * (ap + aq + ar + as_)
    }
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simplex_noise_deterministic() {
        // Test that simplex noise is deterministic with same seed
        let mut rng1 = Xoroshiro128::from_seed(12345);
        let mut rng2 = Xoroshiro128::from_seed(12345);

        let noise1 = SimplexNoise::new(&mut rng1);
        let noise2 = SimplexNoise::new(&mut rng2);

        // Same seed should produce same results
        assert_eq!(noise1.get_value_2d(0.0, 0.0), noise2.get_value_2d(0.0, 0.0));
        assert_eq!(noise1.get_value_2d(1.5, 2.5), noise2.get_value_2d(1.5, 2.5));
        assert_eq!(
            noise1.get_value_3d(1.0, 2.0, 3.0),
            noise2.get_value_3d(1.0, 2.0, 3.0)
        );
    }

    #[test]
    fn test_simplex_noise_range() {
        // Simplex noise should produce finite values
        let mut rng = Xoroshiro128::from_seed(42);
        let noise = SimplexNoise::new(&mut rng);

        for x in -10..10 {
            for y in -10..10 {
                let value_2d = noise.get_value_2d(x as f64 * 0.5, y as f64 * 0.5);
                assert!(
                    value_2d.is_finite() && value_2d.abs() <= 100.0,
                    "2D simplex value {} out of expected range at ({}, {})",
                    value_2d,
                    x,
                    y
                );

                let value_3d = noise.get_value_3d(x as f64 * 0.5, y as f64 * 0.5, 0.0);
                assert!(
                    value_3d.is_finite() && value_3d.abs() <= 100.0,
                    "3D simplex value {} out of expected range at ({}, {}, 0)",
                    value_3d,
                    x,
                    y
                );
            }
        }
    }

    #[test]
    fn test_perlin_noise_deterministic() {
        // Test that noise is deterministic with same seed
        let mut rng1 = Xoroshiro128::from_seed(12345);
        let mut rng2 = Xoroshiro128::from_seed(12345);

        let noise1 = PerlinNoise::new(&mut rng1);
        let noise2 = PerlinNoise::new(&mut rng2);

        // Same seed should produce same results
        assert_eq!(noise1.sample(0.0, 0.0, 0.0), noise2.sample(0.0, 0.0, 0.0));
        assert_eq!(noise1.sample(1.5, 2.5, 3.5), noise2.sample(1.5, 2.5, 3.5));
    }

    #[test]
    fn test_perlin_noise_range() {
        // Perlin noise should be in reasonable range
        let mut rng = Xoroshiro128::from_seed(42);
        let noise = PerlinNoise::new(&mut rng);

        for x in -10..10 {
            for z in -10..10 {
                let value = noise.sample(x as f64 * 0.5, 0.0, z as f64 * 0.5);
                assert!(
                    (-2.0..=2.0).contains(&value),
                    "Noise value {} out of expected range at ({}, {})",
                    value,
                    x,
                    z
                );
            }
        }
    }

    #[test]
    fn test_sample_4_matches_scalar() {
        // Test that SIMD sample_4 produces same results as scalar sample
        let mut rng = Xoroshiro128::from_seed(98765);
        let noise = PerlinNoise::new(&mut rng);

        // Test various coordinates
        let test_coords: [([f64; 4], f64, [f64; 4]); 5] = [
            ([0.0, 1.0, 2.0, 3.0], 0.0, [0.0, 0.0, 0.0, 0.0]),
            ([0.0, 0.0, 0.0, 0.0], 0.0, [0.0, 1.0, 2.0, 3.0]),
            ([0.5, 1.5, 2.5, 3.5], 0.0, [0.5, 1.5, 2.5, 3.5]),
            ([-1.0, 0.0, 1.0, 2.0], 0.0, [-2.0, -1.0, 0.0, 1.0]),
            ([10.0, 20.0, 30.0, 40.0], 0.0, [5.0, 15.0, 25.0, 35.0]),
        ];

        for (x, y, z) in test_coords {
            let simd_results = noise.sample_4_arrays(x, y, z);
            for i in 0..4 {
                let scalar_result = noise.sample(x[i], y, z[i]);
                let diff = (simd_results[i] - scalar_result).abs();
                assert!(
                    diff < 1e-10,
                    "SIMD and scalar mismatch at ({}, {}, {}): SIMD={}, scalar={}, diff={}",
                    x[i],
                    y,
                    z[i],
                    simd_results[i],
                    scalar_result,
                    diff
                );
            }
        }
    }

    #[test]
    fn test_sample_4_with_nonzero_y() {
        // Test sample_4 with non-zero y coordinate
        let mut rng = Xoroshiro128::from_seed(11111);
        let noise = PerlinNoise::new(&mut rng);

        let x = [0.0, 1.0, 2.0, 3.0];
        let y = 1.5;
        let z = [0.0, 1.0, 2.0, 3.0];

        let simd_results = noise.sample_4_arrays(x, y, z);
        for i in 0..4 {
            let scalar_result = noise.sample(x[i], y, z[i]);
            let diff = (simd_results[i] - scalar_result).abs();
            assert!(
                diff < 1e-10,
                "SIMD and scalar mismatch with y={}: SIMD={}, scalar={}, diff={}",
                y,
                simd_results[i],
                scalar_result,
                diff
            );
        }
    }

    #[test]
    fn test_sample_4_varying_y() {
        // Test sample_4 with different Y values for each lane
        let mut rng = Xoroshiro128::from_seed(22222);
        let noise = PerlinNoise::new(&mut rng);

        let x = f64x4::from_array([0.0, 1.0, 2.0, 3.0]);
        let y = f64x4::from_array([0.0, 0.5, 1.0, 1.5]);
        let z = f64x4::from_array([0.0, 1.0, 2.0, 3.0]);

        let simd_results = noise.sample_4(x, y, z).to_array();

        // Compare each lane against scalar
        let x_arr = x.to_array();
        let y_arr = y.to_array();
        let z_arr = z.to_array();

        for i in 0..4 {
            let scalar_result = noise.sample(x_arr[i], y_arr[i], z_arr[i]);
            let diff = (simd_results[i] - scalar_result).abs();
            assert!(
                diff < 1e-10,
                "SIMD and scalar mismatch at lane {}: SIMD={}, scalar={}, diff={}",
                i,
                simd_results[i],
                scalar_result,
                diff
            );
        }
    }

    #[test]
    fn the_permutation_table_is_a_permutation_written_twice() {
        let noise = PerlinNoise::new(&mut Xoroshiro128::from_seed(54321));
        let mut sorted = noise.d[..256].to_vec();
        sorted.sort_unstable();
        assert!(sorted.into_iter().eq(0..=255));
        assert_eq!(noise.d[..256], noise.d[256..]);
    }

    /// Coordinates where a shared-cell kernel could go wrong: cell borders,
    /// signed zeros, both wrapping limits and beyond, and random ones between.
    struct Coordinates(Xoroshiro128);

    impl Coordinates {
        fn one(&mut self) -> f64 {
            const EDGES: [f64; 7] = [
                0.0,
                1.0,
                255.0,
                256.0,
                UNWRAPPED,
                16_777_216.0,
                33_554_432.0,
            ];
            let value = match self.0.next_int(6) {
                0 => {
                    let edge = EDGES[self.0.next_int(7) as usize];
                    // Up to three representable values away.
                    f64::from_bits(
                        edge.to_bits()
                            .saturating_add_signed(i64::from(self.0.next_int(7)) - 3),
                    )
                }
                1 => f64::from(self.0.next_int(4096)) * 0.25,
                2 => self.0.next_double() * 1.0e-12,
                3 => self.0.next_double() * 5.0e9,
                4 => self.0.next_double() * 3.0e7,
                _ => self.0.next_double() * 600.0,
            };
            if self.0.next_int(2) == 0 {
                value
            } else {
                -value
            }
        }

        /// Heights in one cell, in different cells, all equal or unrelated.
        fn lanes(&mut self) -> [f64; 4] {
            let first = self.one();
            let step = [0.0, 0.015625, 0.3, 8.0][self.0.next_int(4) as usize];
            match self.0.next_int(3) {
                0 => [first; 4].map(|_| self.one()),
                _ => std::array::from_fn(|lane| first + lane as f64 * step),
            }
        }
    }

    /// One lane of the four-lane samplers as Java writes `ImprovedNoise`, every
    /// lookup wrapped and nothing shared.
    fn reference<const FUSED: bool>(
        noise: &PerlinNoise,
        [x, y, z]: [f64; 3],
        smear: Option<(f64, f64)>,
    ) -> f64 {
        let split = |value: f64| (value.floor() as i32, value - value.floor());
        let ((xi, x), (yi, y), (zi, z)) =
            (split(x + noise.a), split(y + noise.b), split(z + noise.c));
        let smeared = match smear {
            Some((scale, h)) if scale != 0.0 => {
                let r = if h >= 0.0 && h < y { h } else { y };
                let epsilon = if FUSED { 1.0e-7 } else { f64::from(1.0e-7_f32) };
                y - (r / scale + epsilon).floor() * scale
            }
            _ => y,
        };
        let p = |i: i32| i32::from(noise.d[(i & 255) as usize]);
        let gradient = |dx: i32, dy: i32, dz: i32| {
            // Cells past the range of an `i32` saturate, then wrap.
            let next = |cell: i32, d: i32| cell.wrapping_add(d) & 255;
            let hash = p(p(p(next(xi, dx)) + next(yi, dy)) + next(zi, dz)) & 15;
            let (x, y, z) = (
                x - f64::from(dx),
                smeared - f64::from(dy),
                z - f64::from(dz),
            );
            let u = if hash < 8 { x } else { y };
            let v = match hash {
                0..4 => y,
                12 | 14 => x,
                _ => z,
            };
            (if hash & 1 == 0 { u } else { -u }) + (if hash & 2 == 0 { v } else { -v })
        };
        let lerp = |t: f64, a: f64, b: f64| {
            if FUSED {
                t.mul_add(b - a, a)
            } else {
                a + t * (b - a)
            }
        };
        let fade = |t: f64| {
            let inner = t * 6.0 - 15.0;
            t * t
                * t
                * if FUSED {
                    inner.mul_add(t, 10.0)
                } else {
                    inner * t + 10.0
                }
        };
        let edge = |dy, dz| lerp(fade(x), gradient(0, dy, dz), gradient(1, dy, dz));
        let face = |dz| lerp(fade(y), edge(0, dz), edge(1, dz));
        lerp(fade(z), face(0), face(1))
    }

    fn perlin_lanes_match_the_reference<const FUSED: bool>() {
        let mut at = Coordinates(Xoroshiro128::from_seed(1));
        for seed in 0..40 {
            let noise = PerlinNoise::new(&mut Xoroshiro128::from_seed(seed));
            for _ in 0..500 {
                let (x, z, ys, hs) = (at.one(), at.one(), at.lanes(), at.lanes());
                let y = f64x4::from_array(ys);
                let expected = ys.map(|y| reference::<FUSED>(&noise, [x, y, z], None).to_bits());
                let column = noise.sample_4_with_lerp::<FUSED>(f64x4::splat(x), y, f64x4::splat(z));
                assert_eq!(column.to_bits().to_array(), expected, "{x} {ys:?} {z}");

                let (xs, zs) = (at.lanes(), at.lanes());
                let mixed: [u64; 4] = std::array::from_fn(|i| {
                    reference::<FUSED>(&noise, [xs[i], ys[i], zs[i]], None).to_bits()
                });
                let lanes = noise.sample_4_with_lerp::<FUSED>(xs.into(), y, zs.into());
                assert_eq!(lanes.to_bits().to_array(), mixed, "{xs:?} {ys:?} {zs:?}");

                let scale = [0.0, 0.125, 4.277575, 684.412][at.0.next_int(4) as usize];
                let expected: [u64; 4] = std::array::from_fn(|i| {
                    reference::<FUSED>(&noise, [x, ys[i], z], Some((scale, hs[i]))).to_bits()
                });
                let smeared = noise.sample_smeared_4_with_lerp::<FUSED>(x, y, z, scale, hs.into());
                assert_eq!(
                    smeared.to_bits().to_array(),
                    expected,
                    "{x} {ys:?} {z} scale {scale} from {hs:?}"
                );
            }
        }
    }

    #[test]
    fn shared_cells_match_the_scalar_reference_to_the_bit() {
        perlin_lanes_match_the_reference::<false>();
        perlin_lanes_match_the_reference::<true>();
    }

    /// Java's own scalar path wraps, sums and blends the same way.
    #[test]
    fn native_octave_lanes_match_their_scalar_samplers_to_the_bit() {
        let mut at = Coordinates(Xoroshiro128::from_seed(2));
        for seed in 0..20 {
            let mut rng = Xoroshiro128::from_seed(seed);
            let normal = NativeDoublePerlinNoise::new_java(&mut rng, &[1.5, 0.0, 1.0, 0.7], -5);
            let blended = BlendedNoise::new(&mut rng, 0.25, 0.125, 80.0, 160.0, 8.0);
            for _ in 0..200 {
                let (x, z, ys) = (at.one(), at.one(), at.lanes());
                let y = f64x4::from_array(ys);
                let expected = ys.map(|y| normal.sample_java(x, y, z).to_bits());
                let column = normal.sample_java_4(f64x4::splat(x), y, f64x4::splat(z));
                assert_eq!(column.to_bits().to_array(), expected, "{x} {ys:?} {z}");

                let (xs, zs) = (at.lanes(), at.lanes());
                let mixed: [u64; 4] =
                    std::array::from_fn(|i| normal.sample_java(xs[i], ys[i], zs[i]).to_bits());
                let lanes = normal.sample_java_4(xs.into(), y, zs.into());
                assert_eq!(lanes.to_bits().to_array(), mixed, "{xs:?} {ys:?} {zs:?}");

                let expected = ys.map(|y| blended.sample_java(x, y, z).to_bits());
                let column = blended.sample_java_4(x, y, z);
                assert_eq!(column.to_bits().to_array(), expected, "{x} {ys:?} {z}");
            }
        }
    }

    /// The unwrapped range must end before Java's formula first wraps, which is
    /// just below 2^24 and not at it.
    #[test]
    fn small_coordinates_skip_only_wraps_that_change_nothing() {
        const RANGE: f64 = 33_554_432.0;
        let java = |value: f64| value - (value / RANGE + 0.5).floor() * RANGE;
        let below = 16_777_216.0_f64.next_down();
        assert_ne!(java(below), below);

        let mut at = Coordinates(Xoroshiro128::from_seed(3));
        let edges = [
            0.0,
            below,
            UNWRAPPED,
            UNWRAPPED.next_down(),
            UNWRAPPED.next_up(),
        ];
        let random = (0..20_000).map(|_| at.one());
        for value in edges.into_iter().flat_map(|v| [v, -v]).chain(random) {
            let expected = java(value).to_bits();
            assert_eq!(wrap_coord_java(value).to_bits(), expected, "{value}");
            for other in [1.0, RANGE] {
                let lanes = wrap_coord_java_simd(f64x4::from_array([other, value, other, value]));
                assert_eq!(lanes[1].to_bits(), expected, "{value} beside {other}");
            }
        }
    }

    /// Digests recorded from the gather kernels that sampled every lane apart.
    #[test]
    fn samplers_keep_their_recorded_bits() {
        const RECORDED: [u64; 6] = [
            0x8ca9_e336_91c3_f89a,
            0x4a07_8166_8047_150f,
            0x2449_b61d_0656_6102,
            0x35b7_2321_3712_2162,
            0xe43e_afd8_722a_9cbb,
            0x0aa8_3e79_3924_22e6,
        ];
        let mut rng = Xoroshiro128::from_seed(114_862_964_781_274_189);
        let perlin = PerlinNoise::new(&mut rng);
        let blended = BlendedNoise::new(&mut rng, 0.25, 0.375, 80.0, 60.0, 8.0);
        let digest = |sample: &dyn Fn(f64, f64x4, f64) -> f64x4| {
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for column in -40..40 {
                let (x, z) = (
                    f64::from(column) * 1021.3,
                    f64::from(column * column) * -77.7,
                );
                for batch in 0..12 {
                    let y = std::array::from_fn(|i| f64::from(batch * 4 + i as i32) * 8.0 - 64.0);
                    for bits in sample(x, f64x4::from_array(y), z).to_bits().to_array() {
                        hash = (hash ^ bits).wrapping_mul(0x0100_0000_01b3);
                    }
                }
            }
            hash
        };
        let splat = f64x4::splat;
        let actual = [
            digest(&|x, y, z| perlin.sample_4(splat(x), y * splat(0.01), splat(z))),
            digest(&|x, y, z| perlin.sample_4(splat(x) + y, y, splat(z) - y)),
            digest(&|x, y, z| perlin.sample_java_4(splat(x), y * splat(0.01), splat(z))),
            digest(&|x, y, z| perlin.sample_java_4(splat(x) + y, y, splat(z) - y)),
            digest(&|x, y, z| blended.sample_4(x, y, z)),
            digest(&|x, y, z| blended.sample_java_4(x, y, z)),
        ];
        assert_eq!(actual, RECORDED);
    }

    #[test]
    fn test_perlin_noise_z_variation() {
        // This test ensures noise varies along Z axis
        let mut rng = Xoroshiro128::from_seed(42);
        let noise = PerlinNoise::new(&mut rng);

        // Sample at same X,Y but different Z values
        let v1 = noise.sample(5.0, 5.0, 0.0);
        let v2 = noise.sample(5.0, 5.0, 1.0);
        let v3 = noise.sample(5.0, 5.0, 2.0);

        // Values should differ
        assert!(
            (v1 - v2).abs() > 0.001 || (v2 - v3).abs() > 0.001,
            "Noise should vary along Z axis: v1={}, v2={}, v3={}",
            v1,
            v2,
            v3
        );
    }

    #[test]
    fn test_perlin_noise_all_axes_variation() {
        // More comprehensive test for variation along all axes
        let mut rng = Xoroshiro128::from_seed(12345);
        let noise = PerlinNoise::new(&mut rng);

        // Test X variation
        let x1 = noise.sample(0.0, 5.0, 5.0);
        let x2 = noise.sample(1.0, 5.0, 5.0);
        assert!(
            (x1 - x2).abs() > 0.0001,
            "Noise should vary along X axis: x1={}, x2={}",
            x1,
            x2
        );

        // Test Y variation
        let y1 = noise.sample(5.0, 0.0, 5.0);
        let y2 = noise.sample(5.0, 1.0, 5.0);
        assert!(
            (y1 - y2).abs() > 0.0001,
            "Noise should vary along Y axis: y1={}, y2={}",
            y1,
            y2
        );

        // Test Z variation
        let z1 = noise.sample(5.0, 5.0, 0.0);
        let z2 = noise.sample(5.0, 5.0, 1.0);
        assert!(
            (z1 - z2).abs() > 0.0001,
            "Noise should vary along Z axis: z1={}, z2={}",
            z1,
            z2
        );
    }

    #[test]
    fn test_octave_sample_4_matches_scalar() {
        let mut rng = Xoroshiro128::from_seed(33333);
        let noise = OctaveNoise::new(&mut rng, &[1.0, 0.5, 0.25], -3);

        let x = f64x4::from_array([0.0, 1.0, 2.0, 3.0]);
        let y = f64x4::splat(0.5);
        let z = f64x4::from_array([0.0, 1.0, 2.0, 3.0]);

        let simd_results = noise.sample_4(x, y, z).to_array();
        let x_arr = x.to_array();
        let z_arr = z.to_array();

        for i in 0..4 {
            let scalar_result = noise.sample(x_arr[i], 0.5, z_arr[i]);
            let diff = (simd_results[i] - scalar_result).abs();
            assert!(
                diff < 1e-9,
                "OctaveNoise SIMD/scalar mismatch at lane {}: SIMD={}, scalar={}, diff={}",
                i,
                simd_results[i],
                scalar_result,
                diff
            );
        }
    }

    #[test]
    fn test_double_perlin_sample_4_matches_scalar() {
        let mut rng = Xoroshiro128::from_seed(44444);
        let noise = DoublePerlinNoise::new(&mut rng, &[1.0, 1.0], -5);

        let x = f64x4::from_array([0.0, 10.0, 20.0, 30.0]);
        let y = f64x4::splat(5.0);
        let z = f64x4::from_array([0.0, 10.0, 20.0, 30.0]);

        let simd_results = noise.sample_4(x, y, z).to_array();
        let x_arr = x.to_array();
        let z_arr = z.to_array();

        for i in 0..4 {
            let scalar_result = noise.sample(x_arr[i], 5.0, z_arr[i]);
            let diff = (simd_results[i] - scalar_result).abs();
            assert!(
                diff < 1e-9,
                "DoublePerlinNoise SIMD/scalar mismatch at lane {}: SIMD={}, scalar={}, diff={}",
                i,
                simd_results[i],
                scalar_result,
                diff
            );
        }
    }
}
