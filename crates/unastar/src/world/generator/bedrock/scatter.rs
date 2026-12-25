//! Coordinate distributions used by compiled feature rules and scatter
//! features (`uniform`, `triangle`, `gaussian`, `inverse_gaussian`,
//! `fixed_grid`, `jittered_grid`), over the extent `[a, b]` as written in
//! the data:
//!
//! - `uniform`: `a + next_int(b - a)`, upper-exclusive; no draw (and `a`)
//!   for an empty or reversed extent;
//! - `triangle`: `a + next_int(r / 2 + 1) + next_int(r - r / 2 + 1)` with
//!   `r = b - a`;
//! - `gaussian`: `a + h + (next_int(h) - next_int(h))` with `h = (b - a) / 2`;
//! - `inverse_gaussian`: the same two draws `g`; `a - g` when negative,
//!   `b - g` when positive, and a coin flip between `a` and `b` at zero.
//!
//! Measured on the natural seed-12345 BDS world (see the codegen README): in
//! its roofed forest the decoration chains run 20-iteration gaussian scatters
//! on the same random as the trees, and the first diverging tree moved from
//! the second to the fifth iteration of chunk (4,-5); predicted copper-vein
//! centres (triangle y) have native copper within three blocks 400 of 1,056
//! times, against 123 with the earlier formula. Inverse gaussian (unused by
//! vanilla data) is **unmeasured**; the grids reproduce the behaviour the
//! Bedrock Wiki documents, not a capture of ours (see [`fixed_grid`]).

use super::rng::BedrockRandom;

/// Uniform integer in `[a, b)`; `a`, without a draw, when `b <= a`.
#[inline]
pub fn uniform(rng: &mut BedrockRandom, a: i32, b: i32) -> i32 {
    if b > a { a + rng.next_int(b - a) } else { a }
}

/// Sum of two uniforms over the two halves of `[a, b]`: peaked at the centre.
#[inline]
pub fn triangle(rng: &mut BedrockRandom, a: i32, b: i32) -> i32 {
    let r = b - a;
    let low = r / 2;
    let high = r - low;
    let mut v = a;
    if r >= -1 {
        v += rng.next_int(low + 1);
    }
    if high >= 0 {
        v += rng.next_int(high + 1);
    }
    v
}

/// Bedrock's integer "gaussian": the difference of two uniforms below `n`.
#[inline]
fn gaussian_int(rng: &mut BedrockRandom, n: i32) -> i32 {
    rng.next_int(n) - rng.next_int(n)
}

/// Centre of `[a, b]` plus [`gaussian_int`] of the half width.
#[inline]
pub fn gaussian(rng: &mut BedrockRandom, a: i32, b: i32) -> i32 {
    let half = (b - a) / 2;
    a + half + gaussian_int(rng, half)
}

/// [`gaussian_int`] folded outwards: most mass near `a` and `b`.
#[inline]
pub fn inverse_gaussian(rng: &mut BedrockRandom, a: i32, b: i32) -> i32 {
    let g = gaussian_int(rng, (b - a) / 2);
    match g.cmp(&0) {
        std::cmp::Ordering::Less => a - g,
        std::cmp::Ordering::Greater => b - g,
        std::cmp::Ordering::Equal => {
            if rng.next_bool() {
                b
            } else {
                a
            }
        }
    }
}

/// Fixed grid: the offset of cell `index` over `[a, b]` (both inclusive), and
/// how often the grid has wrapped by then, which is the index of the next grid
/// axis.
///
/// The cell is the remainder of `a + offset + step * index` by the number of
/// blocks in the extent, with the sign of the dividend. So an extent below zero
/// keeps its negative cells for the first pass only, and an extent that does
/// not contain zero is moved next to it (`[13, 21]` covers `0..=8`).
#[inline]
pub fn fixed_grid(a: i32, b: i32, step: i32, offset: i32, index: i32) -> (i32, i32) {
    let blocks = (b - a).abs() + 1;
    let along = offset + step.max(1) * index;
    ((a.min(b) + along) % blocks, along / blocks)
}

/// Jittered grid: cell `index` plus a uniform offset inside the cell.
#[inline]
pub fn jittered_grid(
    rng: &mut BedrockRandom,
    a: i32,
    b: i32,
    step: i32,
    offset: i32,
    index: i32,
) -> (i32, i32) {
    let (cell, wraps) = fixed_grid(a, b, step, offset, index);
    (cell + rng.next_int(step.max(1)), wraps)
}

/// Molang coordinate offset: nearest integer, with half ties away from zero.
/// Conversion precedes translation by the input position (BDS marker controls).
#[inline]
pub fn coord(v: f32) -> i32 {
    v.round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distributions_stay_inside_their_extent() {
        let mut r = BedrockRandom::new(7);
        for _ in 0..5_000 {
            assert!((-3..8).contains(&uniform(&mut r, -3, 8)));
            for f in [triangle, gaussian, inverse_gaussian] {
                let v = f(&mut r, -3, 8);
                assert!((-3..=8).contains(&v), "{v}");
            }
        }
    }

    /// The black-box behaviour the Bedrock Wiki documents for grids
    /// (<https://wiki.bedrock.dev/world-generation/feature-types>).
    #[test]
    fn grids_step_wrap_and_carry() {
        let cells = |a, b, step, offset, n| -> Vec<(i32, i32)> {
            (0..n).map(|i| fixed_grid(a, b, step, offset, i)).collect()
        };
        // 21 iterations over [0, 15]: the 17th starts the next row.
        let row = cells(0, 15, 1, 0, 21);
        assert_eq!((row[0], row[15], row[16]), ((0, 0), (15, 0), (0, 1)));
        assert_eq!(row[20], (4, 1));
        // An extent away from zero is moved next to it.
        let range = |a, b| {
            let first = cells(a, b, 1, 0, b - a + 1);
            let low = first.iter().map(|c| c.0).min().unwrap();
            let high = first.iter().map(|c| c.0).max().unwrap();
            (low, high)
        };
        assert_eq!(range(13, 21), (0, 8));
        assert_eq!(range(-7, -2), (-5, 0));
        assert!(
            [(13, 21), (-7, -2)]
                .iter()
                .all(|&(a, b)| cells(a, b, 1, 0, 1)[0].1 == 0)
        );
        // Negative cells belong to the first pass only.
        let around_zero: Vec<i32> = cells(-1, 1, 1, 0, 7).iter().map(|c| c.0).collect();
        assert_eq!(around_zero, [-1, 0, 1, 2, 0, 1, 2]);
    }
}
