//! What armour and its enchantments do to each damage cause, as measured on
//! BDS 1.26.51.
//!
//! `data/measured/armor_causes.json` has the damage a player took from
//! `/damage <player> 40 <cause>` for every cause of the command: wearing
//! nothing, four diamond pieces, and those with level IV of one enchantment.
//! What reduces a cause is read off by comparing the sets, so nothing is listed
//! here by hand; how much is the caller's ([`crate::armour`] has the armour
//! formula), and `unastar` replays the whole table.
//!
//! BDS refuses `suffocation` for players: what reduces it is not measured, and
//! [`reductions`] answers for it as for `drowning`.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::actor_components::body::ActorDamageCause;

/// The enchantments made for some causes, beside Protection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialProtection {
    Fire,
    Blast,
    Projectile,
    FeatherFalling,
}

/// What reduces the damage of a cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reductions {
    /// Armour points do.
    pub armour: bool,
    /// It falls on the head: a helmet takes a quarter first.
    pub on_the_head: bool,
    /// Protection does.
    pub protection: bool,
    pub special: Option<SpecialProtection>,
}

/// Not measured: like `drowning`.
const UNMEASURED: Reductions = Reductions {
    armour: false,
    on_the_head: false,
    protection: true,
    special: None,
};

#[derive(Deserialize)]
struct Table {
    rows: Vec<(ActorDamageCause, HashMap<String, Option<f32>>)>,
}

static CAUSES: LazyLock<Vec<(ActorDamageCause, Reductions)>> = LazyLock::new(|| {
    let table: Table = serde_json::from_str(include_str!("../data/measured/armor_causes.json"))
        .expect("the measured armour causes decode");
    let dealt = |row: &HashMap<String, Option<f32>>, set: &str| row.get(set).copied().flatten();
    // What four plain diamond pieces leave of a hit that falls on no head.
    let plain = table
        .rows
        .iter()
        .find(|(cause, _)| *cause == ActorDamageCause::EntityAttack)
        .and_then(|(_, row)| dealt(row, "diamond"))
        .expect("entity_attack is measured");
    table
        .rows
        .iter()
        .filter_map(|(cause, row)| {
            let bare = dealt(row, "none")?;
            let worn = dealt(row, "diamond")?;
            let less = |set: &str| dealt(row, set).is_some_and(|dealt| dealt < worn);
            let special = [
                ("fire_protection", SpecialProtection::Fire),
                ("blast_protection", SpecialProtection::Blast),
                ("projectile_protection", SpecialProtection::Projectile),
                ("feather_falling", SpecialProtection::FeatherFalling),
            ]
            .into_iter()
            .find(|(set, _)| less(set))
            .map(|(_, special)| special);
            let reductions = Reductions {
                armour: worn < bare,
                on_the_head: worn < plain,
                protection: less("protection"),
                special,
            };
            Some((*cause, reductions))
        })
        .collect()
});

/// What reduces damage of `cause`.
pub fn reductions(cause: ActorDamageCause) -> Reductions {
    CAUSES
        .iter()
        .find(|(measured, _)| *measured == cause)
        .map_or(UNMEASURED, |(_, reductions)| *reductions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sets_tell_the_causes_apart() {
        let causes = |of: &dyn Fn(&Reductions) -> bool| {
            let mut names: Vec<String> = CAUSES
                .iter()
                .filter(|(_, reductions)| of(reductions))
                .map(|(cause, _)| format!("{cause:?}"))
                .collect();
            names.sort_unstable();
            names
        };
        assert_eq!(CAUSES.len(), 35, "all but suffocation");
        assert_eq!(
            causes(&|r| r.on_the_head),
            ["Anvil", "FallingBlock", "Stalactite"]
        );
        assert_eq!(
            causes(&|r| !r.protection),
            ["SelfDestruct", "SonicBoom", "Starve", "Void"]
        );
        assert_eq!(
            causes(&|r| r.special == Some(SpecialProtection::Fire)),
            ["Fire", "FireTick", "Lava", "Magma"]
        );
        assert_eq!(
            causes(&|r| r.special == Some(SpecialProtection::Blast)),
            ["BlockExplosion", "EntityExplosion"]
        );
        assert_eq!(causes(&|r| r.armour).len(), 22);
    }
}
