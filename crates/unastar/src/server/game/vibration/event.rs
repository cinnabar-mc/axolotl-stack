//! What can be heard, and how it reads on a comparator.

use serde_json::Value;

/// Something an actor or a block does that listeners hear.
///
/// The frequencies are the Minecraft Wiki's table for both editions ("Sculk
/// Sensor"), not measured on BDS. The names of the four a definition can emit
/// (`emit_vibration`) are the definition's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum GameEvent {
    Step,
    Swim,
    Flap,
    HitGround,
    Splash,
    ProjectileLand,
    ProjectileShoot,
    EntityAct,
    EntityInteract,
    Shear,
    EntityDamage,
    Eat,
    Drink,
    BlockClose,
    BlockDeactivate,
    ContainerClose,
    BlockOpen,
    BlockActivate,
    ContainerOpen,
    PrimeFuse,
    NoteBlockPlay,
    BlockChange,
    BlockDestroy,
    FluidPickup,
    BlockPlace,
    FluidPlace,
    EntityPlace,
    LightningStrike,
    EntityDie,
    Explode,
    /// Amethyst beside a sensor that went off, at the frequency it took: other
    /// sensors hear it.
    Resonate(u8),
    /// A sculk sensor's tendrils as it activates: only shriekers and wardens
    /// hear it.
    TendrilsClick,
    /// A shrieker: only wardens hear it.
    Shriek,
}

/// The events a definition names in `emit_vibration`.
const AUTHORED: [(&str, GameEvent); 4] = [
    ("entity_act", GameEvent::EntityAct),
    ("entity_die", GameEvent::EntityDie),
    ("entity_interact", GameEvent::EntityInteract),
    ("shear", GameEvent::Shear),
];

impl GameEvent {
    /// 1 to 15, or 0 for what no sensor hears.
    pub(crate) fn frequency(self) -> u8 {
        match self {
            Self::TendrilsClick | Self::Shriek => 0,
            Self::Resonate(frequency) => frequency,
            Self::Step | Self::Swim | Self::Flap => 1,
            Self::HitGround | Self::Splash | Self::ProjectileLand => 2,
            Self::ProjectileShoot => 3,
            Self::EntityAct => 4,
            Self::EntityInteract | Self::Shear => 6,
            Self::EntityDamage => 7,
            Self::Eat | Self::Drink => 8,
            Self::BlockClose | Self::BlockDeactivate | Self::ContainerClose => 9,
            Self::BlockOpen
            | Self::BlockActivate
            | Self::ContainerOpen
            | Self::PrimeFuse
            | Self::NoteBlockPlay => 10,
            Self::BlockChange => 11,
            Self::BlockDestroy | Self::FluidPickup => 12,
            Self::BlockPlace | Self::FluidPlace => 13,
            Self::EntityPlace | Self::LightningStrike => 14,
            Self::EntityDie | Self::Explode => 15,
        }
    }

    /// Whether nobody hears it from somebody who sneaks.
    pub(super) fn is_hushed_by_sneaking(self) -> bool {
        matches!(
            self,
            Self::Step | Self::Swim | Self::HitGround | Self::ProjectileShoot
        )
    }

    /// Where the event a definition's `emit_vibration` names is in
    /// [`AUTHORED`]; `None` for one the runtime does not know.
    pub(crate) fn authored_index(action: &Value) -> Option<u32> {
        let name = action.get("vibration")?.as_str()?;
        let index = AUTHORED.iter().position(|(known, _)| *known == name)?;
        u32::try_from(index).ok()
    }

    /// The event at `index` of [`AUTHORED`].
    pub(crate) fn authored(index: u32) -> Option<Self> {
        let (_, event) = AUTHORED.get(usize::try_from(index).ok()?)?;
        Some(*event)
    }
}
