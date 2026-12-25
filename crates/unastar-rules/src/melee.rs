//! Melee damage as BDS 1.26.51 deals it, for every hit a player makes (on a
//! mob or on another player). The caller looks up the held item's measured
//! damage (`unastar-data`'s melee table) and its enchantment levels.

/// Damage Sharpness adds per level, before rounding down.
pub const SHARPNESS_DAMAGE_PER_LEVEL: f32 = 1.25;

/// A player's melee damage: the held item's measured damage (the bare hand's
/// without one) plus `⌊1.25 × sharpness⌋`. Measured on BDS 1.26.51: a
/// diamond sword (8) with Sharpness I-V deals 9, 10, 11, 13 and 14 to a pig
/// (attack sweep) and to a player (PvP sweep), not 9.25 ... 14.25.
pub fn melee_damage(item_damage: f32, sharpness: u8) -> f32 {
    item_damage + (SHARPNESS_DAMAGE_PER_LEVEL * f32::from(sharpness)).floor()
}

/// Damage Smite, Bane of Arthropods and Impaling add per level to a hit on
/// what they work against, before rounding down. Unmeasured: the Minecraft
/// Wiki's Bedrock columns (2, 5, 7, 10, 12), which round as BDS rounds
/// Sharpness.
pub const TYPED_DAMAGE_PER_LEVEL: f32 = 2.5;

/// What Smite, Bane of Arthropods or Impaling of `level` adds to a hit on a
/// target it works against.
pub fn typed_damage(level: u8) -> f32 {
    (TYPED_DAMAGE_PER_LEVEL * f32::from(level)).floor()
}

/// A mace smashes after a fall of more than this many blocks. BDS 1.26.51
/// adds nothing to a hit late in a plain jump (PvP sweep, `crit|mace_fall`:
/// 6 x 1.5 = 9); the limit itself is the Minecraft Wiki's.
pub const SMASH_MIN_FALL: f64 = 1.5;

/// The damage a mace adds after falling `fall` blocks with Density of level
/// `density`: 4 for each of the first 3 blocks, 2 for each of the next 5 and
/// 1 for each after them, plus half a point per Density level and block.
/// `None` when the fall is too short for a smash. Unmeasured (Minecraft Wiki
/// "Mace", "Density").
pub fn smash_damage(fall: f64, density: u8) -> Option<f32> {
    if !fall.is_finite() || fall <= SMASH_MIN_FALL {
        return None;
    }
    let bonus = 4.0 * fall.min(3.0)
        + 2.0 * (fall - 3.0).clamp(0.0, 5.0)
        + (fall - 8.0).max(0.0)
        + 0.5 * f64::from(density) * fall;
    Some(bonus as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharpness_adds_whole_points_like_bds() {
        let hits: Vec<f32> = (0..=5).map(|level| melee_damage(8.0, level)).collect();
        assert_eq!(hits, [8.0, 9.0, 10.0, 11.0, 13.0, 14.0]);
        assert_eq!(melee_damage(1.0, 0), 1.0);
    }

    #[test]
    fn a_smash_grows_by_the_blocks_fallen() {
        assert_eq!(smash_damage(1.25, 5), None, "a jump is no smash");
        assert_eq!(smash_damage(f64::NAN, 0), None);
        assert_eq!(smash_damage(f64::INFINITY, 0), None);
        assert_eq!(smash_damage(3.0, 0), Some(12.0));
        assert_eq!(smash_damage(8.0, 0), Some(22.0));
        assert_eq!(smash_damage(20.0, 0), Some(34.0));
        assert_eq!(smash_damage(20.0, 4), Some(74.0));
    }
}
