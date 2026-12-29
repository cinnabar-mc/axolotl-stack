//! How vanilla items take enchantments, and the enchanting table's offers.
//!
//! An item's enchantment slots and enchantability come from its
//! `minecraft:enchantable` component or from
//! `unastar-data/data/measured/enchantable_items.json`
//! ([`unastar_data::enchantable`]). Which enchantments an enchanting level
//! gives is [`unastar_rules::enchanting`], shared with loot and mob gear.
//!
//! The offers are a function of the player's enchanting seed, the item and the
//! bookshelves (decision 0075). They reproduce every offer BDS 1.26.51 made
//! in the captures (`testdata/bds-enchanting-offers.json`: 61 states, 183
//! offers with their costs, enchantments and names):
//! - the seed seeds the game's generator ([`BedrockRandom`]);
//! - `base = 1 + next(8) + b / 2 + next(b + 1)` for `b` bookshelves; the offers
//!   cost `max(base / 3, 1)`, `base * 2 / 3 + 1` and `max(base, 2 b)`;
//! - then each offer draws its enchantments at its cost, without treasure, and
//!   its name, `3 + next(2)` words each followed by a space;
//! - an offer may carry no enchantment and may cost less than its position;
//! - the seed stays until the player enchants something.

use rand::rngs::StdRng;
use rand::{RngCore, SeedableRng};
use unastar_data::{enchantable, stations};
use unastar_rules::enchanting::{EnchantmentInstance, ItemEnchanting, select_enchantments, slot};

use super::ItemStack;
use super::enchant::{enchantment_list, item_tag, with_enchantments, with_item_tag};
use crate::registry::ItemRegistry;
use crate::registry::item::ItemEntry;
use crate::world::bedrock_random::BedrockRandom;

/// Slot bits of a `minecraft:enchantable` slot name used by vanilla items.
fn component_slot(name: &str) -> Option<u32> {
    Some(match name {
        "none" => 0,
        "melee_spear" => slot::MELEE_SPEAR,
        _ => return None,
    })
}

/// Enchantment slots and enchantability of `item`; `None` when they are not
/// known, and for books (see [`table_enchanting`] and [`anvil_slots`]).
pub fn item_enchanting(item: &ItemEntry) -> Option<ItemEnchanting> {
    match &item.components().enchantable {
        Some(enchantable) => Some(ItemEnchanting {
            slots: component_slot(&enchantable.slot)?,
            value: enchantable.value,
        }),
        None => enchantable::item(item.identifier()),
    }
}

/// Whether `item` is the plain book the table enchants.
fn is_plain_book(item: &ItemEntry) -> bool {
    item.identifier() == enchantable::books().plain.item
}

/// Whether `item` is the enchanted book.
pub fn is_enchanted_book(item: &ItemEntry) -> bool {
    item.identifier() == enchantable::books().enchanted.item
}

/// How the enchanting table enchants `item`: as [`item_enchanting`], and a
/// plain book with every slot.
pub fn table_enchanting(item: &ItemEntry) -> Option<ItemEnchanting> {
    if is_plain_book(item) {
        Some(enchantable::books().plain.enchanting())
    } else {
        item_enchanting(item)
    }
}

/// The enchantment slots an anvil adds to on `item`: as [`item_enchanting`],
/// and every slot on an enchanted book. 0 for an item that takes none.
pub fn anvil_slots(item: &ItemEntry) -> u32 {
    if is_enchanted_book(item) {
        enchantable::books().enchanted.enchanting().slots
    } else {
        item_enchanting(item).map_or(0, |facts| facts.slots)
    }
}

/// One enchanting-table offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// Experience levels the player needs to have.
    pub cost: i32,
    /// What the enchant applies, by enchantment list and then in the order
    /// drawn. May be empty.
    pub enchantments: Vec<EnchantmentInstance>,
    /// The display name.
    pub name: String,
}

/// The three offers for `stack` with `bookshelves` around the table and the
/// player's enchanting `seed`; `None` when the table does not enchant it:
/// an item without slots or enchantability, or one already enchanted.
pub fn offers(stack: &ItemStack, bookshelves: u8, seed: u32) -> Option<[Offer; 3]> {
    let facts = stack.item().and_then(table_enchanting)?;
    if stack.is_empty()
        || facts.slots == 0
        || facts.value <= 0
        || !enchantment_list(stack).is_empty()
    {
        return None;
    }
    let shelves = i32::from(bookshelves.min(stations::enchanting().max_bookshelves));
    let mut random = BedrockRandom::new(seed);
    let base = 1 + random.next_int(8) + shelves / 2 + random.next_int(shelves + 1);
    let costs = [(base / 3).max(1), base * 2 / 3 + 1, base.max(shelves * 2)];
    Some(costs.map(|cost| Offer {
        cost,
        enchantments: select_enchantments(facts, cost, false, &mut random),
        name: offer_name(&mut random),
    }))
}

/// Three or four words, each followed by a space.
fn offer_name(random: &mut BedrockRandom) -> String {
    let words = &stations::enchanting().name_words;
    let mut name = String::new();
    for _ in 0..3 + random.next_int(2) {
        // `next_int` stays below its bound, the number of words.
        name.push_str(&words[random.next_int(words.len() as i32) as usize]);
        name.push(' ');
    }
    name
}

/// A new enchanting seed: every captured one is a non-negative `i32`.
pub fn new_seed(rng: &mut impl RngCore) -> u32 {
    rng.next_u32() >> 1
}

/// The seed of a player that has none: a new one, or with a benchmark's seed the one its
/// session has in every run.
pub fn first_seed(bench_seed: Option<u64>, session_id: u64) -> u32 {
    match bench_seed {
        Some(seed) => new_seed(&mut StdRng::seed_from_u64(seed ^ session_id)),
        None => new_seed(&mut rand::thread_rng()),
    }
}

/// `stack` with `added` after its own enchantments; a plain book becomes an
/// enchanted book with the book's other user data. `None` when the registry
/// has no enchanted book.
pub fn enchanted(
    stack: &ItemStack,
    added: &[EnchantmentInstance],
    items: &ItemRegistry,
) -> Option<ItemStack> {
    let base = if stack.item().is_some_and(is_plain_book) {
        let book = items.stack(&enchantable::books().enchanted.item, stack.count)?;
        match item_tag(stack) {
            Some(compound) => with_item_tag(&book, compound),
            None => book,
        }
    } else {
        stack.clone()
    };
    let list = enchantment_list(&base)
        .into_iter()
        .chain(added.iter().copied());
    Some(with_enchantments(&base, list.collect::<Vec<_>>()))
}

/// The generator as a `rand` source, for rules that draw one 32-bit output
/// per value (`unastar_rules::enchanting`). It is not in
/// `world::bedrock_random` because the tests of `unastar_bedrock_codegen`
/// compile that file by itself, without any crate.
impl rand::RngCore for BedrockRandom {
    fn next_u32(&mut self) -> u32 {
        Self::next_u32(self)
    }

    fn next_u64(&mut self) -> u64 {
        let low = u64::from(Self::next_u32(self));
        u64::from(Self::next_u32(self)) << 32 | low
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for chunk in dest.chunks_mut(4) {
            let bytes = Self::next_u32(self).to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use unastar_rules::enchanting::add_enchantment;
    use unastar_rules::ids::Enchantment;

    use super::*;
    use crate::item::test_support::{VANILLA, stack};

    fn facts(item: &str) -> (u32, i32) {
        let facts = item_enchanting(entry(item)).unwrap_or_else(|| panic!("{item} unclassified"));
        (facts.slots, facts.value)
    }

    fn entry(item: &str) -> &'static ItemEntry {
        VANILLA
            .get_by_name(item)
            .unwrap_or_else(|| panic!("{item} is a vanilla item"))
    }

    #[test]
    fn zombie_gear_is_classified_like_bds() {
        assert_eq!(facts("minecraft:iron_sword"), (slot::SWORD, 14));
        assert_eq!(facts("minecraft:iron_shovel"), (slot::SHOVEL, 14));
        assert_eq!(facts("minecraft:iron_spear"), (slot::MELEE_SPEAR, 14));
        assert_eq!(facts("minecraft:golden_spear"), (slot::MELEE_SPEAR, 22));
        assert_eq!(facts("minecraft:leather_helmet"), (slot::ARMOR_HEAD, 15));
        assert_eq!(facts("minecraft:copper_chestplate"), (slot::ARMOR_TORSO, 8));
        assert_eq!(facts("minecraft:golden_leggings"), (slot::ARMOR_LEGS, 25));
        assert_eq!(facts("minecraft:chainmail_boots"), (slot::ARMOR_FEET, 12));
        assert_eq!(facts("minecraft:iron_helmet"), (slot::ARMOR_HEAD, 9));
        assert_eq!(facts("minecraft:diamond_boots"), (slot::ARMOR_FEET, 10));
        assert_eq!(facts("minecraft:turtle_helmet"), (slot::ARMOR_HEAD, 9));
        assert_eq!(facts("minecraft:bow"), (slot::BOW, 1));
        assert_eq!(facts("minecraft:golden_sword"), (slot::SWORD, 22));
        assert_eq!(item_enchanting(entry("minecraft:rotten_flesh")), None);
    }

    #[derive(Deserialize)]
    struct Captured {
        rows: Vec<Row>,
    }

    #[derive(Deserialize)]
    struct Row {
        seed: u32,
        bookshelves: u8,
        item: String,
        /// The enchantment slot mask sent with the offers.
        slots: i32,
        offers: [CapturedOffer; 3],
    }

    #[derive(Deserialize)]
    struct CapturedOffer {
        cost: i32,
        enchantments: Vec<CapturedEnchantment>,
        name: String,
    }

    #[derive(Deserialize)]
    struct CapturedEnchantment {
        enchantment: Enchantment,
        level: u8,
    }

    impl From<CapturedOffer> for Offer {
        fn from(offer: CapturedOffer) -> Self {
            Self {
                cost: offer.cost,
                enchantments: offer
                    .enchantments
                    .into_iter()
                    .map(|e| (e.enchantment, e.level).into())
                    .collect(),
                name: offer.name,
            }
        }
    }

    #[test]
    fn offers_match_the_bds_captures_exactly() {
        let captured: Captured =
            serde_json::from_str(include_str!("testdata/bds-enchanting-offers.json")).unwrap();
        assert_eq!(captured.rows.len(), 61);
        for row in captured.rows {
            let context = format!(
                "{}, seed {}, {} bookshelves",
                row.item, row.seed, row.bookshelves
            );
            let slots = table_enchanting(entry(&row.item)).map(|facts| facts.slots);
            assert_eq!(slots, Some(row.slots as u32), "{context}");
            assert_eq!(
                offers(&stack(&row.item, 1), row.bookshelves, row.seed),
                Some(row.offers.map(Offer::from)),
                "{context}"
            );
        }
    }

    #[test]
    fn bookshelves_beyond_the_limit_add_nothing() {
        let sword = stack("minecraft:iron_sword", 1);
        for seed in 0..50 {
            assert_eq!(offers(&sword, 40, seed), offers(&sword, 15, seed));
        }
    }

    #[test]
    fn unenchantable_and_enchanted_items_get_no_offers() {
        for item in ["stick", "elytra", "enchanted_book", "shears"] {
            let item = format!("minecraft:{item}");
            assert_eq!(offers(&stack(&item, 1), 15, 7), None, "{item}");
        }
        let enchanted = with_enchantments(
            &stack("minecraft:iron_sword", 1),
            [(Enchantment::Sharpness, 1)],
        );
        assert_eq!(offers(&enchanted, 15, 7), None);
        assert_eq!(offers(&ItemStack::empty(), 15, 7), None);
    }

    #[test]
    fn only_the_enchanted_book_takes_every_enchantment_at_an_anvil() {
        assert_eq!(anvil_slots(entry("minecraft:enchanted_book")), slot::ALL);
        assert_eq!(anvil_slots(entry("minecraft:book")), 0);
        assert_eq!(anvil_slots(entry("minecraft:iron_sword")), slot::SWORD);
        assert_eq!(anvil_slots(entry("minecraft:stick")), 0);
    }

    /// The enchanting table refuses these, an anvil puts the enchantments on them
    /// whose masks have the bit of their slot.
    #[test]
    fn tools_the_table_refuses_take_their_books_at_an_anvil() {
        use Enchantment::{
            Binding, Efficiency, Fortune, Mending, Protection, SilkTouch, Unbreaking, Vanishing,
        };
        let taken = |item: &str| -> Vec<Enchantment> {
            let entry = entry(&format!("minecraft:{item}"));
            [
                Efficiency, SilkTouch, Protection, Fortune, Unbreaking, Mending, Binding, Vanishing,
            ]
            .into_iter()
            .filter(|enchantment| {
                let added = (*enchantment, 1).into();
                add_enchantment(&mut Vec::new(), anvil_slots(entry), added)
            })
            .collect()
        };
        assert_eq!(
            taken("shears"),
            [Efficiency, SilkTouch, Unbreaking, Mending, Vanishing]
        );
        for tool in ["shield", "flint_and_steel", "brush"] {
            assert_eq!(taken(tool), [Unbreaking, Mending, Vanishing], "{tool}");
        }
        for head in ["carved_pumpkin", "zombie_head"] {
            assert_eq!(taken(head), [Binding, Vanishing], "{head}");
        }
        assert_eq!(taken("compass"), [Vanishing]);
        assert_eq!(taken("stick"), []);
    }

    #[test]
    fn an_enchanted_book_keeps_the_books_other_data() {
        let added: [EnchantmentInstance; 2] = [
            (Enchantment::Impaling, 1).into(),
            (Enchantment::Unbreaking, 1).into(),
        ];
        let result = enchanted(&stack("minecraft:book", 1), &added, &VANILLA).unwrap();
        assert!(is_enchanted_book(result.item().unwrap()));
        assert_eq!(enchantment_list(&result), added);
        // As BDS makes it: no other key.
        assert_eq!(item_tag(&result).unwrap().0.len(), 1);
        let named =
            crate::item::enchant::with_custom_name(&stack("minecraft:book", 1), Some("Notes"));
        let result = enchanted(&named, &added, &VANILLA).unwrap();
        assert_eq!(
            crate::item::enchant::custom_name(&result).as_deref(),
            Some("Notes")
        );
    }

    #[test]
    fn new_seeds_are_non_negative() {
        let mut rng = BedrockRandom::new(1);
        assert!((0..1000).all(|_| i32::try_from(new_seed(&mut rng)).is_ok()));
    }

    #[test]
    fn the_rand_source_is_the_same_stream() {
        let (mut a, mut b) = (BedrockRandom::new(7), BedrockRandom::new(7));
        for _ in 0..1000 {
            assert_eq!(rand::RngCore::next_u32(&mut a), b.next_u32());
        }
    }
}
